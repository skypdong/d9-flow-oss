//! Generated BA cases. The ignored server is built only into the Docker test image.

use super::{Status, plan};
use crate::{
    api::{AppState, router},
    config::Config,
    domain::Workflow,
    runner::{RunnerSettings, RunnerSupervisor, StartRequest},
    storage::Store,
};
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};

const CASES: [(&str, &str, Status, &str); 4] = [
    (
        "BA-SPEC-FAILED",
        "Write specification",
        Status::Failed,
        "failed",
    ),
    ("BA-REPORT-FAILED", "Write report", Status::Failed, "failed"),
    (
        "BA-SPEC-CANCELLED",
        "Write specification",
        Status::Cancelled,
        "cancelled",
    ),
    (
        "BA-REPORT-CANCELLED",
        "Write report",
        Status::Cancelled,
        "cancelled",
    ),
];

fn workflow() -> Workflow {
    let saved: Workflow =
        serde_json::from_str(include_str!("../test-fixtures/ba-workflow.json")).unwrap();
    crate::domain::validate(saved).unwrap()
}

/**
 * Builds the ordinary app over a generated catalog, then seeds four actual supervisor attempts.
 * The branch evaluator is supplied directly by this compiled test, outside the HTTP routes.
 */
fn fixture(config: Config) -> AppState {
    let store = Arc::new(Store::open(&config.data_dir).unwrap());
    let runner = RunnerSupervisor::new(
        store.clone(),
        RunnerSettings {
            workflow_simulation_enabled: true,
            ..RunnerSettings::default()
        },
    );
    let state = AppState::new(config, store.clone()).with_runner(runner.clone());
    let workflow = workflow();
    store.save(workflow.clone(), None).unwrap();
    for (ticket, branch, outcome, expected) in CASES {
        let run = store
            .create_run(serde_json::from_value(json!({
                "source": "Manual", "ticket": ticket, "ticketText": "Generated BA branch fixture.",
                "workflowId": workflow.id, "maxConcurrentWorkers": 2
            })).unwrap())
            .unwrap();
        let request = StartRequest {
            action: "analyze".into(),
            dry_run: true,
            confirm_code_changes: false,
            expected_updated_at: run["updatedAt"].as_str().unwrap().into(),
            request_id: format!("fixture-{ticket}"),
        };
        let key = run["ticketKey"].as_str().unwrap();
        let id = runner
            .simulate_workflow(key, &request, |step| {
                if step.name == branch {
                    outcome
                } else {
                    assert_ne!(step.name, "Review", "Review must never be evaluated");
                    Status::Complete
                }
            })
            .unwrap();
        let detail = store.run(key).unwrap();
        let report = &detail["workflowSimulation"];
        assert_eq!(detail["execution"]["state"], expected);
        assert_eq!(report["status"], expected);
        assert_eq!(report["executionId"], id);
        let steps = report["steps"].as_array().unwrap();
        let review = steps.iter().find(|step| step["name"] == "Review").unwrap();
        assert_eq!(review["status"], "blocked");
        assert_eq!(review["batch"], Value::Null);
        assert_eq!(review["artifactPath"], Value::Null);
        let interrupted = steps.iter().find(|step| step["name"] == branch).unwrap();
        assert_eq!(interrupted["batch"], 2);
        assert_eq!(interrupted["status"], expected);
        assert_eq!(interrupted["artifactPath"], Value::Null);
        let peer = steps
            .iter()
            .find(|step| {
                matches!(
                    step["name"].as_str(),
                    Some("Write specification" | "Write report")
                ) && step["name"] != branch
            })
            .unwrap();
        assert_eq!(peer["batch"], 2);
        assert_eq!(peer["status"], "complete");
        let path = peer["artifactPath"].as_str().unwrap();
        let file = store.run_file_for_execution(key, path, Some(&id)).unwrap();
        assert!(file.content.starts_with("# SAMPLE"));
        for flag in [
            "analysisAvailable",
            "implementationAvailable",
            "dryRunAvailable",
            "liveExecutionAvailable",
        ] {
            assert_eq!(runner.runtime()[flag], false);
        }
        println!("BA_RESULT {ticket} workflow={expected} review=blocked sibling=complete");
    }
    state
}

/**
 * Checks persisted status and sample availability for both branches on the ordinary run model.
 */
