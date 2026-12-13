//! Agent/reference consistency and explicitly shared repository behavior.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::{
    agents::{self, AgentConfiguration},
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    domain::Workflow,
    repositories::RepositoryRequest,
    storage::Store,
};
use serde_json::{Value, json};
use std::{
    fs,
    sync::{Arc, Barrier},
};
use tower::ServiceExt;

/**
 * Builds a valid custom role with explicit, supported execution preferences.
 */
fn agent(id: &str, name: &str) -> AgentConfiguration {
    serde_json::from_value(json!({"agent":{"id":id,"name":name,"context":"Analyze requirements","scope":"Specifications only","mustDo":"Check evidence","mustNotDo":"Commit code","allowedPaths":["src\\feature/","src/feature"]},"model":"gpt-6-luna","reasoningEffort":"high"})).unwrap()
}

/**
 * Builds a workflow whose saved assignment requires a particular catalog identity.
 */
fn workflow(id: &str) -> Workflow {
    serde_json::from_value(json!({"id":"dependent-flow","name":"Dependent workflow","steps":[{"id":"task","type":"agent","name":"Analyze","agentId":id}],"connections":[]})).unwrap()
}

/**
 * Proves built-in identities, editable instructions, supported defaults, and server protection.
 */
#[test]
fn builtin_defaults_and_combined_preferences_are_valid() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let definitions = store.agents().unwrap();
    assert_eq!(definitions.len(), 8);
    for builtin in definitions {
        assert!(builtin.agent.is_built_in);
        assert!(!builtin.agent.context.is_empty());
        assert!(agents::validate(builtin.clone(), Some(&builtin), &store.models()).is_ok());
        assert!(store.delete_agent(&builtin.agent.id).is_err());
    }
    let mut custom = agent("custom", "Custom");
    custom.agent.is_built_in = true;
    let saved = store.save_agent(custom, None).unwrap();
    assert!(!saved.agent.is_built_in);
    assert_eq!(saved.agent.allowed_paths, ["src/feature"]);
}

#[test]
fn builtin_context_upgrade_preserves_customizations_and_preferences() {
    let directory = tempfile::tempdir().unwrap();
    let mut saved = agents::builtins();
    for item in &mut saved {
        if item.agent.id == "ba-analyst" || item.agent.id == "orchestrator" {
            item.agent.context = item.agent.context.rsplit_once("\n## Cross-repository").unwrap().0.to_owned();
        }
        if item.agent.id == "orchestrator" { item.agent.context.push_str("\nUser customization"); }
        if item.agent.id == "ba-analyst" { item.model = "gpt-6-luna".into(); }
    }
    fs::write(directory.path().join("agents.json"), serde_json::to_vec(&saved).unwrap()).unwrap();
    let store = Store::open(directory.path()).unwrap();
    let loaded = store.agents().unwrap();
    let analyst = loaded.iter().find(|item| item.agent.id == "ba-analyst").unwrap();
    assert!(analyst.agent.context.contains("## Cross-repository dependencies"));
    assert_eq!(analyst.model, "gpt-6-luna");
    let orchestrator = loaded.iter().find(|item| item.agent.id == "orchestrator").unwrap();
    assert!(orchestrator.agent.context.ends_with("User customization"));
    assert!(!orchestrator.agent.context.contains("## Cross-repository planning"));
}

/**
 * Commits instructions/model/effort as one record and preserves the previous record on failure.
 */
