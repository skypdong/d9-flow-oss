//! Pure offline readiness boundary tests; no Docker, Codex, login, provider or real source is invoked.
#[cfg(not(target_os = "linux"))]
use d9_flow_server::analysis_readiness::emit_probe;
use d9_flow_server::analysis_readiness::{
    BASELINE_HASH, CLI_VERSION, DIAGNOSTIC_HASH, MAX_FRAME, MAX_INPUT, ProbeInput, ProbeReport,
    hash, manifest_bytes, read_input, report_bytes, validate_input,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Mutex;

/**
 * Builds a generated opaque identity with no executable, command, path or user-text field.
 */
fn input(mode: &str) -> ProbeInput {
    serde_json::from_value(json!({"protocolVersion":1,"jobId":"readiness-fixture","nonce":"a".repeat(32),"profile":"baseline","profileHash":BASELINE_HASH,"manifestHash":if mode=="init"{"0".repeat(64)}else{"b".repeat(64)},"mode":mode})).unwrap()
}

/**
 * Constructs the fixed report shape without executing a Linux probe on the test host.
 */
fn report(input: &ProbeInput) -> ProbeReport {
    serde_json::from_value(json!({"type":"readiness","protocolVersion":1,"profileVersion":1,"jobId":input.job_id,"nonce":input.nonce,"profile":input.profile,"profileHash":input.profile_hash,"mode":input.mode,"manifestHash":input.manifest_hash,"packageSha256":d9_flow_server::analysis_readiness::PACKAGE_SHA256,"cliVersion":"","observed":null,"checks":{"package":{"state":"unverified","reason":"Generated test"},"filesystem":{"state":"unverified","reason":"Generated test"},"localConfig":{"state":"unverified","reason":"Generated test"},"nestedSandbox":{"state":"unverified","reason":"Generated test"},"environment":{"state":"unverified","reason":"Generated test"}},"measurements":{},"providerVerified":false,"realExecutionEnabled":false,"safeForUnattendedExecution":false,"offlineReady":false})).unwrap()
}

/**
 * Strict decoding rejects duplicate, unknown, trailing, oversized and capability-shaped request data.
 */
#[test]
fn strict_input_rejects_unknown_duplicate_and_oversized_fields() {
    let valid = input("runtime");
    let bytes = serde_json::to_vec(&valid).unwrap();
    assert_eq!(read_input(bytes.as_slice()).unwrap(), valid);
    let duplicate =
        String::from_utf8(bytes.clone())
            .unwrap()
            .replacen('{', "{\"jobId\":\"other\",", 1);
    assert!(read_input(duplicate.as_bytes()).is_err());
    let mut extra: Value = serde_json::from_slice(&bytes).unwrap();
    for key in ["command", "path", "prompt", "apiKey", "environment"] {
        extra[key] = json!("forbidden");
        assert!(read_input(extra.to_string().as_bytes()).is_err());
        extra.as_object_mut().unwrap().remove(key);
    }
    assert!(read_input(format!("{} true", String::from_utf8(bytes).unwrap()).as_bytes()).is_err());
    assert!(read_input(vec![b'x'; MAX_INPUT + 1].as_slice()).is_err());
}

/**
 * Only reviewed profile hashes and exact fixed modes can influence a readiness invocation.
 */
#[test]
fn modes_profiles_and_identity_are_closed() {
    for mode in [
        "init",
        "filesystem-positive",
        "filesystem",
        "runtime",
        "startup",
        "lifecycle",
        "namespace",
        "namespace-candidate",
        "configuration-control",
        "configuration-unexpected",
        "configuration-isolation",
    ] {
        validate_input(&input(mode)).unwrap();
    }
    for field in [
        "jobId",
        "nonce",
        "profileHash",
        "manifestHash",
        "mode",
        "profile",
    ] {
        let mut bad = serde_json::to_value(input("startup")).unwrap();
        bad[field] = json!("../untrusted");
        assert!(read_input(bad.to_string().as_bytes()).is_err(), "{field}");
    }
    let mut diagnostic = input("runtime");
    diagnostic.profile = "diagnostic".into();
    assert!(validate_input(&diagnostic).is_err());
    diagnostic.profile_hash = DIAGNOSTIC_HASH.into();
    validate_input(&diagnostic).unwrap();
    diagnostic.mode = "configuration-isolation".into();
    assert!(validate_input(&diagnostic).is_err());
    let mut init = input("init");
    init.manifest_hash = "b".repeat(64);
    assert!(validate_input(&init).is_err());
}

/**
 * Generated manifests bind every byte, fixed member and nonce without importing task content.
 */
#[test]
fn generated_manifest_is_deterministic_and_identity_bound() {
    let one = input("init");
    let bytes = manifest_bytes(&one).unwrap();
    assert_eq!(bytes, manifest_bytes(&one).unwrap());
    let manifest: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(manifest["files"].as_array().unwrap().len(), 4);
    let mut two = one.clone();
    two.nonce = "c".repeat(32);
    assert_ne!(hash(&bytes), hash(&manifest_bytes(&two).unwrap()));
    assert!(!String::from_utf8(bytes).unwrap().contains("command"));
}

/**
 * Reports cannot change the input, pinned version, fixture digest or any execution-authority flag.
 */
#[test]
fn report_echo_and_authority_flags_fail_closed() {
    let input = input("runtime");
    let original = report(&input);
    assert!(report_bytes(&input, &original).unwrap().len() < MAX_FRAME);
    for field in [
        "providerVerified",
        "realExecutionEnabled",
        "safeForUnattendedExecution",
        "offlineReady",
    ] {
        let mut value = serde_json::to_value(&original).unwrap();
        value[field] = json!(true);
        let changed: ProbeReport = serde_json::from_value(value).unwrap();
        assert!(report_bytes(&input, &changed).is_err());
    }
    for field in [
        "manifestHash",
        "cliVersion",
        "profileHash",
        "nonce",
        "jobId",
    ] {
        let mut value = serde_json::to_value(&original).unwrap();
        value[field] = json!("wrong");
        assert!(report_bytes(&input, &serde_json::from_value(value).unwrap()).is_err());
    }
    let mut known = original;
    known.cli_version = CLI_VERSION.into();
    assert!(report_bytes(&input, &known).is_ok());
    known.measurements = json!({"oversize":"x".repeat(MAX_FRAME)});
    assert!(report_bytes(&input, &known).is_err());
}

/**
 * Initialization may publish only the exact newly generated manifest hash after successful fixture creation.
 */
#[test]
fn init_report_digest_is_derived_from_its_fixed_manifest() {
    let input = input("init");
    let mut value = report(&input);
    value.checks.get_mut("filesystem").unwrap().state = "passed".into();
    assert!(report_bytes(&input, &value).is_err());
    value.manifest_hash = hash(&manifest_bytes(&input).unwrap());
    assert!(report_bytes(&input, &value).is_ok());
}

/**
 * Unsupported host measurements remain non-authoritative and never fall back to a host CLI.
 */
#[cfg(not(target_os = "linux"))]
#[test]
fn non_linux_probe_reports_unverified_without_host_execution() {
    let input = input("runtime");
    let mut bytes = Vec::new();
    assert_eq!(emit_probe(&input, &mut bytes).unwrap(), 2);
    let value: ProbeReport = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(value.observed, Value::Null);
    assert_eq!(value.cli_version, "");
    assert_eq!(value.checks["package"].state, "unverified");
    assert!(!value.provider_verified && !value.real_execution_enabled && !value.offline_ready);
}

/**
 * Closed request used only by the offline provider authorization test.
 * The route belongs to the controller and is deliberately absent from the input.
 */
#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct FixtureDispatch {
    run_id: String,
    execution_id: String,
    fence: u64,
    stage: String,
    payload_sha256: String,
}

