//! Behavioral coverage for graph validation, persistence, and local HTTP boundaries.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::{
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    domain::{MAX_COORDINATE, MAX_STEPS, Workflow, validate},
    storage::Store,
};
use serde_json::{Value, json};
use std::{fs, sync::Arc};
use tempfile::TempDir;
use tower::ServiceExt;

const ROUTE: &str = "/api/agents/workflows";
const HOST: &str = "127.0.0.1:5090";

/**

* Builds a diamond graph with one fan-out and a two-parent join.

*/
fn fixture(id: &str, name: &str) -> Workflow {
    serde_json::from_value(json!({
        "id": id, "name": name, "createdAt": "untrusted", "updatedAt": "untrusted",
        "steps": [
            {"id":"start","type":"start","name":"Start","x":-9000,"y":-4000},
            {"id":"left","type":"custom","name":"Markdown","instructions":"Create a specification","agentId":"ba-analyst","agentRole":"BA / Analyst","x":300,"y":0},
            {"id":"right","type":"custom","name":"Presentation","x":300,"y":300},
            {"id":"join","type":"end","name":"Finish","x":900,"y":100}
        ],
        "connections":[{"from":"start","to":"left"},{"from":"start","to":"right"},{"from":"left","to":"join"},{"from":"right","to":"join"}]
    })).unwrap()
}

/**

* Creates an independent local API and retains its temporary directory for cleanup.

*/
fn application() -> (Router, Arc<Store>, TempDir) {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: directory.path().to_owned(),
        repository_root: None,
    };
    (
        router(AppState::new(config, store.clone())),
        store,
        directory,
    )
}

