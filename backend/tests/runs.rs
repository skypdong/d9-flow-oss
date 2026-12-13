//! Intake compatibility, captured definitions, persistence, and run-file boundaries.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::{
    agents::AgentConfiguration,
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    domain::Workflow,
    repositories::RepositoryRequest,
    runs::{RunInput, RunPatch},
    storage::Store,
};
use serde_json::{Value, json};
use std::{
    fs,
    sync::{Arc, Barrier},
};
use tower::ServiceExt;

/**
 * Builds the original manual intake fields against one generated shared folder.
 */
fn intake(root: &std::path::Path, ticket: &str) -> RunInput {
    serde_json::from_value(json!({"source":"Manual","ticket":ticket,"projectRoot":root.to_string_lossy(),
        "ticketText":"Acceptance criteria from the user","customPrompt":"Preserve source files","mode":"FullFlow"})).unwrap()
}

/**
 * Deserializes the same optional update payload accepted by existing callers.
 */
fn patch(value: Value) -> RunPatch {
    serde_json::from_value(value).unwrap()
}

/**
 * Creates an isolated run store without accessing a real repository.
 */
fn environment() -> (tempfile::TempDir, tempfile::TempDir, Store) {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    let store =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    (data, root, store)
}

#[test]
fn fix_round_preference_is_bounded_and_legacy_intakes_remain_unchanged() {
    let (data, root, store) = environment();
    let legacy = store.create_run(intake(root.path(), "LEGACY-BUDGET")).unwrap();
    let key = legacy["ticketKey"].as_str().unwrap();
    assert!(legacy.get("maxFixRounds").is_none());
    let unchanged = store.update_run(key, patch(json!({ "customPrompt": "Preserve source files" }))).unwrap();
    assert_eq!(unchanged["updatedAt"], legacy["updatedAt"]);
    for invalid in [0, 1, 6] {
        assert!(store.update_run(key, patch(json!({ "maxFixRounds": invalid }))).is_err());
        assert!(store.run(key).unwrap().get("maxFixRounds").is_none());
    }
    let updated = store.update_run(key, patch(json!({ "maxFixRounds": 5 }))).unwrap();
    assert_eq!(updated["maxFixRounds"], 5);
    let key = key.to_owned();
    drop(store);
    let reopened = Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    assert_eq!(reopened.run(&key).unwrap()["maxFixRounds"], 5);
    let changed = reopened.update_run(&key, patch(json!({ "maxFixRounds": 2 }))).unwrap();
    assert_eq!(changed["maxFixRounds"], 2);
}

/**
 * Asserts atomic CRUD, stable identities, omitted defaults, stale editor protection, and restart retention.
 */
#[test]
fn run_crud_patch_defaults_and_restart() {
    let (data, root, store) = environment();
    let saved = store.create_run(intake(root.path(), "TASK.1")).unwrap();
    let key = saved["ticketKey"].as_str().unwrap();
    assert!(key.starts_with("run-"));
    assert_eq!(saved["maxConcurrentWorkers"], 1);
    assert_eq!(saved["status"], "not-started");
    assert_eq!(saved["phase"], "intake");
    assert_eq!(saved["isActive"], false);
    assert_eq!(saved["executionAvailable"], false);
    assert_eq!(saved["stopBeforeCode"], true);
    assert_eq!(saved["agentSnapshot"].as_array().unwrap().len(), 8);
    assert!(store.create_run(intake(root.path(), "task.1")).is_err());
    let updated = store.update_run(key, patch(json!({"customPrompt":"Updated context","maxConcurrentWorkers":2,"expectedUpdatedAt":saved["updatedAt"]}))).unwrap();
    assert_eq!(updated["ticketKey"], saved["ticketKey"]);
    assert_eq!(updated["createdAt"], saved["createdAt"]);
    assert_eq!(updated["ticketText"], saved["ticketText"]);
    assert_eq!(updated["customPrompt"], "Updated context");
    assert!(
        store
            .update_run(
                key,
                patch(
                    json!({"customPrompt":"Stale overwrite","expectedUpdatedAt":saved["updatedAt"]})
                )
            )
            .is_err()
    );
    assert_eq!(store.run(key).unwrap()["customPrompt"], "Updated context");
    let key = key.to_owned();
    drop(store);
    let reopened =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    assert_eq!(reopened.run(&key).unwrap()["maxConcurrentWorkers"], 2);
    let output = data.path().join("runs").join(&key).join("analysis");
    fs::create_dir_all(&output).unwrap();
    fs::write(output.join("preserve.md"), "keep output").unwrap();
    reopened.delete_run(&key).unwrap();
    assert_eq!(reopened.runs().unwrap(), json!([]));
    assert!(output.join("preserve.md").exists());
    assert!(reopened.run_file(&key, "analysis/preserve.md").is_err());
}

/**
 * Retains graph and model instructions after source catalogs change or their definitions are removed.
 */
