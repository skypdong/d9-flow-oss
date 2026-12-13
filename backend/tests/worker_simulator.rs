//! Deterministic SAMPLE protocol checks; no Docker, source repository or provider is invoked.

use d9_flow_server::worker_simulator::{
    JobInput, MAX_FRAME_BYTES, MAX_INPUT_BYTES, MAX_STDOUT_BYTES, WorkerResult, emit_simulation,
    read_input, sample_artifacts, sample_result, validate_input, validate_result,
};
use serde_json::{Value, json};
use std::{collections::BTreeSet, time::Duration};

/**
 * Supplies only generated opaque protocol identities, independently of saved user intake.
 * Returns: a strict fixture without ticket contents, agent context, models or source paths.
 */
fn input() -> JobInput {
    JobInput {
        protocol_version: 1,
        job_id: "job-fixture".into(),
        execution_id: "exec-fixture".into(),
        run_id: "run-fixture".into(),
        nonce: "a".repeat(32),
        fence: 1,
        profile_hash: "b".repeat(64),
    }
}

/**
 * Rejects hidden command/context channels and ambiguous JSON before producing sample output.
 */
#[test]
fn bounded_input_rejects_unknown_duplicate_and_trailing_fields() {
    let bytes = serde_json::to_vec(&input()).unwrap();
    assert_eq!(read_input(bytes.as_slice()).unwrap(), input());
    for field in [
        "ticketText",
        "customPrompt",
        "model",
        "agentInstructions",
        "projectRoot",
        "command",
        "delay",
    ] {
        let mut value = serde_json::to_value(input()).unwrap();
        value[field] = json!("FORBIDDEN-CONTEXT");
        assert!(
            read_input(value.to_string().as_bytes()).is_err(),
            "accepted {field}"
        );
    }
    let duplicate = String::from_utf8(bytes.clone())
        .unwrap()
        .replacen('{', "{\"fence\":1,", 1);
    assert!(read_input(duplicate.as_bytes()).is_err());
    let mut trailing = bytes;
    trailing.extend_from_slice(b" {}");
    assert!(read_input(trailing.as_slice()).is_err());
    assert!(read_input(&b""[..]).is_err());
    assert!(read_input(vec![b' '; MAX_INPUT_BYTES + 1].as_slice()).is_err());
}

/**
 * Exercises every identity discriminator independently rather than relying on path names alone.
 */
#[test]
fn malformed_identity_and_unsupported_protocol_fail_closed() {
    let original = serde_json::to_value(input()).unwrap();
    for (field, value) in [
        ("protocolVersion", json!(2)),
        ("jobId", json!("../job")),
        ("executionId", json!("a/b")),
        ("runId", json!("C:\\repository")),
        ("nonce", json!("A".repeat(32))),
        ("fence", json!(0)),
        ("profileHash", json!("not-a-profile")),
    ] {
        let mut changed = original.clone();
        changed[field] = value;
        let changed: JobInput = serde_json::from_value(changed).unwrap();
        assert!(validate_input(&changed).is_err(), "accepted {field}");
    }
}

/**
 * Checks the closed output contract against independent path/schema-stage expectations.
 */
#[test]
fn canonical_bundle_is_literal_sample_with_no_implementation_work() {
    let artifacts = sample_artifacts(&input().run_id).unwrap();
    let expected: BTreeSet<_> = [
        "analysis/requirements.md",
        "analysis/specification.md",
        "analysis/requirement-summary.md",
        "analysis/scope-map.md",
        "analysis/implementation-plan.md",
        "analysis/checklist.md",
        "analysis/open-questions.md",
        "analysis/orchestrator-intake.json",
        "analysis/ba-analysis.json",
        "assignments/orchestrator-decision.json",
    ]
    .into_iter()
    .collect();
    assert_eq!(
        artifacts
            .iter()
            .map(|artifact| artifact.path.as_str())
            .collect::<BTreeSet<_>>(),
        expected
    );
    assert_eq!(artifacts.len(), expected.len());
    for artifact in &artifacts {
        assert!(artifact.content.contains("SAMPLE:"));
        assert!(artifact.content.contains(
            "No requirements analysis, model call, repository inspection, or code change occurred."
        ));
        if artifact.path.ends_with(".json") {
            let value: Value = serde_json::from_str(&artifact.content).unwrap();
            assert_eq!(value["ticketKey"], input().run_id);
            assert_eq!(value["status"], "ready");
            if artifact.path == "analysis/ba-analysis.json" {
                for role in [
                    "dbRequired",
                    "beDbRequired",
                    "feRequired",
                    "reviewRequired",
                    "verificationRequired",
                ] {
                    assert_eq!(value["workstreams"][role], false);
                }
                assert!(value["implementationPlan"].as_array().unwrap().is_empty());
            } else {
                assert_eq!(
                    value["currentPhase"],
                    if artifact.path.contains("intake") {
                        "intake"
                    } else {
                        "assignment"
                    }
                );
                assert!(value["blockers"].as_array().unwrap().is_empty());
                for role in value["agentPlan"].as_array().unwrap() {
                    assert_eq!(role["required"], false);
                }
            }
        }
    }
}

