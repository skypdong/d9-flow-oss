//! Deterministic contract and stage-control tests with a fixed worker binary; no model or provider.
use d9_flow_server::{analysis_worker::*, worker_simulator};
use serde_json::{Value, json};
use std::time::Duration;

/**
 * Constructs the exact small two-role payload without reading personal or catalog data.
 */
fn input(scenario: Scenario) -> FixtureInput {
    let agent = |id| json!({"id":id,"context":"SAMPLE role context","scope":"supplied text only","mustDo":"return SAMPLE","mustNotDo":"call providers","allowedPaths":[],"model":"","reasoningEffort":""});
    let payload = json!({"ticketText":"SAMPLE supplied requirement","customPrompt":"SAMPLE report","agents":[agent("orchestrator"),agent("ba-analyst")]}).to_string();
    FixtureInput {
        protocol_version: 2,
        job_id: "job-test".into(),
        execution_id: "exec-test".into(),
        run_id: "FIXTURE-1".into(),
        nonce: "a".repeat(32),
        fence: 1,
        profile_hash: PROFILE_HASH.into(),
        payload_sha256: payload_hash(&payload),
        payload_json: payload,
        scenario,
    }
}

/**
 * Identity, strict nested payloads and encoded bounds must hold before any stage runs.
 */
#[test]
fn strict_identity_context_and_input_bounds() {
    let good = input(Scenario::Ready);
    assert!(validate_input(&good).is_ok());
    let raw = serde_json::to_string(&good).unwrap();
    for bad in [
        raw.replace(
            "\"protocolVersion\":2",
            "\"protocolVersion\":2,\"protocolVersion\":2",
        ),
        raw.replace(
            "\"protocolVersion\":2",
            "\"unknown\":true,\"protocolVersion\":2",
        ),
        format!("{raw} {{}}"),
        "x".repeat(worker_simulator::MAX_INPUT_BYTES + 1),
    ] {
        assert!(read_input(bad.as_bytes()).is_err());
    }
    for defect in [
        "version",
        "hash",
        "profile",
        "role",
        "unknown",
        "duplicate",
        "oversize",
        "identity",
    ] {
        let mut bad = good.clone();
        match defect {
            "version" => bad.protocol_version = 1,
            "hash" => bad.payload_sha256 = "b".repeat(64),
            "profile" => bad.profile_hash = "b".repeat(64),
            "identity" => bad.fence = 0,
            "role" => bad.payload_json = bad.payload_json.replace("ba-analyst", "db"),
            "unknown" => {
                bad.payload_json = bad.payload_json.replacen('{', "{\"command\":\"never\",", 1)
            }
            "duplicate" => {
                bad.payload_json = bad.payload_json.replace(
                    "\"ticketText\":",
                    "\"ticketText\":\"duplicate\",\"ticketText\":",
                )
            }
            "oversize" => {
                bad.payload_json = bad
                    .payload_json
                    .replace("SAMPLE supplied requirement", &"x".repeat(4096))
            }
            _ => unreachable!(),
        }
        if !["hash", "version", "profile", "identity"].contains(&defect) {
            bad.payload_sha256 = payload_hash(&bad.payload_json);
        }
        assert!(validate_input(&bad).is_err(), "{defect}");
    }
}

/**
 * Every stage consumes the captured context and digest of its validated predecessor.
 */
#[test]
fn ready_pipeline_binds_order_context_and_returned_documents() {
    let input = input(Scenario::Ready);
    let result = execute(&input).unwrap();
    assert_eq!(
        result.completed_stages,
        ["intake", "analysis", "assignment"]
    );
    assert_eq!(result.artifacts.len(), 10);
    let stages = [
        "analysis/orchestrator-intake.json",
        "analysis/ba-analysis.json",
        "assignments/orchestrator-decision.json",
    ];
    let mut previous = input.payload_sha256.clone();
    for (phase, path) in ["intake", "analysis", "assignment"].iter().zip(stages) {
        let artifact = result.artifacts.iter().find(|a| a.path == path).unwrap();
        let value: Value = serde_json::from_str(&artifact.content).unwrap();
        validate_stage(phase, &value, &input.run_id).unwrap();
        if *phase == "intake" {
            assert_eq!(value["nextAgent"], "ba-analyst");
        }
        assert!(artifact.content.contains(&previous));
        assert!(artifact.content.contains(&input.payload_sha256));
        for doc in value["artifactContents"].as_array().unwrap() {
            assert!(
                result
                    .artifacts
                    .iter()
                    .any(|a| a.path == doc["path"].as_str().unwrap()
                        && a.content == doc["content"].as_str().unwrap())
            );
        }
        previous = payload_hash(&artifact.content);
    }
    let mut changed = input.clone();
    changed.payload_json = changed
        .payload_json
        .replace("SAMPLE report", "SAMPLE changed");
    changed.payload_sha256 = payload_hash(&changed.payload_json);
    assert_ne!(execute(&changed).unwrap().artifacts, result.artifacts);
}

/**
 * Non-ready BA outcomes stop before assignment; executor failure cannot become a result.
 */