#[test]
fn custom_flow_snapshots_survive_catalog_changes_and_removal() {
    let (_data, root, store) = environment();
    let agent: AgentConfiguration = serde_json::from_value(json!({"agent":{"id":"custom-role","name":"Custom role","context":"Original instructions"},"model":"gpt-6-luna","reasoningEffort":"high"})).unwrap();
    store.save_agent(agent.clone(), None).unwrap();
    let flow: Workflow = serde_json::from_value(json!({"id":"custom-flow","name":"Original flow","steps":[{"id":"task","type":"agent","name":"Analyze","agentId":"custom-role"}],"connections":[]})).unwrap();
    store.save(flow.clone(), None).unwrap();
    let mut input = intake(root.path(), "SNAP-1");
    input.workflow_id = flow.id.clone();
    input.mode = "ReviewOnly".into();
    input.stop_before_code = false;
    let saved = store.create_run(input.clone()).unwrap();
    let key = saved["ticketKey"].as_str().unwrap();
    assert_eq!(saved["mode"], "AnalyzeOnly");
    assert_eq!(saved["standardMode"], "ReviewOnly");
    assert_eq!(saved["stopBeforeCode"], true);
    let mut changed = agent;
    changed.agent.context = "Changed instructions".into();
    changed.model = "gpt-6.1-sol".into();
    store.save_agent(changed, Some("custom-role")).unwrap();
    let mut changed_flow = flow;
    changed_flow.name = "Renamed flow".into();
    store.save(changed_flow, Some("custom-flow")).unwrap();
    let updated = store
        .update_run(key, patch(json!({"customPrompt":"New user note"})))
        .unwrap();
    assert_eq!(updated["workflowName"], "Original flow");
    assert_eq!(updated["workflowSnapshot"], saved["workflowSnapshot"]);
    assert_eq!(updated["agentSnapshot"], saved["agentSnapshot"]);
    store.delete("custom-flow").unwrap();
    store.delete_agent("custom-role").unwrap();
    let retained = store
        .update_run(
            key,
            patch(json!({"ticketText":"Clarified acceptance criteria"})),
        )
        .unwrap();
    assert_eq!(retained["agentSnapshot"], saved["agentSnapshot"]);
    input.ticket = "SNAP-2".into();
    assert!(store.create_run(input).is_err());
    let changed_source = store
        .update_run(key, patch(json!({"source":"Jira","ticket":"APP-7"})))
        .unwrap();
    assert_eq!(
        changed_source["workflowSnapshot"],
        saved["workflowSnapshot"]
    );
    assert_eq!(changed_source["agentSnapshot"], saved["agentSnapshot"]);
    let cleared = store
        .update_run(key, patch(json!({"workflowId":""})))
        .unwrap();
    assert_eq!(cleared["mode"], "ReviewOnly");
    assert_eq!(cleared["workflowId"], "");
}

#[test]
fn provider_preference_is_frozen_in_the_run_snapshot() {
    let (_data, root, store) = environment();
    let agent: AgentConfiguration = serde_json::from_value(json!({"agent":{"id":"provider-role","name":"Provider role"},"provider":"anthropic-api","model":"claude-sonnet-5-5"})).unwrap();
    store.save_agent(agent.clone(), None).unwrap();
    let flow: Workflow = serde_json::from_value(json!({"id":"provider-flow","name":"Provider flow","steps":[{"id":"task","type":"agent","name":"Analyze","agentId":"provider-role"}],"connections":[]})).unwrap();
    store.save(flow, None).unwrap();
    let mut input = intake(root.path(), "PROVIDER-SNAPSHOT");
    input.workflow_id = "provider-flow".into();
    input.mode = "ReviewOnly".into();
    input.stop_before_code = false;
    let saved = store.create_run(input).unwrap();
    let captured = saved["agentSnapshot"].as_array().unwrap().iter().find(|item| item["agent"]["id"] == "provider-role").unwrap();
    assert_eq!(captured["provider"], "anthropic-api");
    let mut changed = agent;
    changed.provider = d9_flow_server::agents::AgentProvider::Codex;
    changed.model = "gpt-6-luna".into();
    store.save_agent(changed, Some("provider-role")).unwrap();
    let retained = store.run(saved["ticketKey"].as_str().unwrap()).unwrap();
    let captured = retained["agentSnapshot"].as_array().unwrap().iter().find(|item| item["agent"]["id"] == "provider-role").unwrap();
    assert_eq!(captured["provider"], "anthropic-api");
}

/**
 * Rejects stale phase-one graph assignments before capturing an executable definition.
 */
#[test]
fn unavailable_workflow_agent_cannot_enter_a_run_snapshot() {
    let data = tempfile::tempdir().unwrap();
    let root = tempfile::tempdir().unwrap();
    fs::write(data.path().join("workflows.json"), json!([{"id":"old-flow","name":"Old flow","steps":[{"id":"step","type":"agent","name":"Old assignment","agentId":"missing-role"}],"connections":[]}]).to_string()).unwrap();
    let store =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    let mut input = intake(root.path(), "OLD-1");
    input.workflow_id = "old-flow".into();
    assert!(store.create_run(input).is_err());
    assert_eq!(store.runs().unwrap(), json!([]));
}

/**
 * Applies the selected repository before fallback paths and confines folders to the explicit share.
 */
#[test]
fn repository_precedence_and_share_boundary_are_enforced() {
    let (_data, root, store) = environment();
    let outside = tempfile::tempdir().unwrap();
    let project = root.path().join("project");
    fs::create_dir(&project).unwrap();
    store
        .save_repository(
            RepositoryRequest {
                id: "project".into(),
                path: project.to_string_lossy().into_owned(),
            },
            None,
        )
        .unwrap();
    let mut input = intake(outside.path(), "REPO-1");
    input.repository_id = "project".into();
    let saved = store.create_run(input).unwrap();
    assert_eq!(
        std::path::Path::new(saved["projectRoot"].as_str().unwrap()),
        fs::canonicalize(project).unwrap()
    );
    assert!(store.create_run(intake(outside.path(), "REPO-2")).is_err());
    let mut input = intake(root.path(), "REPO-3");
    input.repository_id = "missing".into();
    assert!(store.create_run(input).is_err());
    store.delete_repository("project").unwrap();
    assert!(
        store
            .update_run(
                saved["ticketKey"].as_str().unwrap(),
                patch(json!({"customPrompt":"Keep a missing repository"}))
            )
            .is_err()
    );
}

