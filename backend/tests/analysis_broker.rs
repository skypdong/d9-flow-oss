//! Existing broker regressions applied to the v2 analysis-fixture contract; no Docker daemon, model, executable override or personal data is used.
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::analysis_worker::PROFILE_HASH;
use d9_flow_server::{
    analysis_worker::{self, FixtureInput, Scenario},
    api::{AppState, router},
    broker::Coordinator,
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    runner::{CancelRequest, RunnerSupervisor, StartRequest},
    runs::RunInput,
    storage::{Store, StoreError},
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tower::ServiceExt;
const CAP: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const IMAGE: &str = "sha256:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const CID: &str = "cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc";
/**
 * Owns only generated catalogs and a trusted in-process fixed broker pairing.
 */
struct Fixture {
    /**
     * Disposable isolated catalog and attempt root.
     */
    data: tempfile::TempDir,
    /**
     * Shared authoritative run storage.
     */
    store: Arc<Store>,
    /**
     * Production supervisor with a Rust-only generated pairing fixture.
     */
    runner: Arc<RunnerSupervisor>,
    /**
     * Real HTTP routing and authentication middleware.
     */
    app: Router,
}
/**
 * Creates the real router before configuring a deterministic fixed broker.
 */
fn fixture_case(scenario: Scenario) -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(data.path()).unwrap());
    let state = AppState::new(
        Config {
            api_port: DEFAULT_API_PORT,
            frontend_port: DEFAULT_FRONTEND_PORT,
            data_dir: data.path().into(),
            repository_root: None,
        },
        store.clone(),
    );
    for mut config in store.agents().unwrap() {
        if ["orchestrator", "ba-analyst"].contains(&config.agent.id.as_str()) {
            config.agent.context = "SAMPLE generated role".into();
            config.agent.scope.clear();
            config.agent.must_do.clear();
            config.agent.must_not_do.clear();
            config.agent.allowed_paths.clear();
            let id = config.agent.id.clone();
            store.save_agent(config, Some(&id)).unwrap();
        }
    }
    let runner = RunnerSupervisor::analysis_broker_fixture(store.clone(), CAP, IMAGE, scenario);
    let app = router(state.with_runner(runner.clone()));
    Fixture {
        data,
        store,
        runner,
        app,
    }
}
/**
 * Uses the ready fixture for the retained broker lifecycle regression scenarios.
 */
fn fixture() -> Fixture {
    fixture_case(Scenario::Ready)
}
/**
 * Decodes a test object through the same strict serde contract as production HTTP.
 */
fn decode<T: DeserializeOwned>(value: Value) -> T {
    serde_json::from_value(value).unwrap()
}
/**
 * Saves pathless Manual intake; small supplied text is captured immutably for the v2 fixture only.
 */
fn save(f: &Fixture, ticket: &str) -> Value {
    f.store.create_run(decode::<RunInput>(json!({"source":"Manual","ticket":ticket,"mode":"FullFlow","ticketText":"PRIVATE supplied requirement","customPrompt":"PRIVATE custom prompt"}))).unwrap()
}
/**
 * Builds the existing unchanged explicit simulation start payload.
 */