#[test]
fn agent_atomic_round_trip_and_model_validation() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let saved = store.save_agent(agent("custom", "Custom"), None).unwrap();
    let mut invalid = saved.clone();
    invalid.agent.context = "Unsaved context".into();
    invalid.reasoning_effort = "ultra".into();
    assert!(store.save_agent(invalid, Some("custom")).is_err());
    assert_eq!(
        store
            .agents()
            .unwrap()
            .iter()
            .find(|item| item.agent.id == "custom")
            .unwrap()
            .agent
            .context,
        saved.agent.context
    );
    let mut updated = saved.clone();
    updated.agent.name = "Renamed role".into();
    updated.agent.must_do = "Produce a specification".into();
    store.save_agent(updated, Some("custom")).unwrap();
    drop(store);
    let reopened = Store::open(directory.path()).unwrap();
    let saved = reopened
        .agents()
        .unwrap()
        .into_iter()
        .find(|item| item.agent.id == "custom")
        .unwrap();
    assert_eq!(saved.agent.name, "Renamed role");
    assert_eq!(saved.agent.must_do, "Produce a specification");
    assert_eq!(saved.model, "gpt-6-luna");
    assert_eq!(saved.reasoning_effort, "high");
    assert!(
        reopened
            .save_agent(agent("other", " renamed ROLE "), None)
            .is_err()
    );
    assert!(
        reopened
            .save_agent(agent("CUSTOM", "Different"), None)
            .is_err()
    );
    assert!(
        reopened
            .save_agent(agent("different", "Different"), Some("custom"))
            .is_err()
    );
}

/**
 * Rejects unknown models, implicit-model effort overrides, and escaping file prefixes.
 */
#[test]
fn validates_agent_capabilities_and_path_boundaries() {
    let models = agents::bundled_models();
    for id in ["gpt-6.2-astra", "gpt-6.2-sol", "gpt-6-astra"] {
        let mut value = agent("custom", "Custom");
        value.model = id.into();
        value.reasoning_effort = "medium".into();
        assert!(agents::validate(value, None, &models).is_ok(), "{id}");
    }
    for prefix in [
        "../src",
        "/root",
        "C:/source",
        "src//feature",
        "src/*",
        "src/./feature",
        "src\nfile",
    ] {
        let mut value = agent("custom", "Custom");
        value.agent.allowed_paths = vec![prefix.into()];
        assert!(agents::validate(value, None, &models).is_err(), "{prefix}");
    }
    let mut value = agent("custom", "Custom");
    value.model.clear();
    assert!(agents::validate(value.clone(), None, &models).is_err());
    value.reasoning_effort.clear();
    assert!(agents::validate(value.clone(), None, &models).is_ok());
    value.model = "unknown-model".into();
    assert!(agents::validate(value.clone(), None, &models).is_err());
    assert!(agents::validate(value.clone(), Some(&value), &models).is_ok());
    value.agent.context = "x".repeat(40001);
    assert!(agents::validate(value, None, &models).is_err());
}

#[test]
fn provider_preferences_are_bounded_and_legacy_records_stay_compatible() {
    let models = agents::bundled_models();
    let legacy = agent("custom", "Custom");
    assert_eq!(legacy.provider, agents::AgentProvider::Codex);
    assert!(serde_json::to_value(&legacy).unwrap().get("provider").is_none());
    let mut alternate = legacy.clone();
    alternate.provider = agents::AgentProvider::AnthropicApi;
    alternate.model = "claude-sonnet-5-5".into();
    alternate.reasoning_effort.clear();
    let saved = agents::validate(alternate.clone(), None, &models).unwrap();
    assert_eq!(serde_json::to_value(&saved).unwrap()["provider"], "anthropic-api");
    alternate.model = "../bad".into();
    assert!(agents::validate(alternate.clone(), None, &models).is_err());
    alternate.model = "valid-model".into();
    alternate.reasoning_effort = "high".into();
    assert!(agents::validate(alternate, None, &models).is_err());
    let mut unknown = serde_json::to_value(legacy).unwrap();
    unknown["provider"] = json!("unknown-provider");
    assert!(serde_json::from_value::<AgentConfiguration>(unknown).is_err());
}

/**
 * Retains stable workflow references across rename and blocks dangling assignments.
 */