/**
 * Rejects unsupported intake values and preserves the empty catalog after failed requests.
 */
#[test]
fn invalid_modes_workers_and_manual_context_are_rejected() {
    let (_data, root, store) = environment();
    for workers in [0, 4, -1] {
        let mut input = intake(root.path(), "INVALID-1");
        input.max_concurrent_workers = workers;
        assert!(store.create_run(input).is_err());
    }
    let mut input = intake(root.path(), "INVALID-1");
    input.mode = "UnknownFlow".into();
    assert!(store.create_run(input).is_err());
    let mut input = intake(root.path(), "../escape");
    input.source = "Other".into();
    assert!(store.create_run(input).is_err());
    let mut input = intake(root.path(), "INVALID-1");
    input.ticket_text.clear();
    input.custom_prompt.clear();
    assert!(store.create_run(input).is_err());
    let mut input = intake(root.path(), "INVALID-1");
    input.custom_prompt = "x".repeat(40001);
    assert!(store.create_run(input).is_err());
    assert_eq!(store.runs().unwrap(), json!([]));
}

/**
 * Permits browser-only standalone intake without a share but validates its scope and application URL.
 */
#[test]
fn standalone_browser_intake_has_no_repository_or_ticket_requirement() {
    let data = tempfile::tempdir().unwrap();
    let store = Store::open(data.path()).unwrap();
    let mut input: RunInput = serde_json::from_value(json!({"mode":"VerifyOnly","checkOptions":{"qaKind":"Browser","appUrl":"http://localhost:3000/#/page","environment":"Local test","scenarios":"Open settings - saved preference is visible"}})).unwrap();
    let saved = store.create_run(input.clone()).unwrap();
    assert_eq!(saved["source"], "Manual");
    assert_eq!(saved["autoTicket"], true);
    assert_eq!(saved["projectRoot"], "");
    assert_eq!(saved["mode"], "VerifyOnly");
    assert_eq!(saved["agentSnapshot"].as_array().unwrap().len(), 1);
    let key = saved["ticketKey"].as_str().unwrap();
    let updated = store
        .update_run(key, patch(json!({"customPrompt":"An optional test note"})))
        .unwrap();
    assert_eq!(updated["sourceTicketId"], saved["sourceTicketId"]);
    input.check_options.app_url = "https://EXAMPLE_USER@example.invalid/".into();
    assert!(store.create_run(input.clone()).is_err());
    input.check_options.app_url = "http://localhost:3000".into();
    input.check_options.scenarios = "Scenario\n".repeat(21);
    assert!(store.create_run(input.clone()).is_err());
    input.check_options.scenarios = "Open settings - saved value is visible".into();
    input.check_options.qa_kind = "Both".into();
    assert!(store.create_run(input).is_err());
}

/**
 * Validates local comparison and pull-request context rather than silently dropping invalid scope.
 */
#[test]
fn standalone_code_review_validates_comparison_context() {
    let (_data, root, store) = environment();
    let mut input = intake(root.path(), "REVIEW-1");
    input.mode = "ReviewOnly".into();
    input.check_options.change_source = "Branch".into();
    input.check_options.base_ref = "--all".into();
    assert!(store.create_run(input.clone()).is_err());
    input.check_options.base_ref = "main".into();
    let saved = store.create_run(input.clone()).unwrap();
    assert_eq!(saved["checkOptions"]["baseRef"], "main");
    input.ticket = "REVIEW-2".into();
    input.check_options.change_source = "PullRequest".into();
    input.check_options.pull_request_url = "https://example.invalid/team/repo/pull/1".into();
    assert!(store.create_run(input.clone()).is_err());
    input.check_options.pull_request_url = "https://github.com/team/repo/pull/42".into();
    assert!(store.create_run(input).is_ok());
}

/**
 * Keeps issue/site identity distinct and accepts the existing ticketId request alias.
 */
#[test]
fn jira_links_aliases_and_duplicate_site_identity() {
    let (_data, root, store) = environment();
    let mut input = intake(
        root.path(),
        "https://one.example.invalid/browse/app-10?view=detail#section",
    );
    input.source = "Jira".into();
    let first = store.create_run(input.clone()).unwrap();
    assert_eq!(first["sourceTicketId"], "APP-10");
    assert_eq!(
        first["ticketUrl"],
        "https://one.example.invalid/browse/APP-10"
    );
    input.ticket = "https://one.example.invalid/board?selectedIssue=APP-10".into();
    assert!(store.create_run(input.clone()).is_err());
    input.ticket = "https://two.example.invalid/browse/APP-10".into();
    assert!(store.create_run(input.clone()).is_ok());
    input.ticket.clear();
    input.ticket_id = "APP-11".into();
    let alias = store.create_run(input).unwrap();
    assert_eq!(alias["sourceTicketId"], "APP-11");
    let updated = store
        .update_run(
            alias["ticketKey"].as_str().unwrap(),
            patch(json!({"ticket":"","ticketId":"APP-12"})),
        )
        .unwrap();
    assert_eq!(updated["sourceTicketId"], "APP-12");
}

/**
 * Commits duplicate checks and intake publication together under concurrent requests.
 */
