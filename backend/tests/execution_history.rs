//! Additive execution history compatibility and fail-closed intent gates without launching any worker.
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::{
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    runner::RunnerSupervisor,
    runs::RunInput,
    storage::Store,
};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tower::ServiceExt;

/**
 * Keeps every catalog/path used by history tests independent of user data.
 */
struct Fixture {
    _data: tempfile::TempDir,
    _project: tempfile::TempDir,
    app: Router,
    saved: Value,
}

/**
 * Creates historical terminal records, including a legacy latest simulation and an optional unknown older intent.
 */
fn environment(unknown_older: bool) -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    let store =
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap();
    let input:RunInput=serde_json::from_value(json!({"source":"Manual","ticket":"HISTORY-1","mode":"AnalyzeOnly","projectRoot":project.path().to_string_lossy(),"ticketText":"Generated history"})).unwrap();
    let saved = store.create_run(input).unwrap();
    drop(store);
    let attempt = |id: &str, dry: bool| {
        json!({"execution":{"executionId":id,"dryRun":dry,"state":"completed","startedAt":"2026-11-19T00:00:00Z","endedAt":"2026-11-19T00:00:01Z","exitCode":0,"diagnostic":"Generated historical fixture"},
        "request":{"action":"analyze","dryRun":dry,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":id}})
    };
    let mut attempts = Vec::new();
    if unknown_older {
        attempts.push(attempt("exec-unknown", false));
    }
    attempts.push(attempt("exec-legacy", true));
    for item in &attempts {
        fs::create_dir_all(
            data.path()
                .join("executions")
                .join(saved["ticketKey"].as_str().unwrap())
                .join(item["execution"]["executionId"].as_str().unwrap())
                .join("squad/runs")
                .join(saved["ticketKey"].as_str().unwrap()),
        )
        .unwrap();
    }
    let path = data.path().join("runs.json");
    let mut records: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    records[0]["executions"] = json!(attempts);
    fs::write(path, records.to_string()).unwrap();
    let store = Arc::new(
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap(),
    );
    // No allowed request launches this executable; unknown history must be rejected before spawn.
    let runner = RunnerSupervisor::fixture(
        store.clone(),
        data.path().join("must-not-launch-history-worker.exe"),
        Vec::new(),
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: data.path().to_owned(),
        repository_root: Some(project.path().to_owned()),
    };
    let app = router(AppState::new(config, store).with_runner(runner));
    Fixture {
        _data: data,
        _project: project,
        app,
        saved,
    }
}

/**
 * Reads and attempts start through authoritative HTTP gates without binding a socket.
 */
async fn send(app: Router, method: &str, path: &str, value: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:5090")
        .header("content-type", "application/json")
        .body(Body::from(if value.is_null() {
            String::new()
        } else {
            value.to_string()
        }))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/**
 * Keeps an unknown older intent from being hidden by a valid latest simulation.
 */
#[tokio::test]
async fn unknown_older_history_disables_both_starts_and_matches_conflict() {
    let fixture = environment(true);
    let path = format!(
        "/api/agents/runs/{}",
        fixture.saved["ticketKey"].as_str().unwrap()
    );
    let (status, detail) = send(fixture.app.clone(), "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["capabilities"]["canSimulate"], false);
    assert_eq!(detail["capabilities"]["canAnalyze"], false);
    assert_eq!(detail["capabilities"]["canStart"], false);
    let payload = json!({"action":"analyze","dryRun":true,"confirmCodeChanges":false,"expectedUpdatedAt":fixture.saved["updatedAt"],"requestId":"new-intent"});
    assert_eq!(
        send(fixture.app, "POST", &(path + "/start"), payload)
            .await
            .0,
        StatusCode::CONFLICT
    );
}

/**
 * Preserves historical dryRun=true records which predate the explicit kind field.
 */
#[tokio::test]
async fn legacy_missing_kind_simulation_remains_eligible() {
    let fixture = environment(false);
    let path = format!(
        "/api/agents/runs/{}",
        fixture.saved["ticketKey"].as_str().unwrap()
    );
    let (status, detail) = send(fixture.app, "GET", &path, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(detail["capabilities"]["canSimulate"], true);
    assert_eq!(detail["execution"]["dryRun"], true);
}