#[test]
fn agent_reference_integrity_and_delete_protection() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    let mut value = store.save_agent(agent("custom", "Custom"), None).unwrap();
    store.save(workflow("custom"), None).unwrap();
    value.agent.name = "Renamed".into();
    store.save_agent(value, Some("custom")).unwrap();
    assert_eq!(
        store.get("dependent-flow").unwrap().steps[0].agent_id,
        "custom"
    );
    assert!(store.delete_agent("custom").is_err());
    assert!(
        store
            .save(workflow("missing"), Some("dependent-flow"))
            .is_err()
    );
    store.delete("dependent-flow").unwrap();
    store.delete_agent("custom").unwrap();
    assert!(
        store
            .agents()
            .unwrap()
            .iter()
            .all(|item| item.agent.id != "custom")
    );
}

/**
 * Serializes concurrent agent deletion and workflow saves under one catalog lock.
 */
#[test]
fn concurrent_reference_creation_and_delete_cannot_both_succeed() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    store.save_agent(agent("custom", "Custom"), None).unwrap();
    let barrier = Arc::new(Barrier::new(2));
    let writer = store.clone();
    let writer_barrier = barrier.clone();
    let writing = std::thread::spawn(move || {
        writer_barrier.wait();
        writer.save(workflow("custom"), None).is_ok()
    });
    let remover = store.clone();
    let deleting = std::thread::spawn(move || {
        barrier.wait();
        remover.delete_agent("custom").is_ok()
    });
    let wrote = writing.join().unwrap();
    let deleted = deleting.join().unwrap();
    assert_ne!(wrote, deleted);
    if wrote {
        assert!(
            store
                .agents()
                .unwrap()
                .iter()
                .any(|item| item.agent.id == "custom")
        );
    }
}

/**
 * Leaves all in-memory fields unchanged when a combined configuration cannot reach disk.
 */
#[test]
fn agent_failed_commit_and_corrupt_catalog_fail_closed() {
    let directory = tempfile::tempdir().unwrap();
    let store = Store::open(directory.path()).unwrap();
    fs::create_dir(directory.path().join("agents.json")).unwrap();
    assert!(store.save_agent(agent("custom", "Custom"), None).is_err());
    assert_eq!(store.agents().unwrap().len(), 8);
    drop(store);
    assert!(Store::open(directory.path()).is_err());
    fs::remove_dir(directory.path().join("agents.json")).unwrap();
    fs::write(directory.path().join("agents.json"), "invalid").unwrap();
    assert!(Store::open(directory.path()).is_err());
    assert_eq!(
        fs::read_to_string(directory.path().join("agents.json")).unwrap(),
        "invalid"
    );
}

/**
 * Saves, selects, updates, and removes metadata without deleting source directories.
 */
#[test]
fn repository_crud_selection_and_restart_persistence() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let first = root.path().join("project-a");
    let second = root.path().join("project-b");
    fs::create_dir(&first).unwrap();
    fs::create_dir(&second).unwrap();
    fs::write(first.join("preserve.txt"), "keep source").unwrap();
    let store =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    let request = RepositoryRequest {
        id: "repo".into(),
        path: first.to_string_lossy().into_owned(),
    };
    let saved = store.save_repository(request.clone(), None).unwrap();
    assert!(
        store
            .save_repository(
                RepositoryRequest {
                    id: "duplicate".into(),
                    ..request
                },
                None
            )
            .is_err()
    );
    store.select_repository("repo").unwrap();
    assert_eq!(store.repositories().unwrap()[0]["selected"], true);
    let updated = store
        .save_repository(
            RepositoryRequest {
                id: String::new(),
                path: second.to_string_lossy().into_owned(),
            },
            Some("repo"),
        )
        .unwrap();
    assert_eq!(updated.created_at, saved.created_at);
    assert_eq!(updated.id, saved.id);
    drop(store);
    let reopened =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    assert_eq!(reopened.repositories().unwrap()[0]["selected"], true);
    reopened.delete_repository("repo").unwrap();
    assert_eq!(reopened.repositories().unwrap(), json!([]));
    assert!(first.join("preserve.txt").exists());
    assert!(second.exists());
}