#[test]
fn concurrent_duplicate_create_has_exactly_one_winner() {
    let (_data, root, store) = environment();
    let store = Arc::new(store);
    let barrier = Arc::new(Barrier::new(2));
    let threads: Vec<_> = (0..2)
        .map(|_| {
            let store = store.clone();
            let barrier = barrier.clone();
            let input = intake(root.path(), "RACE-1");
            std::thread::spawn(move || {
                barrier.wait();
                store.create_run(input).is_ok()
            })
        })
        .collect();
    assert_eq!(
        threads
            .into_iter()
            .map(|thread| thread.join().unwrap())
            .filter(|saved| *saved)
            .count(),
        1
    );
    assert_eq!(store.runs().unwrap().as_array().unwrap().len(), 1);
}

/**
 * Fails closed on corrupt disk state and never publishes an intake whose atomic commit fails.
 */
#[test]
fn failed_run_commit_rolls_back_and_corruption_is_not_overwritten() {
    let (data, root, store) = environment();
    fs::create_dir(data.path().join("runs.json")).unwrap();
    assert!(store.create_run(intake(root.path(), "IO-1")).is_err());
    assert_eq!(store.runs().unwrap(), json!([]));
    drop(store);
    assert!(Store::open(data.path()).is_err());
    fs::remove_dir(data.path().join("runs.json")).unwrap();
    fs::write(data.path().join("runs.json"), "invalid catalog").unwrap();
    assert!(Store::open(data.path()).is_err());
    assert_eq!(
        fs::read_to_string(data.path().join("runs.json")).unwrap(),
        "invalid catalog"
    );
}

/**
 * Restricts previews to safe relative paths, keeps binary files unread, and bounds text length.
 */
