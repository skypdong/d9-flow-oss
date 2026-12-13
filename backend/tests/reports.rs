//! Verifies offline PR feedback scopes and persistent, immutable snapshots.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use d9_flow_server::{
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    storage::Store,
};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::{path::Path, sync::Arc};
use tower::ServiceExt;

const REPORT: &str = "/api/reports/pr-feedback";
const PREVIEW: &str = "/api/reports/pr-feedback/preview";
const SNAPSHOTS: &str = "/api/reports/pr-feedback/snapshots";

/**
 * Builds an execution-disabled router against a disposable catalog directory.
 */
fn fixture(dir: &Path) -> Router {
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: dir.to_owned(),
        repository_root: None,
    };
    router(AppState::new(config, Arc::new(Store::open(dir).unwrap())))
}

/**
 * Sends a same-origin request without starting a real worker or provider.
 */
async fn send(app: &Router, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("host", format!("127.0.0.1:{DEFAULT_API_PORT}"))
        .header("content-type", "application/json")
        .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
        .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/**
 * Tracks Sprint 1 and Sprint 2 with repository-scoped, server-calculated evidence.
 */
#[tokio::test]
#[ignore = "The source ZIP omits the PR feedback demo dataset"]
async fn generated_sprints_and_repository_scope_have_consistent_counts() {
    let directory = tempfile::tempdir().unwrap();
    let app = fixture(directory.path());
    let (status, catalog) = send(&app, "GET", REPORT, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(catalog["sprints"].as_array().unwrap().len(), 2);
    assert_eq!(
        catalog["repositories"],
        json!(["sample/portal", "sample/service"])
    );

    let (status, first) = send(
        &app,
        "GET",
        &format!("{PREVIEW}?sprintId=sample-sprint-1"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let report = &first["report"];
    assert_eq!(report["pullRequestCount"], 3);
    assert_eq!(report["comments"].as_array().unwrap().len(), 4);
    assert_eq!(report["openCount"], 2);
    assert_eq!(
        report["themes"][0],
        json!({"name": "Test coverage", "count": 2})
    );
    assert_eq!(
        report["comments"][0]["prNumber"],
        report["comments"][2]["prNumber"]
    );
    assert_ne!(
        report["comments"][0]["repository"],
        report["comments"][2]["repository"]
    );

    let (status, second) = send(
        &app,
        "GET",
        &format!("{PREVIEW}?sprintId=sample-sprint-2&repository=sample%2Fservice"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let report = &second["report"];
    assert_eq!(report["pullRequestCount"], 2);
    assert_eq!(report["openCount"], 2);
    let rows = report["comments"].as_array().unwrap();
    assert_eq!(rows.len(), 3);
    assert!(rows.iter().all(|row| row["repository"] == "sample/service"));
    let (status, _) = send(&app, "GET", &format!("{PREVIEW}?sprintId=missing"), None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _) = send(
        &app,
        "GET",
        &format!("{PREVIEW}?sprintId=sample-sprint-2&repository=unknown"),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}

/**
 * Preserves exact preview evidence across retries and restarts, with no user-supplied metrics.
 */
#[tokio::test]
#[ignore = "The source ZIP omits the PR feedback demo dataset"]
async fn saved_report_snapshots_reject_changed_previews_and_reopen_after_restart() {
    let directory = tempfile::tempdir().unwrap();
    let app = fixture(directory.path());
    let (_, first) = send(
        &app,
        "GET",
        &format!("{PREVIEW}?sprintId=sample-sprint-1"),
        None,
    )
    .await;
    let (_, second) = send(
        &app,
        "GET",
        &format!("{PREVIEW}?sprintId=sample-sprint-2"),
        None,
    )
    .await;
    let save = |id: &str, preview: &Value| {
        json!({
            "id": id, "filter": preview["report"]["filter"], "revision": preview["revision"]
        })
    };
    let (_, before) = send(&app, "GET", REPORT, None).await;
    assert_eq!(before["snapshots"], json!([]));
    let mut stale = save("first", &first);
    stale["revision"] = second["revision"].clone();
    let (status, _) = send(&app, "POST", SNAPSHOTS, Some(stale)).await;
    assert_eq!(status, StatusCode::CONFLICT);

    let first_save = save("first", &first);
    let (status, captured) = send(&app, "POST", SNAPSHOTS, Some(first_save.clone())).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(captured["preview"], first);
    let (status, retried) = send(&app, "POST", SNAPSHOTS, Some(first_save)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(retried, captured);
    let (status, _) = send(&app, "POST", SNAPSHOTS, Some(save("first", &second))).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let (status, newer) = send(&app, "POST", SNAPSHOTS, Some(save("second", &second))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(newer["preview"], second);

    drop(app);
    let reopened = fixture(directory.path());
    let (status, catalog) = send(&reopened, "GET", REPORT, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(catalog["snapshots"].as_array().unwrap().len(), 2);
    assert_eq!(catalog["snapshots"][0]["id"], "second");
    let (status, stored) = send(&reopened, "GET", &format!("{SNAPSHOTS}/first"), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stored, captured);
    let (status, missing) = send(&reopened, "GET", &format!("{SNAPSHOTS}/missing"), None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["message"], "Report snapshot not found.");
}