#[test]
fn partial_outcomes_stop_and_failures_remain_failures() {
    for (case, outcome) in [
        (Scenario::NeedsUserInput, "needs-user-input"),
        (Scenario::Blocked, "blocked"),
        (Scenario::NoActionNeeded, "no-action-needed"),
    ] {
        let result = execute(&input(case)).unwrap();
        assert_eq!(result.fixture_outcome, outcome);
        assert_eq!(result.completed_stages, ["intake", "analysis"]);
        assert!(
            !result
                .artifacts
                .iter()
                .any(|a| a.path.contains("specification") || a.path.contains("assignments/"))
        );
    }
    assert!(execute(&input(Scenario::Failed)).is_err());
}

/**
 * Process success cannot substitute for validated phase/identity, path ownership and canonical bytes.
 */
#[test]
fn result_and_stage_substitutions_are_rejected() {
    let input = input(Scenario::Ready);
    let good = execute(&input).unwrap();
    for defect in [
        "run",
        "fence",
        "hash",
        "path",
        "content",
        "missing",
        "duplicate",
        "order",
        "outcome",
    ] {
        let mut bad = good.clone();
        match defect {
            "run" => bad.run_id = "OTHER".into(),
            "fence" => bad.fence += 1,
            "hash" => bad.payload_sha256 = "f".repeat(64),
            "path" => bad.artifacts[0].path = "../source/ticket.md".into(),
            "content" => bad.artifacts[0].content.push('x'),
            "missing" => {
                bad.artifacts.pop();
            }
            "duplicate" => bad.artifacts.push(bad.artifacts[0].clone()),
            "order" => bad.completed_stages.swap(0, 1),
            "outcome" => bad.fixture_outcome = "blocked".into(),
            _ => unreachable!(),
        }
        assert!(validate_result(&input, &bad).is_err(), "{defect}");
    }
    let mut stage: Value = serde_json::from_str(
        &good
            .artifacts
            .iter()
            .find(|a| a.path == "analysis/orchestrator-intake.json")
            .unwrap()
            .content,
    )
    .unwrap();
    stage["currentPhase"] = json!("implementation");
    assert!(validate_stage("intake", &stage, &input.run_id).is_err());
    stage["currentPhase"] = json!("intake");
    stage["unreviewed"] = json!(true);
    assert!(validate_stage("intake", &stage, &input.run_id).is_err());
}

/**
 * Actual newline framing and stream ceilings hold; unknown entrypoint arguments cannot launch anything.
 */
#[test]
fn bounded_frames_and_closed_binary_entrypoint() {
    let input = input(Scenario::Ready);
    let mut bytes = Vec::new();
    emit_fixture(&input, &mut bytes, Duration::ZERO).unwrap();
    assert!(bytes.len() <= worker_simulator::MAX_STDOUT_BYTES);
    let frames: Vec<Value> = bytes
        .split(|b| *b == b'\n')
        .filter(|l| !l.is_empty())
        .map(|l| serde_json::from_slice(l).unwrap())
        .collect();
    assert_eq!(frames.len(), 4);
    assert_eq!(frames[3]["type"], "result");
    assert!(emit_fixture(&input, Vec::new(), Duration::from_secs(3)).is_err());
    let status = std::process::Command::new(env!("CARGO_BIN_EXE_d9-flow-analysis-worker"))
        .arg("arbitrary-command")
        .output()
        .unwrap();
    assert!(!status.status.success());
    assert!(status.stdout.is_empty());
}

/**
 * Canonical role prompts receive the saved instructions and complete validated predecessor text.
 */
#[test]
fn stage_requests_include_canonical_roles_and_prior_json() {
    let input = input(Scenario::Ready);
    let payload = validate_input(&input).unwrap();
    let prior = r#"{"ticketKey":"FIXTURE-1","requirementSummary":"SAMPLE prior response"}"#;
    let context = stage_context("assignment", &input, &payload, prior).unwrap();
    assert!(context.contains(include_str!("../../runner/prompts/orchestrator.md")));
    assert!(context.contains("SAMPLE role context"));
    assert!(context.contains(&payload.ticket_text));
    assert!(context.contains(prior));
    assert!(stage_context("implementation", &input, &payload, prior).is_err());
}

/**
 * Killing the fixed binary after each actual completion frame prevents final-result publication.
 */
#[test]
fn cancellation_after_each_stage_emits_no_final_result() {
    use std::io::{BufRead, BufReader, Write};
    use std::process::{Command, Stdio};
    for expected in ["intake", "analysis", "assignment"] {
        let input = input(Scenario::Ready);
        let mut child = Command::new(env!("CARGO_BIN_EXE_d9-flow-analysis-worker"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(&serde_json::to_vec(&input).unwrap())
            .unwrap();
        let reader = BufReader::new(child.stdout.take().unwrap());
        let (sender, receiver) = std::sync::mpsc::channel();
        let reader = std::thread::spawn(move || {
            for line in reader.lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        let mut reached = false;
        for _ in 0..3 {
            let line = match receiver.recv_timeout(Duration::from_secs(10)) {
                Ok(Ok(line)) => line,
                _ => {
                    let _ = child.kill();
                    let _ = child.wait();
                    panic!("Fixed fixture did not emit bounded stage progress");
                }
            };
            let frame: Value = serde_json::from_str(&line).unwrap();
            assert_eq!(frame["type"], "progress");
            if frame["stage"] == expected {
                reached = true;
                break;
            }
        }
        assert!(reached);
        child.kill().unwrap();
        assert!(!child.wait().unwrap().success());
        reader.join().unwrap();
        assert!(
            receiver
                .try_iter()
                .all(|line| !line.unwrap().contains("\"type\":\"result\""))
        );
    }
}