#[test]
fn artifacts_logs_boundaries_and_literal_preview() {
    let (data, root, store) = environment();
    let saved = store.create_run(intake(root.path(), "FILES-1")).unwrap();
    let key = saved["ticketKey"].as_str().unwrap();
    let output = data.path().join("runs").join(key).join("analysis");
    fs::create_dir_all(&output).unwrap();
    fs::write(
        output.join("report.html"),
        "<script>window.previewExecuted = true</script>",
    )
    .unwrap();
    fs::write(output.join(".env"), "EXAMPLE_ONLY").unwrap();
    fs::write(output.join("secret.key"), "EXAMPLE_ONLY").unwrap();
    for name in [
        "my-private-key.json",
        "store.jks",
        "store.keystore",
        "id_rsa.backup",
    ] {
        fs::write(output.join(name), "EXAMPLE_ONLY").unwrap();
    }
    fs::create_dir(output.join(".git")).unwrap();
    fs::write(output.join(".git").join("config"), "EXAMPLE_ONLY").unwrap();
    fs::write(output.join("evidence.bin"), [0, 1, 2]).unwrap();
    fs::write(output.join("large.log"), "x".repeat(1024 * 1024 + 100)).unwrap();
    for path in [
        "../runs.json",
        "/etc/passwd",
        "analysis/../report.html",
        "analysis/.env",
        "analysis/secret.key",
        "analysis/my-private-key.json",
        "analysis/store.jks",
        "analysis/store.keystore",
        "analysis/id_rsa.backup",
        "analysis/.git./config",
        "analysis/report.html.",
        "analysis/CON",
        "analysis/report.html:stream",
        "analysis\\..\\runs.json",
    ] {
        assert!(store.run_file(key, path).is_err(), "{path}");
    }
    let html = store.run_file(key, "analysis/report.html").unwrap();
    assert_eq!(
        html.content,
        "<script>window.previewExecuted = true</script>"
    );
    let binary = store.run_file(key, "analysis/evidence.bin").unwrap();
    assert!(!binary.readable);
    assert!(binary.content.is_empty());
    let large = store.run_file(key, "analysis/large.log").unwrap();
    assert!(large.truncated);
    assert_eq!(large.content.len(), 1024 * 1024);
    let activity = store.run_file(key, "logs/dashboard.log").unwrap();
    assert!(activity.content.contains("No worker was started."));
    let listed = store.run(key).unwrap();
    assert!(
        listed["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| !file["relativePath"].as_str().unwrap().contains(".env"))
    );
    for number in 0..510 {
        fs::write(
            output.join(format!("output-{number}.md")),
            "bounded listing",
        )
        .unwrap();
    }
    assert!(
        store.run(key).unwrap()["artifacts"]
            .as_array()
            .unwrap()
            .len()
            <= 500
    );
}

/**
 * Rejects linked output files, linked directories, and an escaped run root on Linux.
 */
#[cfg(unix)]
#[test]
fn artifact_symlinks_never_escape_the_run_boundary() {
    let (data, root, store) = environment();
    let outside = tempfile::tempdir().unwrap();
    fs::write(outside.path().join("outside.md"), "not a run output").unwrap();
    let saved = store.create_run(intake(root.path(), "LINK-1")).unwrap();
    let key = saved["ticketKey"].as_str().unwrap();
    let output = data.path().join("runs").join(key).join("analysis");
    fs::create_dir_all(&output).unwrap();
    std::os::unix::fs::symlink(outside.path(), output.join("linked")).unwrap();
    std::os::unix::fs::symlink(outside.path().join("outside.md"), output.join("linked.md"))
        .unwrap();
    assert!(store.run_file(key, "analysis/linked/outside.md").is_err());
    assert!(store.run_file(key, "analysis/linked.md").is_err());
    assert!(
        store.run(key).unwrap()["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| !file["relativePath"].as_str().unwrap().contains("linked"))
    );
}

/**
 * Dispatches JSON requests through the real router and existing Host/Origin middleware.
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
    let body = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&body).unwrap())
}

/**
 * Saves repository targets without a share and preserves them across catalog edits and restart.
 */
#[tokio::test]
async fn multi_repository_plan_persists_without_reserving_execution() {
    let data = tempfile::tempdir().unwrap();
    let app = router(AppState::new(
        Config {
            api_port: DEFAULT_API_PORT,
            frontend_port: DEFAULT_FRONTEND_PORT,
            data_dir: data.path().to_owned(),
            repository_root: None,
        },
        Arc::new(Store::open(data.path()).unwrap()),
    ));
    let catalog = "/api/repositories";
    for (id, folder) in [("web", r"C:\Generated\Web"), ("api", r"C:\Generated\Shared API")] {
        let (status, _) = send(app.clone(), "POST", &format!("{catalog}/windows"), json!({
            "id": id, "path": folder, "windows": {"gitRoot": null, "gitOrigin": null}
        }), None).await;
        assert_eq!(status, StatusCode::OK);
    }
    assert_eq!(send(app.clone(), "PUT", &format!("{catalog}/web/dependencies/api"), json!({"description":"package.json: @example/api"}), None).await.0, StatusCode::OK);
    let mut payload = json!({
        "source":"Manual","ticket":"MULTI-REPO","mode":"FullFlow","ticketText":"Generated plan",
        "repositoryTargets":[
            {"repositoryId":"web","branch":" feature/web ","startingRevision":"main"},
            {"repositoryId":"api","branch":"feature/api","startingRevision":"v1.2.0"}
        ]
    });
    let runs = "/api/agents/runs";
    for (field, value) in [
        ("repositoryId", json!("missing")),
        ("repositoryId", json!("api")),
        ("branch", json!("")),
        ("startingRevision", json!("--option")),
    ] {
        let mut invalid = payload.clone();
        invalid["repositoryTargets"][0][field] = value;
        assert_eq!(send(app.clone(), "POST", runs, invalid, None).await.0, StatusCode::BAD_REQUEST);
    }
    payload["projectRoot"] = json!("/generated/wrong");
    assert_eq!(send(app.clone(), "POST", runs, payload.clone(), None).await.0, StatusCode::BAD_REQUEST);
    payload.as_object_mut().unwrap().remove("projectRoot");

    let (status, created) = send(app.clone(), "POST", runs, payload, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(created["repositoryId"], "");
    assert_eq!(created["projectRoot"], "");
    assert_eq!(created["capabilities"]["canSimulate"], false);
    assert_eq!(created["capabilities"]["canAnalyze"], false);
    assert_eq!(created["execution"], Value::Null);
    let targets = json!([
        {"repositoryId":"web","repositoryName":"Web","branch":"feature/web","startingRevision":"main", "dependsOn":[{"repositoryId":"api","description":"package.json: @example/api"}]},
        {"repositoryId":"api","repositoryName":"Shared API","branch":"feature/api","startingRevision":"v1.2.0"}
    ]);
    assert_eq!(created["repositoryTargets"], targets);
    let key = created["ticketKey"].as_str().unwrap();
    let route = format!("{runs}/{key}");
    assert_eq!(send(app.clone(), "PUT", &format!("{catalog}/web/dependencies/api"), json!({"description":"Updated reviewed evidence"}), None).await.0, StatusCode::OK);
    let (_, unchanged) = send(app.clone(), "PUT", &route, json!({"customPrompt":"Keep the original snapshot"}), None).await;
    assert_eq!(unchanged["repositoryTargets"], targets);
    let (status, refreshed) = send(app.clone(), "PUT", &route, json!({"refreshRepositoryRelationships":true}), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(refreshed["repositoryTargets"][0]["dependsOn"][0]["description"], "Updated reviewed evidence");
    assert_ne!(refreshed["updatedAt"], unchanged["updatedAt"]);
    let refreshed_targets = refreshed["repositoryTargets"].clone();
    let (status, _) = send(app.clone(), "POST", &format!("{route}/start"), json!({
        "action":"analyze","dryRun":true,"confirmCodeChanges":false,
        "expectedUpdatedAt":refreshed["updatedAt"],"requestId":"multi-repo-start"
    }), None).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(send(app.clone(), "DELETE", &format!("{catalog}/api"), Value::Null, None).await.0, StatusCode::OK);
    let (status, patched) = send(app.clone(), "PUT", &route, json!({"customPrompt":"Updated planning note"}), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(patched["repositoryTargets"], refreshed_targets);
    assert_eq!(send(app.clone(), "PUT", &route, json!({"refreshRepositoryRelationships":true}), None).await.0, StatusCode::BAD_REQUEST);
    drop(app);
    let reopened = Store::open(data.path()).unwrap();
    assert_eq!(reopened.run(key).unwrap()["repositoryTargets"], refreshed_targets);
    let record = reopened.run_record(key).unwrap();
    assert!(record.executions.is_empty());
    assert_eq!(d9_flow_server::run_files::options(&record)["repositoryTargets"], refreshed_targets);
}

/**
 * Validates both cross-repository handoffs against a captured workflow and selected targets.
 */
#[tokio::test]
async fn repository_handoffs_save_with_the_captured_workflow() {
    let data = tempfile::tempdir().unwrap();
    let open_app = || {
        use d9_flow_server::runner::{RunnerSettings, RunnerSupervisor};
        let store = Arc::new(Store::open(data.path()).unwrap());
        let runner = RunnerSupervisor::new(store.clone(), RunnerSettings {
            workflow_simulation_enabled: true, ..RunnerSettings::default()
        });
        router(AppState::new(Config {
            api_port: DEFAULT_API_PORT, frontend_port: DEFAULT_FRONTEND_PORT,
            data_dir: data.path().to_owned(), repository_root: None,
        }, store).with_runner(runner))
    };
    let app = open_app();
    for (id, folder) in [("api", r"C:\Generated\Shared API"), ("web", r"C:\Generated\Web"), ("sdk", r"C:\Generated\SDK")] {
        let (status, _) = send(app.clone(), "POST", "/api/repositories/windows", json!({
            "id": id, "path": folder, "windows": {"gitRoot": null, "gitOrigin": null}
        }), None).await;
        assert_eq!(status, StatusCode::OK);
    }
    let workflow = json!({
        "id":"release","name":"Generated repository release",
        "steps":[
            {"id":"build","type":"custom","name":"Build API","agentId":"fe"},
            {"id":"web","type":"custom","name":"Update Web","agentId":"fe"},
            {"id":"sdk","type":"custom","name":"Update SDK","agentId":"fe"},
            {"id":"finish","type":"end","name":"Finish"}
        ],
        "connections":[{"from":"build","to":"web"},{"from":"build","to":"sdk"},
            {"from":"web","to":"finish"},{"from":"sdk","to":"finish"}]
    });
    assert_eq!(send(app.clone(), "POST", "/api/agents/workflows", workflow, None).await.0, StatusCode::OK);
    let plan = json!({
        "assignments":[
            {"stepId":"build","repositoryId":"api"},{"stepId":"web","repositoryId":"web"},{"stepId":"sdk","repositoryId":"sdk"}
        ],
        "handoffs":[
            {"from":"build","to":"web","condition":"after-verification"},
            {"from":"build","to":"sdk","condition":"after-deployment","environment":"QA"}
        ]
    });
    let mut input = json!({
        "source":"Manual","ticket":"HANDOFF-1","ticketText":"Generated change","workflowId":"release",
        "repositoryTargets":[
            {"repositoryId":"api","branch":"feature/api","startingRevision":"main"},
            {"repositoryId":"web","branch":"feature/web","startingRevision":"main"},
            {"repositoryId":"sdk","branch":"feature/sdk","startingRevision":"v1"}
        ],
        "repositoryPlan":plan
    });
    let runs = "/api/agents/runs";
    for invalid in [
        json!({"assignment":{"stepId":"build","repositoryId":"missing"}}),
        json!({"assignment":{"stepId":"build","repositoryId":"web"}}),
        json!({"assignment":{"stepId":"web","repositoryId":"api"}}),
        json!({"handoff":{"from":"web","to":"sdk","condition":"after-verification"}}),
        json!({"handoff":{"from":"build","to":"web","condition":"after-deployment"}}),
        json!({"handoff":{"from":"build","to":"web","condition":"after-verification","environment":"QA"}}),
        json!({"handoff":{"from":"build","to":"sdk","condition":"after-verification"}}),
    ] {
        let mut candidate = input.clone();
        if let Some(assignment) = invalid.get("assignment") {
            candidate["repositoryPlan"]["assignments"][0] = assignment.clone();
        }
        if let Some(handoff) = invalid.get("handoff") {
            candidate["repositoryPlan"]["handoffs"][0] = handoff.clone();
        }
        assert_eq!(send(app.clone(), "POST", runs, candidate, None).await.0, StatusCode::BAD_REQUEST);
    }
    let mut incomplete = input.clone();
    incomplete["ticket"] = json!("HANDOFF-incomplete");
    incomplete["repositoryPlan"] = json!({ "assignments": [
        {"stepId":"build","repositoryId":"api"},{"stepId":"web","repositoryId":"web"}
    ], "handoffs": [] });
    let (status, issues) = send(app.clone(), "POST", runs, incomplete, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(issues["repositoryPlanIssues"].as_array().unwrap().len(), 3);
    let mut structurally_complete = input.clone();
    structurally_complete["ticket"] = json!("HANDOFF-pinned");
    for target in structurally_complete["repositoryTargets"].as_array_mut().unwrap() {
        target["startingRevision"] = json!("0123456789abcdef0123456789abcdef01234567");
    }
    let (status, checked) = send(app.clone(), "POST", runs, structurally_complete, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(checked["repositoryPlanIssues"], json!([]));
    assert_eq!(checked["capabilities"]["canStart"], false);
    input["repositoryPlan"]["handoffs"][1]["environment"] = json!(" QA ");
    let mut cases = Vec::new();
    for outcome in ["failed", "cancelled"] {
        let mut candidate = input.clone();
        candidate["ticket"] = json!(format!("HANDOFF-{outcome}"));
        let (status, saved) = send(app.clone(), "POST", runs, candidate, None).await;
        assert_eq!(status, StatusCode::OK);
        cases.push((outcome, saved));
    }
    let (status, saved) = send(app.clone(), "POST", runs, input, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(saved["repositoryPlan"], plan);
    assert_eq!(saved["execution"], Value::Null);
    assert_eq!(send(app.clone(), "DELETE", "/api/agents/workflows/release", Value::Null, None).await.0, StatusCode::OK);
    let key = saved["ticketKey"].as_str().unwrap();
    let (status, updated) = send(app.clone(), "PUT", &format!("{runs}/{key}"), json!({"customPrompt":"Retain saved plan"}), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["repositoryPlan"], plan);
    let start = json!({"action":"analyze","dryRun":true,"confirmCodeChanges":false,
        "expectedUpdatedAt":updated["updatedAt"],"requestId":"handoff-1"});
    let route = format!("{runs}/{key}");
    let (status, started) = send(app.clone(), "POST", &format!("{route}/start"), start.clone(), None).await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(started["state"], "waiting-deployment");
    assert_eq!(started["run"]["isActive"], false);
    let report = &started["run"]["workflowSimulation"];
    assert_eq!(report["steps"][1]["status"], "complete");
    assert_eq!(report["steps"][2]["status"], "waiting-deployment");
    assert_eq!(report["steps"][2]["artifactPath"], Value::Null);
    assert_eq!(report["steps"][3]["status"], "not-started");
    assert_eq!(report["handoffs"][0]["verificationPassed"], true);
    let deployment = format!("{route}/deployment-confirmation");
    let confirmation = json!({"executionId":started["executionId"],"from":"build","to":"sdk",
        "environment":"QA","revision":report["handoffs"][1]["revision"],"result":"succeeded","reference":"sample-pipeline-1"});
    for (field, wrong) in [("environment","Production"),("revision","stale-revision"),("executionId","stale-attempt")] {
        let mut invalid = confirmation.clone();
        invalid[field] = json!(wrong);
        assert_eq!(send(app.clone(), "POST", &deployment, invalid, None).await.0, StatusCode::CONFLICT);
    }

    drop(app);
    let app = open_app();
    let (_, loaded) = send(app.clone(), "GET", &route, Value::Null, None).await;
    assert_eq!(loaded["execution"]["state"], "waiting-deployment");
    let (status, confirmed) = send(app.clone(), "POST", &deployment, confirmation.clone(), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(confirmed["execution"]["executionId"], started["executionId"]);
    assert_eq!(confirmed["execution"]["state"], "completed");
    assert_eq!(confirmed["workflowSimulation"]["steps"][2]["batch"], 3);
    assert_eq!(confirmed["workflowSimulation"]["steps"][3]["status"], "complete");
    assert_eq!(confirmed["workflowSimulation"]["handoffs"][1]["deployment"]["reference"], "sample-pipeline-1");
    assert!(confirmed["artifacts"].as_array().unwrap().iter().any(|file| file["relativePath"] == "analysis/workflow/step-003.md"));
    let (status, duplicate) = send(app.clone(), "POST", &deployment, confirmation.clone(), None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(duplicate["reviewVersion"], confirmed["reviewVersion"]);
    assert_eq!(duplicate["workflowSimulation"], confirmed["workflowSimulation"]);

    let mut rerun = start;
    rerun["requestId"] = json!("handoff-2");
    assert_eq!(send(app.clone(), "POST", &format!("{route}/start"), rerun, None).await.0, StatusCode::ACCEPTED);
    assert_eq!(send(app.clone(), "POST", &deployment, confirmation, None).await.0, StatusCode::CONFLICT);

    for (outcome, saved) in cases {
        let route = format!("{runs}/{}", saved["ticketKey"].as_str().unwrap());
        let (status, paused) = send(app.clone(), "POST", &format!("{route}/start"), json!({
            "action":"analyze","dryRun":true,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":"handoff"
        }), None).await;
        assert_eq!(status, StatusCode::ACCEPTED);
        let (status, stopped) = send(app.clone(), "POST", &format!("{route}/deployment-confirmation"), json!({
            "executionId":paused["executionId"],"from":"build","to":"sdk","environment":"QA",
            "revision":paused["run"]["workflowSimulation"]["handoffs"][1]["revision"],"result":outcome,"reference":"sample-pipeline-2"
        }), None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stopped["execution"]["state"], outcome);
        assert_eq!(stopped["workflowSimulation"]["steps"][1]["status"], "complete");
        assert_eq!(stopped["workflowSimulation"]["steps"][2]["status"], "blocked");
        assert_eq!(stopped["workflowSimulation"]["steps"][3]["status"], "blocked");
        assert_eq!(stopped["workflowSimulation"]["steps"][2]["artifactPath"], Value::Null);
    }
}

#[test]
fn plan_checks_do_not_hide_cross_repository_transitions_behind_review_steps() {
    use d9_flow_server::runs::{RepositoryPlan, SavedRepositoryTarget};
    let workflow = serde_json::from_value(json!({"id":"indirect","name":"Indirect handoff",
        "steps":[{"id":"a","type":"custom","name":"A"},{"id":"review","type":"review","name":"Review"},{"id":"b","type":"custom","name":"B"}],
        "connections":[{"from":"a","to":"review"},{"from":"review","to":"b"}]})).unwrap();
    let targets: Vec<SavedRepositoryTarget> = serde_json::from_value(json!([
        {"repositoryId":"a","repositoryName":"A","branch":"feature/a","startingRevision":"0123456789abcdef0123456789abcdef01234567"},
        {"repositoryId":"b","repositoryName":"B","branch":"feature/b","startingRevision":"0123456789abcdef0123456789abcdef01234567"}
    ])).unwrap();
    let plan: RepositoryPlan = serde_json::from_value(json!({"assignments":[{"stepId":"a","repositoryId":"a"},{"stepId":"b","repositoryId":"b"}],"handoffs":[]})).unwrap();
    assert!(plan.execution_plan_issues(&targets, Some(&workflow)).iter().any(|issue| issue.contains("unassigned step")));
}

#[test]
fn plan_checks_require_reviewed_repository_dependencies_to_run_first() {
    use d9_flow_server::runs::{RepositoryPlan, SavedRepositoryTarget};
    let mut workflow: d9_flow_server::domain::Workflow = serde_json::from_value(json!({"id":"order","name":"Order",
        "steps":[{"id":"api","type":"custom","name":"API"},{"id":"web","type":"custom","name":"Web"}],
        "connections":[{"from":"web","to":"api"}]})).unwrap();
    let targets: Vec<SavedRepositoryTarget> = serde_json::from_value(json!([
        {"repositoryId":"api","repositoryName":"API","branch":"feature/api","startingRevision":"0123456789abcdef0123456789abcdef01234567"},
        {"repositoryId":"web","repositoryName":"Web","branch":"feature/web","startingRevision":"0123456789abcdef0123456789abcdef01234567","dependsOn":[{"repositoryId":"api","description":"Reviewed API dependency"}]}
    ])).unwrap();
    let mut plan: RepositoryPlan = serde_json::from_value(json!({"assignments":[{"stepId":"api","repositoryId":"api"},{"stepId":"web","repositoryId":"web"}],"handoffs":[]})).unwrap();
    assert!(plan.execution_plan_issues(&targets, Some(&workflow)).iter().any(|issue| issue.contains("prerequisite repository")));
    workflow.connections[0].from = "api".into();
    workflow.connections[0].to = "web".into();
    plan.handoffs = serde_json::from_value(json!([{"from":"api","to":"web","condition":"after-verification"}])).unwrap();
    assert!(plan.execution_plan_issues(&targets, Some(&workflow)).is_empty());
    workflow.connections.clear();
    plan.handoffs.clear();
    assert!(plan.execution_plan_issues(&targets, Some(&workflow)).iter().any(|issue| issue.contains("prerequisite repository")));
}

/**
 * Exercises the original create/update fields, overview response, protected previews and non-executing start boundary.
 */
#[tokio::test]
async fn run_http_contract_and_start_is_explicitly_unavailable() {
    let (data, root, store) = environment();
    let app = router(AppState::new(
        Config {
            api_port: DEFAULT_API_PORT,
            frontend_port: DEFAULT_FRONTEND_PORT,
            data_dir: data.path().to_owned(),
            repository_root: Some(root.path().to_owned()),
        },
        Arc::new(store),
    ));
    let payload = serde_json::to_value(intake(root.path(), "HTTP-1")).unwrap();
    assert_eq!(
        send(
            app.clone(),
            "POST",
            "/api/agents/runs",
            payload.clone(),
            Some("https://foreign.example")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, saved) = send(app.clone(), "POST", "/api/agents/runs", payload, None).await;
    assert_eq!(status, StatusCode::OK);
    let route = format!("/api/agents/runs/{}", saved["ticketKey"].as_str().unwrap());
    let (_, detail) = send(app.clone(), "GET", &route, Value::Null, None).await;
    assert_eq!(detail["sourceTicketId"], "HTTP-1");
    assert!(detail["artifacts"].is_array());
    assert!(detail["logs"].is_array());
    let (_, overview) = send(
        app.clone(),
        "GET",
        "/api/agents/overview",
        Value::Null,
        None,
    )
    .await;
    assert_eq!(overview["activeRunKeys"], json!([]));
    assert_eq!(overview["available"], false);
    let (_, updated) = send(
        app.clone(),
        "PUT",
        &route,
        json!({"customPrompt":"HTTP update","stopBeforeCode":false}),
        None,
    )
    .await;
    assert_eq!(updated["customPrompt"], "HTTP update");
    let (_, preview) = send(
        app.clone(),
        "GET",
        &(route.clone() + "/file?path=source%2Fcustom-prompt.md"),
        Value::Null,
        None,
    )
    .await;
    assert_eq!(preview["content"], "HTTP update");
    assert_eq!(
        send(
            app.clone(),
            "GET",
            &(route.clone() + "/file?path=..%2Fruns.json"),
            Value::Null,
            None
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(
        send(
            app.clone(),
            "POST",
            &(route.clone() + "/start"),
            json!({"confirmCodeChanges":true}),
            None
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        send(
            app.clone(),
            "POST",
            &(route.clone() + "/start"),
            json!({"action":"analyze","dryRun":true,"confirmCodeChanges":false,
                "expectedUpdatedAt":updated["updatedAt"],"requestId":"disabled-runtime"}),
            None
        )
        .await
        .0,
        StatusCode::NOT_IMPLEMENTED
    );
    let (_, unchanged) = send(app.clone(), "GET", &route, Value::Null, None).await;
    assert_eq!(unchanged["status"], "not-started");
    assert_eq!(unchanged["isActive"], false);
    assert_eq!(
        send(app, "DELETE", &route, Value::Null, None).await.0,
        StatusCode::OK
    );
}

/**
 * Sorts actual instants correctly when RFC3339 fractional precision differs between saved records.
 */
#[test]
fn run_list_orders_timestamps_by_instant_instead_of_string_width() {
    let (data, root, store) = environment();
    store.create_run(intake(root.path(), "TIME-1")).unwrap();
    store.create_run(intake(root.path(), "TIME-2")).unwrap();
    drop(store);
    let path = data.path().join("runs.json");
    let mut records: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    records[0]["updatedAt"] = json!("2026-11-18T00:00:00.100Z");
    records[1]["updatedAt"] = json!("2026-11-18T00:00:00.100001Z");
    fs::write(&path, records.to_string()).unwrap();
    let reopened =
        Store::open_with_repository_root(data.path(), Some(root.path().to_owned())).unwrap();
    assert_eq!(reopened.runs().unwrap()[0]["sourceTicketId"], "TIME-2");
}