fn start(saved: &Value, id: &str) -> StartRequest {
    decode(
        json!({"action":"analyze","dryRun":true,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":id}),
    )
}
/**
 * Supplies exact safe actual profile fields rather than a caller-chosen policy.
 */
fn proof() -> Value {
    json!({"memoryMax":"134217728","memorySwapMax":"0","cpuMax":"50000 100000","pidsMax":"64","nofile":"128","uid":"65532","capEff":"0000000000000000","noNewPrivs":"1","interfaces":"lo","tmpBytes":"16777216","outputBytes":"8388608","init":true,"readonlyRoot":true})
}
/**
 * Registers one foreground session after its deterministic profile canary.
 */
fn register(b: &Coordinator, session: &str) -> Value {
    b.register(decode(json!({"protocolVersion":2,"brokerId":"broker-a","sessionId":session,"requestId":format!("register-{session}"),"imageId":IMAGE,"profileHash":PROFILE_HASH,"ready":true,"proof":proof()}))).unwrap()
}
/**
 * Captures the current strict authenticated actor tuple.
 */
fn actor(reg: &Value, id: &str) -> Value {
    json!({"protocolVersion":2,"brokerId":"broker-a","sessionId":reg["sessionId"],"serverEpoch":reg["serverEpoch"],"requestId":id})
}
/**
 * Claims one opaque job with fixed generated nonce.
 */
fn claim(b: &Coordinator, reg: &Value, id: &str) -> Value {
    let mut r = actor(reg, id);
    r["nonce"] = json!("dddddddddddddddddddddddddddddddd");
    b.claim(decode(r)).unwrap()["job"].clone()
}
/**
 * Adds only the exact current job identity to a control envelope.
 */
fn job_request(reg: &Value, job: &Value, id: &str) -> Value {
    let mut value = actor(reg, id);
    for field in ["jobId", "executionId", "runId", "leaseId", "fence"] {
        value[field] = job[field].clone();
    }
    value
}
/**
 * Records one exact container identity before result submission.
 */
fn running(b: &Coordinator, reg: &Value, job: &Value) {
    let mut value = job_request(reg, job, "heartbeat-a");
    value.as_object_mut().unwrap().remove("executionId");
    value.as_object_mut().unwrap().remove("runId");
    value["containerId"] = json!(CID);
    value["state"] = json!("running");
    b.heartbeat(decode(value)).unwrap();
}
/**
 * Generates canonical SAMPLE artifacts from the server-issued immutable fixture input.
 */
fn result_request(reg: &Value, job: &Value) -> Value {
    let input: FixtureInput = decode(job["workerInput"].clone());
    let result = analysis_worker::execute(&input).unwrap();
    let mut value = job_request(reg, job, "result-a");
    value["containerId"] = json!(CID);
    value["exitCode"] = json!(0);
    value["workerResult"] = json!(result);
    value["stdout"] = json!("actual fixture stdout\n");
    value["stderr"] = json!("");
    value
}
/**
 * Confirms exact terminal resource removal without granting source implementation authority.
 */
fn cleanup(reg: &Value, job: &Value, reason: &str) -> Value {
    let mut value = job_request(reg, job, "cleanup-a");
    value["containerId"] = json!(CID);
    value["created"] = json!(true);
    value["terminal"] = json!(true);
    value["removed"] = json!(true);
    value["exitCode"] = json!(0);
    value["reason"] = json!(reason);
    value
}
/**
 * Exercises real auth and JSON middleware without listening on a network port.
 */
async fn post(
    app: Router,
    path: &str,
    value: &impl Serialize,
    auth: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "127.0.0.1:5090")
        .header("content-type", "application/json");
    if let Some(token) = auth {
        request = request.header("authorization", token);
    }
    let response = app
        .oneshot(
            request
                .body(Body::from(serde_json::to_vec(value).unwrap()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
    )
}
/**
 * Unauthorized and malformed private traffic cannot claim, disclose or alter a job.
 */
#[tokio::test]
async fn private_routes_require_exact_capability_before_json() {
    let f = fixture();
    let path = "/api/worker-broker/v2/register";
    for auth in [
        None,
        Some("Bearer wrong"),
        Some("Bearer bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"),
        Some("bearer aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"),
    ] {
        let (status, body) = post(
            f.app.clone(),
            path,
            &json!({"capability":"must-not-echo"}),
            auth,
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        assert!(!body.to_string().contains("must-not-echo"));
    }
    let duplicate = Request::builder()
        .method("POST")
        .uri(path)
        .header("host", "127.0.0.1:5090")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {CAP}"))
        .header("authorization", format!("Bearer {CAP}"))
        .body(Body::from("{}"))
        .unwrap();
    assert_eq!(
        f.app.clone().oneshot(duplicate).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let (status, _) = post(
        f.app,
        path,
        &json!({"unknown":true}),
        Some(&format!("Bearer {CAP}")),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
/**
 * Real app materialization, canonical output and exact cleanup produce reviewable but unapprovable SAMPLE.
 */
#[test]
fn sample_publishes_only_after_cleanup_and_captures_immutable_review() {
    let f = fixture();
    let saved = save(&f, "SAMPLE-1");
    let key = saved["ticketKey"].as_str().unwrap();
    let b = f.runner.broker().unwrap();
    let reg = register(b, "session-a");
    let started = f.runner.start(key, start(&saved, "start-a")).unwrap();
    let replay = f.runner.start(key, start(&saved, "start-a")).unwrap();
    assert_eq!(started["executionId"], replay["executionId"]);
    let job = claim(b, &reg, "claim-a");
    let serialized = job.to_string();
    for secret in ["projectRoot", CAP] {
        assert!(!serialized.contains(secret));
    }
    assert!(
        job["workerInput"]["payloadJson"]
            .as_str()
            .unwrap()
            .contains("PRIVATE supplied requirement")
    );
    assert_eq!(claim(b, &reg, "claim-a"), job);
    running(b, &reg, &job);
    let result = result_request(&reg, &job);
    b.result(decode(result.clone())).unwrap();
    b.result(decode(result)).unwrap();
    let folder = f
        .data
        .path()
        .join("executions")
        .join(key)
        .join(job["executionId"].as_str().unwrap())
        .join("squad/runs")
        .join(key);
    assert!(!folder.join("analysis/requirements.md").exists());
    let request = cleanup(&reg, &job, "completed");
    let response = b.cleanup(decode(request.clone())).unwrap();
    assert_eq!(response["state"], "completed");
    assert_eq!(b.cleanup(decode(request)).unwrap()["state"], "completed");
    assert!(
        fs::read_to_string(folder.join("analysis/requirements.md"))
            .unwrap()
            .contains("SAMPLE")
    );
    let detail = f.store.run(key).unwrap();
    assert_eq!(detail["execution"]["executor"], "docker-broker");
    assert_eq!(detail["execution"]["cleanupPending"], false);
    let capture=f.store.capture_review(key,decode(json!({"expectedExecutionId":job["executionId"],"expectedUpdatedAt":saved["updatedAt"],"expectedReviewVersion":detail["reviewVersion"],"requestId":"capture-a"}))).unwrap();
    let revision = &capture["reviewRevisions"][0];
    assert_eq!(revision["dryRun"], true);
    let immutable = f
        .store
        .review(key, revision["revisionId"].as_str().unwrap())
        .unwrap();
    assert_eq!(immutable["canApprove"], false);
    assert_eq!(immutable["canImplement"], false);
    let preview = f
        .store
        .review_file(
            key,
            revision["revisionId"].as_str().unwrap(),
            "analysis/requirements.md",
            revision["contentHash"].as_str().unwrap(),
        )
        .unwrap();
    assert!(preview["content"].as_str().unwrap().contains("SAMPLE"));
    let rejected=f.store.approve_review(key,decode(json!({"expectedExecutionId":job["executionId"],"expectedUpdatedAt":saved["updatedAt"],"expectedReviewVersion":capture["reviewVersion"],"requestId":"approve-a","revisionId":revision["revisionId"],"contentHash":revision["contentHash"]})));
    assert!(matches!(rejected, Err(StoreError::Conflict(_))));
    assert_eq!(f.runner.runtime()["implementationAvailable"], false);
    assert_eq!(f.runner.runtime()["liveExecutionAvailable"], false);
}
/**
 * Queued cancellation issues no authority, while claimed cancellation keeps capacity reserved until cleanup.
 */
#[test]
fn cancellation_and_global_slot_are_authoritative() {
    let f = fixture();
    let one = save(&f, "CANCEL-1");
    let two = save(&f, "CANCEL-2");
    let k1 = one["ticketKey"].as_str().unwrap();
    let k2 = two["ticketKey"].as_str().unwrap();
    let b = f.runner.broker().unwrap();
    let reg = register(b, "session-a");
    let first = f.runner.start(k1, start(&one, "start-a")).unwrap();
    f.runner
        .cancel(
            k1,
            CancelRequest {
                execution_id: first["executionId"].as_str().unwrap().into(),
            },
        )
        .unwrap();
    assert!(claim(b, &reg, "empty-claim").is_null());
    f.runner.start(k1, start(&one, "start-b")).unwrap();
    let job = claim(b, &reg, "claim-a");
    running(b, &reg, &job);
    f.runner
        .cancel(
            k1,
            CancelRequest {
                execution_id: job["executionId"].as_str().unwrap().into(),
            },
        )
        .unwrap();
    assert!(matches!(
        f.runner.start(k2, start(&two, "start-c")),
        Err(StoreError::Conflict(_))
    ));
    assert!(b.result(decode(result_request(&reg, &job))).is_err());
    let done = b.cleanup(decode(cleanup(&reg, &job, "completed"))).unwrap();
    assert_eq!(done["state"], "cancelled");
    assert_eq!(done["run"]["execution"]["cleanupPending"], false);
    f.store.delete_run(k1).unwrap();
    f.runner.start(k2, start(&two, "start-c")).unwrap();
    assert!(claim(b, &reg, "claim-a").is_null());
    assert!(!claim(b, &reg, "claim-new").is_null());
}
/**
 * API replacement fences old callbacks and accepts terminal acknowledgment replay only without promotion.
 */
#[test]
fn restart_requires_cleanup_and_terminal_receipt_survives_session_replacement() {
    let f = fixture();
    let saved = save(&f, "RECOVER-1");
    let key = saved["ticketKey"].as_str().unwrap();
    let b = f.runner.broker().unwrap();
    let reg = register(b, "session-a");
    f.runner.start(key, start(&saved, "start-a")).unwrap();
    let old_job = claim(b, &reg, "claim-a");
    running(b, &reg, &old_job);
    let replacement =
        RunnerSupervisor::analysis_broker_fixture(f.store.clone(), CAP, IMAGE, Scenario::Ready);
    let newer = replacement.broker().unwrap();
    let reg2=newer.register(decode(json!({"protocolVersion":2,"brokerId":"broker-a","sessionId":"session-b","requestId":"register-b","imageId":IMAGE,"profileHash":PROFILE_HASH,"ready":false,"proof":null}))).unwrap();
    let recovered = reg2["recoveries"][0].clone();
    assert_eq!(recovered["action"], "reconcile");
    assert!(recovered["fence"].as_u64().unwrap() > old_job["fence"].as_u64().unwrap());
    assert_eq!(recovered["leaseId"], old_job["leaseId"]);
    assert!(b.result(decode(result_request(&reg, &old_job))).is_err());
    assert_eq!(
        f.store.run(key).unwrap()["execution"]["cleanupPending"],
        true
    );
    let request = cleanup(&reg2, &recovered, "interrupted");
    assert_eq!(
        newer.cleanup(decode(request.clone())).unwrap()["state"],
        "interrupted"
    );
    let reg3=newer.register(decode(json!({"protocolVersion":2,"brokerId":"broker-a","sessionId":"session-c","requestId":"register-c","imageId":IMAGE,"profileHash":PROFILE_HASH,"ready":false,"proof":null}))).unwrap();
    let mut replay = request;
    replay["sessionId"] = reg3["sessionId"].clone();
    replay["serverEpoch"] = reg3["serverEpoch"].clone();
    assert_eq!(
        newer.cleanup(decode(replay)).unwrap()["state"],
        "interrupted"
    );
}
/**
 * Canonical byte/path/identity and bounded stream validation reject untrusted publication candidates.
 */
#[test]
fn mismatched_and_oversized_results_never_publish() {
    let f = fixture();
    let saved = save(&f, "INVALID-1");
    let key = saved["ticketKey"].as_str().unwrap();
    let b = f.runner.broker().unwrap();
    let reg = register(b, "session-a");
    f.runner.start(key, start(&saved, "start-a")).unwrap();
    let job = claim(b, &reg, "claim-a");
    running(b, &reg, &job);
    for field in ["path", "content"] {
        let mut value = result_request(&reg, &job);
        value["workerResult"]["artifacts"][0][field] = json!("../../escape");
        assert!(b.result(decode(value)).is_err());
    }
    let mut value = result_request(&reg, &job);
    value["stdout"] = json!("x".repeat(65537));
    assert!(b.result(decode(value)).is_err());
    let mut value = result_request(&reg, &job);
    value["fence"] = json!(99);
    assert!(b.result(decode(value)).is_err());
    let folder = f
        .data
        .path()
        .join("executions")
        .join(key)
        .join(job["executionId"].as_str().unwrap())
        .join("squad/runs")
        .join(key);
    assert!(!folder.join("analysis/requirements.md").exists());
}
/**
 * Only explicitly paired Manual standard intake gains a pathless variant; default native validation remains.
 */
#[test]
fn pathless_intake_is_narrowly_opt_in() {
    let data = tempfile::tempdir().unwrap();
    let native = Store::open(data.path()).unwrap();
    assert!(native.create_run(decode(json!({"source":"Manual","ticket":"NATIVE-1","mode":"AnalyzeOnly","ticketText":"context"}))).is_err());
    let f = fixture();
    save(&f, "PAIRED-1");
    for value in [
        json!({"source":"Jira","ticket":"https://example.atlassian.net/browse/QA-1","mode":"AnalyzeOnly"}),
        json!({"source":"Manual","ticket":"QA-2","mode":"QAOnly"}),
        json!({"source":"Manual","ticket":"PATH-1","mode":"AnalyzeOnly","projectRoot":"Z:/unshared"}),
    ] {
        assert!(f.store.create_run(decode(value)).is_err());
    }
}
/**
 * Competing starts reserve exactly one store-wide slot rather than one slot per request.
 */
#[test]
fn concurrent_starts_have_one_winner() {
    let f = fixture();
    let first = save(&f, "RACE-1");
    let second = save(&f, "RACE-2");
    register(f.runner.broker().unwrap(), "session-a");
    let barrier = Arc::new(std::sync::Barrier::new(2));
    let mut handles = Vec::new();
    for (saved, id) in [(first, "start-a"), (second, "start-b")] {
        let runner = f.runner.clone();
        let barrier = barrier.clone();
        handles.push(std::thread::spawn(move || {
            barrier.wait();
            runner.start(saved["ticketKey"].as_str().unwrap(), start(&saved, id))
        }));
    }
    let results: Vec<_> = handles.into_iter().map(|h| h.join().unwrap()).collect();
    assert_eq!(results.iter().filter(|v| v.is_ok()).count(), 1);
}

/**
 * A deterministic write or final-validation failure never exposes partial SAMPLE or releases ownership.
 */
#[test]
fn publication_failure_stays_quarantined_until_cleanup_reconciliation() {
    for failure in ["write", "validation"] {
        let f = fixture();
        let saved = save(&f, "PUBLISH-1");
        let key = saved["ticketKey"].as_str().unwrap();
        let next = save(&f, "PUBLISH-2");
        let b = f.runner.broker().unwrap();
        let reg = register(b, "session-a");
        f.runner.start(key, start(&saved, "start-a")).unwrap();
        let job = claim(b, &reg, "claim-a");
        running(b, &reg, &job);
        b.result(decode(result_request(&reg, &job))).unwrap();
        let folder = f
            .data
            .path()
            .join("executions")
            .join(key)
            .join(job["executionId"].as_str().unwrap())
            .join("squad/runs")
            .join(key);
        let poison = if failure == "write" {
            folder.join("analysis/requirements.md")
        } else {
            folder.join("source/ticket-input.md")
        };
        fs::write(&poison, "deterministic publication failure").unwrap();
        assert!(b.cleanup(decode(cleanup(&reg, &job, "completed"))).is_err());
        let detail = f.store.run(key).unwrap();
        assert_eq!(detail["isActive"], true);
        assert!(f.store.run_file(key, "analysis/requirements.md").is_err());
        assert!(f.store.capture_review(key,decode(json!({"expectedExecutionId":job["executionId"],"expectedUpdatedAt":saved["updatedAt"],"expectedReviewVersion":detail["reviewVersion"],"requestId":"capture-a"}))).is_err());
        assert!(
            f.runner
                .start(next["ticketKey"].as_str().unwrap(), start(&next, "start-b"))
                .is_err()
        );
        let mut interrupted = cleanup(&reg, &job, "interrupted");
        interrupted["requestId"] = json!("cleanup-reconciled");
        let recovered = b.cleanup(decode(interrupted)).unwrap();
        assert_eq!(recovered["state"], "interrupted");
        assert!(f.store.run_file(key, "analysis/requirements.md").is_err());
        f.runner
            .start(next["ticketKey"].as_str().unwrap(), start(&next, "start-b"))
            .unwrap();
    }
}

/**
 * Valid non-ready fixtures stop before assignment and cannot become an approvable analysis.
 */
#[test]
fn nonready_fixture_outcomes_remain_simulations() {
    for scenario in [
        Scenario::NeedsUserInput,
        Scenario::Blocked,
        Scenario::NoActionNeeded,
    ] {
        let f = fixture_case(scenario);
        let saved = save(&f, "PARTIAL-1");
        let key = saved["ticketKey"].as_str().unwrap();
        let b = f.runner.broker().unwrap();
        let reg = register(b, "session-a");
        f.runner.start(key, start(&saved, "start-a")).unwrap();
        let job = claim(b, &reg, "claim-a");
        running(b, &reg, &job);
        let request = result_request(&reg, &job);
        assert_eq!(
            request["workerResult"]["completedStages"],
            json!(["intake", "analysis"])
        );
        b.result(decode(request)).unwrap();
        b.cleanup(decode(cleanup(&reg, &job, "completed"))).unwrap();
        let detail = f.store.run(key).unwrap();
        assert_eq!(detail["execution"]["kind"], "simulation");
        assert_eq!(detail["execution"]["dryRun"], true);
        assert!(detail["execution"]["analysisOutcome"].is_null());
        assert!(
            f.store
                .run_file(key, "assignments/orchestrator-decision.json")
                .is_err()
        );
        assert_eq!(detail["capabilities"]["canAnalyze"], false);
        assert_eq!(detail["capabilities"]["canStart"], false);
        assert!(f.store.capture_review(key,decode(json!({"expectedExecutionId":job["executionId"],"expectedUpdatedAt":saved["updatedAt"],"expectedReviewVersion":detail["reviewVersion"],"requestId":"capture-a"}))).is_err());
    }
}

/**
 * Overlarge context is rejected before reservation and never silently shortened or sent to a worker.
 */
#[test]
fn oversized_context_preserves_intake_without_reserving_capacity() {
    let f = fixture();
    let b = f.runner.broker().unwrap();
    register(b, "session-a");
    let saved=f.store.create_run(decode::<RunInput>(json!({"source":"Manual","ticket":"LARGE-1","mode":"AnalyzeOnly","ticketText":"x".repeat(6000)}))).unwrap();
    let key = saved["ticketKey"].as_str().unwrap();
    assert!(f.runner.start(key, start(&saved, "start-a")).is_err());
    let record = f.store.run_record(key).unwrap();
    assert_eq!(record.ticket_text.len(), 6000);
    assert!(record.executions.is_empty());
    let next = save(&f, "SMALL-1");
    f.runner
        .start(next["ticketKey"].as_str().unwrap(), start(&next, "start-b"))
        .unwrap();
}

/**
 * Later agent edits do not alter a queued payload, its settings or resulting context digest.
 */
#[test]
fn captured_agent_settings_survive_catalog_edits() {
    let f = fixture();
    let saved = save(&f, "CAPTURE-1");
    let key = saved["ticketKey"].as_str().unwrap();
    let b = f.runner.broker().unwrap();
    let reg = register(b, "session-a");
    f.runner.start(key, start(&saved, "start-a")).unwrap();
    let mut config = f
        .store
        .agents()
        .unwrap()
        .into_iter()
        .find(|a| a.agent.id == "orchestrator")
        .unwrap();
    config.agent.context = "SAMPLE changed later".into();
    f.store.save_agent(config, Some("orchestrator")).unwrap();
    let job = claim(b, &reg, "claim-a");
    let payload = job["workerInput"]["payloadJson"].as_str().unwrap();
    assert!(payload.contains("SAMPLE generated role"));
    assert!(!payload.contains("SAMPLE changed later"));
    assert_eq!(
        job["workerInput"]["payloadSha256"],
        analysis_worker::payload_hash(payload)
    );
}

#[test]
fn fixture_payload_binds_the_captured_provider_without_calling_it() {
    let f = fixture();
    let mut config = f.store.agents().unwrap().into_iter().find(|a| a.agent.id == "orchestrator").unwrap();
    config.provider = d9_flow_server::agents::AgentProvider::AnthropicApi;
    config.model = "fixture-model".into();
    config.reasoning_effort.clear();
    f.store.save_agent(config.clone(), Some("orchestrator")).unwrap();
    let saved = save(&f, "PROVIDER-CAPTURE");
    config.provider = d9_flow_server::agents::AgentProvider::Codex;
    config.model.clear();
    f.store.save_agent(config, Some("orchestrator")).unwrap();
    let b = f.runner.broker().unwrap();
    let reg = register(b, "provider-session");
    f.runner.start(saved["ticketKey"].as_str().unwrap(), start(&saved, "provider-start")).unwrap();
    let job = claim(b, &reg, "provider-claim");
    let raw = job["workerInput"]["payloadJson"].as_str().unwrap();
    let payload: Value = serde_json::from_str(raw).unwrap();
    assert_eq!(payload["agents"][0]["provider"], "anthropic-api");
    assert_eq!(payload["agents"][0]["model"], "fixture-model");
    assert_eq!(job["workerInput"]["payloadSha256"], analysis_worker::payload_hash(raw));
    let mut changed: analysis_worker::Payload = serde_json::from_str(raw).unwrap();
    changed.agents[0].provider = d9_flow_server::agents::AgentProvider::GeminiApi;
    let changed = serde_json::to_string(&changed).unwrap();
    assert_ne!(analysis_worker::payload_hash(&changed), analysis_worker::payload_hash(raw));
    let mut tampered: FixtureInput = serde_json::from_value(job["workerInput"].clone()).unwrap();
    tampered.payload_json = changed;
    assert!(analysis_worker::validate_input(&tampered).is_err());
}

/**
 * Both strict enum alternatives reject duplicate inner result fields rather than discarding ambiguity.
 */
#[test]
fn duplicate_fixture_result_fields_are_refused() {
    let f = fixture();
    let saved = save(&f, "DUPLICATE-1");
    let b = f.runner.broker().unwrap();
    let reg = register(b, "session-a");
    f.runner
        .start(
            saved["ticketKey"].as_str().unwrap(),
            start(&saved, "start-a"),
        )
        .unwrap();
    let job = claim(b, &reg, "claim-a");
    let request = result_request(&reg, &job).to_string();
    let bad = request.replace(
        "\"payloadSha256\":",
        "\"payloadSha256\":\"duplicate\",\"payloadSha256\":",
    );
    assert!(serde_json::from_str::<d9_flow_server::broker::ResultRequest>(&bad).is_err());
}

/**
 * The selected route version and contract version cannot fall back to the original SAMPLE path.
 */
#[tokio::test]
async fn route_and_contract_versions_remain_separate() {
    let f = fixture();
    let (status, _) = post(
        f.app.clone(),
        "/api/worker-broker/v1/claim",
        &json!({}),
        Some(&format!("Bearer {CAP}")),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let mut request = json!({"protocolVersion":1,"brokerId":"broker-a","sessionId":"session-a","requestId":"register-a","imageId":IMAGE,"profileHash":PROFILE_HASH,"ready":true,"proof":proof()});
    assert!(
        f.runner
            .broker()
            .unwrap()
            .register(decode(request.clone()))
            .is_err()
    );
    request["protocolVersion"] = json!(2);
    assert!(f.runner.broker().unwrap().register(decode(request)).is_ok());
}
