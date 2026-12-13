use axum::{body::Body, http::{Request, StatusCode}};
use d9_flow_server::{api::{router, AppState}, config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT}, storage::Store};
use http_body_util::BodyExt;
use serde_json::{Value, json};
use std::sync::Arc;
use tower::ServiceExt;

async fn send(app: &axum::Router, method: &str, path: &str, value: Value) -> (StatusCode, Value) {
    let response = app.clone().oneshot(Request::builder().method(method).uri(path).header("host", "127.0.0.1:5090").header("content-type", "application/json").body(Body::from(value.to_string())).unwrap()).await.unwrap();
    let status = response.status();
    (status, serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap())
}

#[tokio::test]
async fn member_and_ticket_records_persist_and_protect_assignments() {
    let folder = tempfile::tempdir().unwrap();
    let config = Config { api_port: DEFAULT_API_PORT, frontend_port: DEFAULT_FRONTEND_PORT, data_dir: folder.path().into(), repository_root: None };
    let app = router(AppState::new(config, Arc::new(Store::open(folder.path()).unwrap())));
    assert_eq!(send(&app, "POST", "/api/team/members", json!({"id":"person1","firstName":"Ada","lastName":"Lovelace","github":"ada"})).await.0, StatusCode::OK);
    let ticket = json!({"id":"ticket1","key":"APP-1","name":"Improve search","memberId":"person1","sprint":"Sprint 1","storyPoints":3,"devPoints":2,"qaPoints":1,"completedDate":"2026-12-02"});
    assert_eq!(send(&app, "POST", "/api/tickets", ticket.clone()).await.0, StatusCode::OK);
    let mut duplicate = ticket.clone(); duplicate["id"] = json!("ticket2"); duplicate["key"] = json!("app-1");
    assert_eq!(send(&app, "POST", "/api/tickets", duplicate).await.0, StatusCode::CONFLICT);
    let mut invalid = ticket.clone(); invalid["id"] = json!("other"); invalid["key"] = json!("APP-2"); invalid["memberId"] = json!("missing");
    assert_eq!(send(&app, "POST", "/api/tickets", invalid).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(send(&app, "DELETE", "/api/team/members/person1", Value::Null).await.0, StatusCode::CONFLICT);
    drop(app);
    let reopened = Store::open(folder.path()).unwrap();
    let saved = reopened.team_workspace().unwrap();
    assert_eq!(saved.members[0].github, "ada");
    assert_eq!(saved.tickets[0].sprint, "Sprint 1");
    assert_eq!(saved.tickets[0].story_points, Some(3.0));
}

#[tokio::test]
async fn sprint_dates_names_and_assignments_are_preserved() {
    let folder = tempfile::tempdir().unwrap();
    let config = Config { api_port: DEFAULT_API_PORT, frontend_port: DEFAULT_FRONTEND_PORT, data_dir: folder.path().into(), repository_root: None };
    let app = router(AppState::new(config, Arc::new(Store::open(folder.path()).unwrap())));
    let sprint = json!({"id":"sprint1","name":"Sprint 1","startDate":"2026-12-01","endDate":"2026-12-14","status":"Planned"});
    let mut invalid = sprint.clone(); invalid["endDate"] = json!("2026-11-01");
    assert_eq!(send(&app, "POST", "/api/sprints", invalid).await.0, StatusCode::BAD_REQUEST);
    assert_eq!(send(&app, "POST", "/api/sprints", sprint.clone()).await.0, StatusCode::OK);
    let ticket = json!({"id":"task1","name":"Test task","sprint":"Sprint 1"});
    assert_eq!(send(&app, "POST", "/api/tickets", ticket).await.0, StatusCode::OK);
    assert_eq!(send(&app, "DELETE", "/api/sprints/sprint1", Value::Null).await.0, StatusCode::CONFLICT);
    let mut renamed = sprint; renamed["name"] = json!("Renamed sprint"); renamed["status"] = json!("Active");
    let (status, result) = send(&app, "PUT", "/api/sprints/sprint1", renamed).await;
    assert_eq!(status, StatusCode::OK); assert_eq!(result["tickets"][0]["sprint"], "Renamed sprint");
    drop(app);
    let saved = Store::open(folder.path()).unwrap().team_workspace().unwrap();
    assert_eq!(saved.sprints[0].name, "Renamed sprint");
    assert_eq!(saved.tickets[0].sprint, "Renamed sprint");
}