/**

* Sends JSON through the actual Axum routing, middleware, and storage adapters.

*/
async fn send(app: Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let response = app
        .oneshot(
            Request::builder()
                .method(method)
                .uri(path)
                .header("host", HOST)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/**

* Covers accepted branches/joins and a new back edge that creates a cycle.

*/
#[test]
fn allows_diamond_and_rejects_cycle() {
    let mut graph = fixture("diamond", "  BA analysis  ");
    let normalized = validate(graph.clone()).unwrap();
    assert_eq!(normalized.name, "BA analysis");
    assert_eq!(normalized.steps[0].x, -9000.0);
    graph.steps[3].kind = "custom".into();
    graph
        .connections
        .push(serde_json::from_value(json!({"from":"join","to":"left"})).unwrap());
    assert!(validate(graph).unwrap_err().contains("cycle"));
}

/**

* Checks invalid link shapes without restricting legitimate fan-out or joins.

*/
#[test]
fn rejects_invalid_connections() {
    for invalid in [
        json!({"from":"missing","to":"left"}),
        json!({"from":"left","to":"left"}),
        json!({"from":"left","to":"start"}),
        json!({"from":"join","to":"left"}),
        json!({"from":"start","to":"left"}),
    ] {
        let mut graph = fixture("graph", "Graph");
        graph
            .connections
            .push(serde_json::from_value(invalid).unwrap());
        assert!(validate(graph).is_err());
    }
}

/**

* Retains large signed positions while rejecting nonfinite and excessive values.

*/
#[test]
fn validates_coordinates_and_identifier_boundaries() {
    for coordinate in [-MAX_COORDINATE, MAX_COORDINATE] {
        let mut graph = fixture("boundary", "Boundary");
        graph.steps[0].x = coordinate;
        assert!(validate(graph).is_ok());
    }
    for coordinate in [f64::NAN, f64::INFINITY, MAX_COORDINATE + 1.0] {
        let mut graph = fixture("bad", "Bad");
        graph.steps[0].y = coordinate;
        assert!(validate(graph).is_err());
    }
    for id in ["../outside", "", " leading", "bad/slash"] {
        assert!(validate(fixture(id, "Graph")).is_err());
    }
}

/**

* Enforces nonempty graphs, unique node identities, and the existing UTF-16 limits.

*/
#[test]
fn validates_size_and_content_limits() {
    let mut graph = fixture("empty", "Empty");
    graph.steps.clear();
    assert!(validate(graph).is_err());
    let mut graph = fixture("duplicate", "Duplicate");
    graph.steps.push(graph.steps[0].clone());
    assert!(validate(graph).is_err());
    let mut graph = fixture("too-long", &"🙂".repeat(61));
    assert!(validate(graph.clone()).is_err());
    graph.name = "Graph".into();
    graph.steps[0].instructions = "x".repeat(4001);
    assert!(validate(graph).is_err());
    let mut graph = fixture("large", "Large");
    graph.connections.clear();
    let original = graph.steps[1].clone();
    graph.steps = (0..=MAX_STEPS)
        .map(|index| {
            let mut step = original.clone();
            step.id = format!("step-{index}");
            step
        })
        .collect();
    assert!(validate(graph).is_err());
}

/**

* Proves CRUD responses, server-owned timestamps, assignment fields, and persisted reload.

*/
#[tokio::test]
async fn workflow_crud_round_trip() {
    let (app, store, directory) = application();
    let (status, created) = send(
        app.clone(),
        "POST",
        ROUTE,
        serde_json::to_value(fixture("ba", "BA work")).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_ne!(created["createdAt"], "untrusted");
    assert_eq!(created["steps"][1]["agentId"], "ba-analyst");
    assert_eq!(created["steps"][0]["x"], -9000.0);
    let mut updated = created.clone();
    updated["name"] = json!("Updated BA work");
    updated["createdAt"] = json!("forged");
    let (status, saved) = send(app.clone(), "PUT", &format!("{ROUTE}/ba"), updated).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["createdAt"], created["createdAt"]);
    assert_eq!(
        send(app.clone(), "GET", &format!("{ROUTE}/ba"), Value::Null)
            .await
            .1,
        saved
    );
    drop(app);
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    assert_eq!(reopened.list().unwrap().len(), 1);
    assert_eq!(reopened.get("ba").unwrap().name, "Updated BA work");
    reopened.delete("ba").unwrap();
    assert!(reopened.list().unwrap().is_empty());
}

/**
 * Preserves distinct legacy Unicode names, casing-only updates, and duplicate rejection.
 */
#[tokio::test]
async fn workflow_names_match_legacy_ordinal_casing() {
    for (left, right, duplicate) in [
        ("Straße", "STRASSE", false),
        ("café", "CAFÉ", true),
        ("ᾀ", "ᾈ", true),
        ("ı", "I", false),
        ("ſ", "S", false),
        ("é", "e\u{0301}", false),
        ("\u{10428}", "\u{10400}", true),
        ("\u{10d70}", "\u{10d50}", false),
    ] {
        let (app, store, directory) = application();
        let (status, first) = send(
            app.clone(),
            "POST",
            ROUTE,
            serde_json::to_value(fixture("left", left)).unwrap(),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        let (status, second) = send(
            app.clone(),
            "POST",
            ROUTE,
            serde_json::to_value(fixture("right", right)).unwrap(),
        )
        .await;
        if duplicate {
            assert_eq!(status, StatusCode::BAD_REQUEST, "{left:?} and {right:?}");
            assert!(second["message"].as_str().unwrap().contains("already exists"));
            assert_eq!(store.list().unwrap().len(), 1);
        } else {
            assert_eq!(status, StatusCode::OK, "{left:?} and {right:?}");
            assert_eq!(second["name"], right);
            drop(app);
            drop(store);
            let reopened = Store::open(directory.path()).unwrap();
            assert_eq!(reopened.get("left").unwrap().name, left);
            assert_eq!(reopened.get("right").unwrap().name, right);
        }
        assert_eq!(first["name"], left);
    }

    let (app, store, _directory) = application();
    for (id, name) in [("sharp-s", "Straße"), ("double-s", "STRASSE")] {
        assert_eq!(
            send(
                app.clone(),
                "POST",
                ROUTE,
                serde_json::to_value(fixture(id, name)).unwrap(),
            )
            .await
            .0,
            StatusCode::OK
        );
    }
    for (name, expected) in [("straßE", StatusCode::OK), ("strasse", StatusCode::BAD_REQUEST)] {
        assert_eq!(
            send(
                app.clone(),
                "PUT",
                &format!("{ROUTE}/sharp-s"),
                serde_json::to_value(fixture("sharp-s", name)).unwrap(),
            )
            .await
            .0,
            expected
        );
    }
    assert_eq!(store.get("sharp-s").unwrap().name, "straßE");
    assert_eq!(store.get("double-s").unwrap().name, "STRASSE");
}

/**

* Enforces ASCII case and whitespace uniqueness during create and update without losing data.

*/
#[tokio::test]
async fn rejects_duplicate_names_and_route_mismatches() {
    let (app, store, _directory) = application();
    let first = fixture("one", "BA Analysis");
    assert_eq!(
        send(
            app.clone(),
            "POST",
            ROUTE,
            serde_json::to_value(&first).unwrap()
        )
        .await
        .0,
        StatusCode::OK
    );
    let duplicate = fixture("two", "  ba analysis ");
    let (status, error) = send(
        app.clone(),
        "POST",
        ROUTE,
        serde_json::to_value(duplicate).unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("already exists")
    );
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(
        send(
            app.clone(),
            "PUT",
            &format!("{ROUTE}/one"),
            serde_json::to_value(&first).unwrap()
        )
        .await
        .0,
        StatusCode::OK
    );
    let second = fixture("two", "Another");
    send(
        app.clone(),
        "POST",
        ROUTE,
        serde_json::to_value(&second).unwrap(),
    )
    .await;
    assert_eq!(
        send(
            app.clone(),
            "PUT",
            &format!("{ROUTE}/two"),
            serde_json::to_value(fixture("two", "BA ANALYSIS")).unwrap()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(store.get("two").unwrap().name, "Another");
    assert_eq!(
        send(
            app,
            "PUT",
            &format!("{ROUTE}/other"),
            serde_json::to_value(second).unwrap()
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
}

/**

* Rejects missing identities and malformed payloads using actionable JSON errors.

*/
#[tokio::test]
async fn missing_and_malformed_requests_do_not_mutate_storage() {
    let (app, store, _directory) = application();
    assert_eq!(
        send(app.clone(), "GET", &format!("{ROUTE}/missing"), Value::Null)
            .await
            .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            app.clone(),
            "DELETE",
            &format!("{ROUTE}/missing"),
            Value::Null
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    let response = app
        .oneshot(
            Request::builder()
                .method("POST")
                .uri(ROUTE)
                .header("host", HOST)
                .header("content-type", "application/json")
                .body(Body::from("{broken"))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert!(store.list().unwrap().is_empty());
}

/**

* Confines both reads and writes to explicit local origins and the configured host.

*/
#[tokio::test]
async fn protects_local_http_boundary() {
    let (app, store, _directory) = application();
    for (host, origin) in [
        (HOST, "https://foreign.example"),
        ("foreign.example", "http://127.0.0.1:5174"),
        (HOST, "null"),
        (HOST, "http://127.0.0.1:6000"),
    ] {
        for method in ["GET", "POST"] {
            let response = app
                .clone()
                .oneshot(
                    Request::builder()
                        .method(method)
                        .uri(ROUTE)
                        .header("host", host)
                        .header("origin", origin)
                        .header("content-type", "application/json")
                        .body(Body::from(
                            serde_json::to_vec(&fixture("no", "No")).unwrap(),
                        ))
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(response.status(), StatusCode::FORBIDDEN);
        }
    }
    let allowed = app
        .oneshot(
            Request::builder()
                .uri(ROUTE)
                .header("host", HOST)
                .header("origin", "http://127.0.0.1:5174")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(allowed.status(), StatusCode::OK);
    assert!(store.list().unwrap().is_empty());
}

/**

* Ensures concurrent commits retain every accepted definition and survive reopening.

*/
#[test]
fn serializes_concurrent_writes_and_locks_catalog_between_processes() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    assert!(Store::open(directory.path()).is_err());
    let handles: Vec<_> = (0..8)
        .map(|index| {
            let shared = store.clone();
            std::thread::spawn(move || {
                shared
                    .save(
                        fixture(&format!("workflow-{index}"), &format!("Workflow {index}")),
                        None,
                    )
                    .unwrap()
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
    assert_eq!(store.list().unwrap().len(), 8);
    drop(store);
    assert_eq!(
        Store::open(directory.path()).unwrap().list().unwrap().len(),
        8
    );
}

/**

* Keeps unreadable data intact and refuses to report a failed write as saved.

*/
#[test]
fn fails_closed_on_corruption_and_rolls_back_failed_write() {
    let corrupt = tempfile::tempdir().unwrap();
    fs::write(corrupt.path().join("workflows.json"), "invalid-json").unwrap();
    assert!(Store::open(corrupt.path()).is_err());
    assert_eq!(
        fs::read_to_string(corrupt.path().join("workflows.json")).unwrap(),
        "invalid-json"
    );
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    fs::create_dir(directory.path().join("workflows.json")).unwrap();
    assert!(store.save(fixture("failed", "Failed"), None).is_err());
    assert!(store.list().unwrap().is_empty());
}