/**
 * Fences all late/wrong callbacks and refuses missing/duplicate/extra or noncanonical artifacts.
 */
#[test]
fn result_binding_rejects_every_identity_change_and_content_substitution() {
    let claim = input();
    let canonical = sample_result(&claim).unwrap();
    assert!(validate_result(&claim, &canonical).is_ok());
    let original = serde_json::to_value(&canonical).unwrap();
    for (field, replacement) in [
        ("type", json!("progress")),
        ("protocolVersion", json!(2)),
        ("jobId", json!("job-other")),
        ("executionId", json!("exec-other")),
        ("runId", json!("run-other")),
        ("nonce", json!("c".repeat(32))),
        ("fence", json!(2)),
        ("profileHash", json!("d".repeat(64))),
    ] {
        let mut changed = original.clone();
        changed[field] = replacement;
        let changed: WorkerResult = serde_json::from_value(changed).unwrap();
        assert!(
            validate_result(&claim, &changed).is_err(),
            "accepted {field}"
        );
    }
    let mut missing = canonical.clone();
    missing.artifacts.pop();
    assert!(validate_result(&claim, &missing).is_err());
    let mut duplicate = canonical.clone();
    duplicate.artifacts[1] = duplicate.artifacts[0].clone();
    assert!(validate_result(&claim, &duplicate).is_err());
    let mut extra = canonical.clone();
    extra.artifacts[0].path = "source/ticket.md".into();
    assert!(validate_result(&claim, &extra).is_err());
    let mut substitution = canonical.clone();
    substitution.artifacts[0].content = "Real requirements approved".into();
    assert!(validate_result(&claim, &substitution).is_err());
    let mut oversized = canonical;
    oversized.artifacts[0].content = "x".repeat(MAX_STDOUT_BYTES + 1);
    assert!(validate_result(&claim, &oversized).is_err());
}

/**
 * Confirms the complete generated stream fits the host prefix and contains exactly one final result.
 */
#[test]
fn progress_and_result_frames_are_bounded_and_echo_the_same_fence() {
    let claim = input();
    let mut bytes = Vec::new();
    emit_simulation(&claim, &mut bytes, Duration::ZERO).unwrap();
    assert!(bytes.len() < MAX_STDOUT_BYTES);
    let lines: Vec<_> = bytes
        .split(|byte| *byte == b'\n')
        .filter(|line| !line.is_empty())
        .collect();
    assert_eq!(lines.len(), 4);
    for (index, line) in lines.iter().enumerate() {
        assert!(line.len() <= MAX_FRAME_BYTES);
        let value: Value = serde_json::from_slice(line).unwrap();
        for field in [
            "protocolVersion",
            "jobId",
            "executionId",
            "runId",
            "nonce",
            "fence",
            "profileHash",
        ] {
            assert_eq!(value[field], serde_json::to_value(&claim).unwrap()[field]);
        }
        assert_eq!(
            value["type"],
            if index == 3 { "result" } else { "progress" }
        );
    }
    let result: WorkerResult = serde_json::from_slice(lines[3]).unwrap();
    validate_result(&claim, &result).unwrap();
    let mut no_output = Vec::new();
    assert!(emit_simulation(&claim, &mut no_output, Duration::from_secs(3)).is_err());
    assert!(no_output.is_empty());
}