/**
 * Rejects missing shares, traversal, hidden credential folders, and invalid selections.
 */
#[test]
fn repository_share_boundary_and_unavailable_state() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    fs::create_dir(root.path().join(".git")).unwrap();
    let store =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    let browse = store.browse_repositories("").unwrap();
    assert!(browse.available);
    assert!(browse.parent_path.is_none());
    assert_eq!(browse.directories.len(), 1);
    assert!(
        store
            .browse_repositories(&outside.path().to_string_lossy())
            .is_err()
    );
    assert!(
        store
            .browse_repositories(&root.path().join(".git").to_string_lossy())
            .is_err()
    );
    store
        .save_repository(
            RepositoryRequest {
                id: "repo".into(),
                path: project.to_string_lossy().into_owned(),
            },
            None,
        )
        .unwrap();
    fs::remove_dir(&project).unwrap();
    assert_eq!(store.repositories().unwrap()[0]["available"], false);
    assert!(store.select_repository("repo").is_err());
    drop(store);
    let no_share = Store::open(data.path()).unwrap();
    assert!(!no_share.browse_repositories("").unwrap().configured);
    assert!(
        no_share
            .browse_repositories(&root.path().to_string_lossy())
            .unwrap()
            .directories
            .is_empty()
    );
    assert!(
        no_share
            .save_repository(
                RepositoryRequest {
                    id: "other".into(),
                    path: root.path().to_string_lossy().into_owned()
                },
                None
            )
            .is_err()
    );
}

/**
 * Resolves symlinks before deciding whether a folder is inside the configured share.
 */
#[cfg(unix)]
#[test]
fn repository_symlink_cannot_escape_shared_root() {
    let root = tempfile::tempdir().unwrap();
    let outside = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(outside.path(), root.path().join("escape")).unwrap();
    assert!(
        d9_flow_server::repositories::resolve(
            Some(root.path()),
            &root.path().join("escape").to_string_lossy()
        )
        .is_err()
    );
    assert!(
        d9_flow_server::repositories::browse(Some(root.path()), "")
            .unwrap()
            .directories
            .is_empty()
    );
}

/**
 * Sends requests through the same origin guard and JSON adapters as the browser.
 */