#[test]
fn ba_branch_interruptions_persist_without_dispatching_review() {
    let data = tempfile::tempdir().unwrap();
    let config = Config {
        api_port: crate::config::DEFAULT_API_PORT,
        frontend_port: crate::config::DEFAULT_FRONTEND_PORT,
        data_dir: data.path().to_owned(),
        repository_root: None,
    };
    let state = fixture(config);
    let runs = state.store.runs().unwrap();
    let selected = runs
        .as_array()
        .unwrap()
        .iter()
        .find(|run| run["sourceTicketId"] == CASES[0].0)
        .unwrap();
    let key = selected["ticketKey"].as_str().unwrap();
    drop(state);
    let reopened = Store::open(data.path()).unwrap();
    let detail = reopened.run(key).unwrap();
    assert_eq!(detail["workflowSimulation"]["status"], "failed");
    assert!(detail["artifacts"].as_array().unwrap().iter().any(|file| {
        file["relativePath"].as_str().unwrap().starts_with("analysis/workflow")
    }));
}

/**
 * Ensures a real simulated failure determines the aggregate result in a mixed batch.
 */
#[test]
fn failure_takes_precedence_over_cancellation_in_the_same_batch() {
    let workflow = workflow();
    for first in [Status::Failed, Status::Cancelled] {
        let report = plan(&workflow, 2, "fixture-attempt", |step| {
            match step.name.as_str() {
                "Write specification" => first,
                "Write report" if first == Status::Failed => Status::Cancelled,
                "Write report" => Status::Failed,
                "Review" => panic!("Review must never be evaluated"),
                _ => Status::Complete,
            }
        })
        .unwrap();
        assert_eq!(report.status, Status::Failed);
        assert!(
            report
                .steps
                .iter()
                .any(|step| step.name == "Review" && step.status == Status::Blocked)
        );
    }
}

#[test]
fn reviews_pause_separately_and_retries_do_not_skip_the_next_gate() {
    let graph: Workflow = serde_json::from_value(json!({
        "id":"reviews", "name":"Reviews",
        "steps":[{"id":"first","type":"review","name":"First"},
                 {"id":"second","type":"review","name":"Second"},
                 {"id":"done","type":"end","name":"Done"}],
        "connections":[{"from":"first","to":"second"},{"from":"second","to":"done"}]
    })).unwrap();
    let graph = crate::domain::validate(graph).unwrap();
    let mut report = plan(&graph, 1, "attempt", |_| Status::Complete).unwrap();
    report.updated_at = "checkpoint-one".into();
    let first: super::ReviewRequest = serde_json::from_value(json!({"executionId":"attempt","stepId":"first","expectedUpdatedAt":"checkpoint-one"})).unwrap();
    assert!(report.approve_review(&first).unwrap());
    report = super::advance(&graph, 1, report, |_| Status::Complete).unwrap();
    report.updated_at = "checkpoint-two".into();
    assert_eq!(report.status, Status::WaitingReview);
    assert!(!report.approve_review(&first).unwrap());
    assert_eq!(report.steps[1].status, Status::WaitingReview);
    let second: super::ReviewRequest = serde_json::from_value(json!({"executionId":"attempt","stepId":"second","expectedUpdatedAt":"checkpoint-two"})).unwrap();
    assert!(report.approve_review(&second).unwrap());
    let report = super::advance(&graph, 1, report, |_| Status::Complete).unwrap();
    assert_eq!(report.status, Status::Complete);
    assert_eq!(report.approvals.len(), 2);
}

/**
 * Serves the generated attempts through the real router for the Docker browser check.
 * Normal Cargo tests skip this server, and normal release builds omit the entire module.
 */
#[tokio::test]
#[ignore = "requires the isolated Docker browser-test container"]
async fn serve_ba_interruption_fixture() {
    let mut config = Config::from_env().unwrap();
    assert_eq!(config.data_dir, Path::new("/var/lib/d9-flow"));
    let data = tempfile::tempdir_in(&config.data_dir).unwrap();
    config.data_dir = data.path().to_owned();
    config.repository_root = None;
    let listener = tokio::net::TcpListener::bind(config.address())
        .await
        .unwrap();
    axum::serve(listener, router(fixture(config)))
        .await
        .unwrap();
}