/**
 * One synthetic controller-owned reservation with an expiring, single-use dispatch.
 * The fake transport stores the selected route and generated payload digest in memory.
 */
struct FixtureProvider {
    expected: FixtureDispatch,
    expires_at: u64,
    cancelled: bool,
    calls: Vec<(&'static str, String)>,
}

impl FixtureProvider {
    /**
     * Verifies authority and records one fake dispatch in the same locked controller operation.
     */
    fn dispatch(&mut self, envelope: &[u8], payload: &[u8], clock: u64) -> bool {
        const FIXTURE_ROUTE: &str = "generated-test-route";
        if self.cancelled
            || clock >= self.expires_at
            || !self.calls.is_empty()
            || envelope.len() > MAX_INPUT
            || payload.len() > MAX_INPUT
        {
            return false;
        }
        let Ok(request) = serde_json::from_slice::<FixtureDispatch>(envelope) else {
            return false;
        };
        let digest = hash(payload);
        if request != self.expected || request.payload_sha256 != digest {
            return false;
        }
        self.calls.push((FIXTURE_ROUTE, digest));
        true
    }
}

/**
 * Rejects expired/cancelled/stale/altered inputs before dispatch and admits only one racing replay.
 */
#[test]
fn fake_provider_dispatch_requires_current_exact_authority_and_is_single_use() {
    let payload = b"generated offline provider fixture";
    let expected = FixtureDispatch {
        run_id: "fixture-run".into(),
        execution_id: "fixture-attempt".into(),
        fence: 7,
        stage: "analysis".into(),
        payload_sha256: hash(payload),
    };
    let exact = serde_json::to_vec(&expected).unwrap();
    let provider = Mutex::new(FixtureProvider {
        expected: expected.clone(),
        expires_at: 5,
        cancelled: false,
        calls: Vec::new(),
    });
    {
        let mut fixture = provider.lock().unwrap();
        for (field, value) in [
            ("runId", json!("other-run")),
            ("executionId", json!("old-attempt")),
            ("fence", json!(6)),
            ("stage", json!("assignment")),
            ("payloadSha256", json!(hash(b"different request"))),
            ("route", json!("caller-selected")),
            ("headers", json!({})),
        ] {
            let mut request = serde_json::to_value(&expected).unwrap();
            request[field] = value;
            assert!(
                !fixture.dispatch(&serde_json::to_vec(&request).unwrap(), payload, 4),
                "{field}"
            );
        }
        let duplicate = String::from_utf8(exact.clone())
            .unwrap()
            .replacen('{', "{\"fence\":7,", 1);
        assert!(!fixture.dispatch(duplicate.as_bytes(), payload, 4));
        assert!(!fixture.dispatch(&exact, b"altered payload", 4));
        assert!(!fixture.dispatch(&exact, payload, 5));
        fixture.cancelled = true;
        assert!(!fixture.dispatch(&exact, payload, 4));
        fixture.cancelled = false;
        assert!(fixture.calls.is_empty());
    }
    std::thread::scope(|scope| {
        let send = || provider.lock().unwrap().dispatch(&exact, payload, 4);
        let first = scope.spawn(send);
        let second = scope.spawn(send);
        assert_ne!(first.join().unwrap(), second.join().unwrap());
    });
    assert_eq!(
        provider.into_inner().unwrap().calls,
        [("generated-test-route", expected.payload_sha256)]
    );
}