async fn send(
    app: Router,
    method: &str,
    path: &str,
    payload: Value,
    origin: Option<&str>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:5090")
        .header("content-type", "application/json");
    if let Some(origin) = origin {
        request = request.header("origin", origin);
    }
    let response = app
        .oneshot(request.body(Body::from(payload.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/**
 * Validates directed links on a legacy catalog with no mounted repositories.
 */
#[tokio::test]
async fn repository_dependencies_persist_and_remove_without_dangling_links() {
    let directory = tempfile::tempdir().unwrap();
    let catalog_path = directory.path().join("repositories.json");
    fs::write(&catalog_path, json!({
        "items": [
            {"id": "web", "name": "Web", "path": r"C:\Generated\Web", "windows": {"gitRoot": null, "gitOrigin": null}},
            {"id": "api", "name": "Shared API", "path": r"C:\Generated\Shared API", "windows": {"gitRoot": null, "gitOrigin": null}}
        ]
    }).to_string()).unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let app = router(AppState::new(
        Config {
            api_port: DEFAULT_API_PORT,
            frontend_port: DEFAULT_FRONTEND_PORT,
            data_dir: directory.path().to_owned(),
            repository_root: None,
        },
        store.clone(),
    ));
    let route = "/api/repositories/web/dependencies/api";
    let (_, initial) = send(app.clone(), "GET", "/api/repositories", Value::Null, None).await;
    assert!(initial.as_array().unwrap().iter().all(|item| item["dependsOn"] == json!([])));

    for (path, payload, expected) in [
        ("/api/repositories/web/dependencies/web", json!({}), StatusCode::BAD_REQUEST),
        ("/api/repositories/web/dependencies/missing", json!({}), StatusCode::NOT_FOUND),
        ("/api/repositories/missing/dependencies/api", json!({}), StatusCode::NOT_FOUND),
        (route, json!({"description": "a".repeat(241)}), StatusCode::BAD_REQUEST),
    ] {
        let (status, _) = send(app.clone(), "PUT", path, payload, None).await;
        assert_eq!(status, expected, "{path}");
    }
    let (status, _) = send(app.clone(), "PUT", route, json!({}), Some("https://example.invalid")).await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    for description in ["Client contract", "Updated client contract"] {
        let (status, link) = send(app.clone(), "PUT", route, json!({"description": description}), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(link, json!({"repositoryId": "api", "description": description}));
    }
    let (_, web) = send(app.clone(), "PUT", "/api/repositories/windows/web", json!({
        "id": "web", "path": r"C:\Generated\Renamed Web", "windows": {"gitRoot": null, "gitOrigin": null}
    }), None).await;
    assert_eq!(web["name"], "Renamed Web");
    drop(app);
    drop(store);

    let reopened = Store::open(directory.path()).unwrap();
    let items = reopened.repositories().unwrap();
    let rows = items.as_array().unwrap();
    let web = rows.iter().find(|item| item["id"] == "web").unwrap();
    assert_eq!(web["dependsOn"], json!([{"repositoryId": "api", "description": "Updated client contract"}]));
    let api = rows.iter().find(|item| item["id"] == "api").unwrap();
    assert_eq!(api["dependsOn"], json!([]));

    reopened.delete_repository_dependency("web", "api").unwrap();
    assert_eq!(reopened.repositories().unwrap().as_array().unwrap().len(), 2);
    reopened.save_repository_dependency("web", "api", Default::default()).unwrap();
    reopened.save_repository_dependency("api", "web", Default::default()).unwrap();
    reopened.delete_repository("api").unwrap();
    drop(reopened);
    let reopened = Store::open(directory.path()).unwrap();
    let remaining = reopened.repositories().unwrap();
    assert_eq!(remaining.as_array().unwrap().len(), 1);
    assert_eq!(remaining[0]["id"], "web");
    assert_eq!(remaining[0]["dependsOn"], json!([]));
}

/**
 * Covers combined configuration HTTP payloads, settings metadata, and shared origin checks.
 */
#[tokio::test]
async fn catalog_http_contract_and_boundary() {
    let directory = tempfile::tempdir().unwrap();
    let store = Arc::new(Store::open(directory.path()).unwrap());
    let app = router(AppState::new(
        Config {
            api_port: DEFAULT_API_PORT,
            frontend_port: DEFAULT_FRONTEND_PORT,
            data_dir: directory.path().to_owned(),
            repository_root: None,
        },
        store,
    ));
    let (status, list) = send(
        app.clone(),
        "GET",
        "/api/agents/configurations",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(list.as_array().unwrap().len(), 8);
    let (_, settings) = send(
        app.clone(),
        "GET",
        "/api/agents/settings",
        Value::Null,
        None,
    )
    .await;
    let models = settings["models"].as_array().unwrap();
    assert_eq!(models.len(), agents::bundled_models().len());
    assert!(models.iter().any(|model| model["id"] == "gpt-6.2-sol"));
    let value = serde_json::to_value(agent("custom", "Custom")).unwrap();
    assert_eq!(
        send(
            app.clone(),
            "POST",
            "/api/agents/configurations",
            value.clone(),
            Some("https://foreign.example")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(
            app.clone(),
            "POST",
            "/api/agents/configurations",
            value,
            None
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            app.clone(),
            "DELETE",
            "/api/agents/catalog/ba-analyst",
            Value::Null,
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (_, browse) = send(
        app.clone(),
        "POST",
        "/api/repositories/browse",
        json!({}),
        None,
    )
    .await;
    assert_eq!(browse["configured"], false);
    assert_eq!(
        send(app, "POST", "/api/repositories", json!({"path":"/"}), None)
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
}
