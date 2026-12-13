//! Simulation-only HTTP lifecycle coverage with deterministic, guarded subprocess fixtures.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::runner::RunnerSettings;
use d9_flow_server::{
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    runner::RunnerSupervisor,
    runs::RunInput,
    storage::Store,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::Arc,
    time::{Duration, Instant},
};
use tower::ServiceExt;

const RUNS_ROUTE: &str = "/api/agents/runs";
const RUNTIME_ROUTE: &str = "/api/agents/runtime";
const HOST: &str = "127.0.0.1:5090";
const FIXTURE_MARKER: &str = ".d9-simulation";
const FIXTURE_RELEASE: &str = "fixture-release";
const FIXTURE_PID: &str = "fixture-child.pid";
const FIXTURE_HEARTBEAT: &str = "fixture-heartbeat";
const STDOUT_TEXT: &str = "guarded simulation stdout";
const STDERR_TEXT: &str = "guarded simulation stderr";
const WAIT_LIMIT: Duration = Duration::from_secs(10);
#[cfg(windows)]
const NATIVE_WAIT_LIMIT: Duration = Duration::from_secs(60);
const POLL_INTERVAL: Duration = Duration::from_millis(25);
const CHILD_LIMIT: Duration = Duration::from_secs(20);
const STREAM_LIMIT: usize = 1024 * 1024;

/**
 * Keeps all runner and project files under independent temporary directories.
 */
struct Fixture {
    data: EvidenceDirectory,
    project: tempfile::TempDir,
    store: Arc<Store>,
    runner: Arc<RunnerSupervisor>,
    app: Router,
}

/**
 * Creates a trusted Rust-only child command, unavailable through HTTP or configuration.
 */
fn environment(child: &str) -> Fixture {
    let data = tempfile::Builder::new()
        .prefix("d9 simulation ")
        .tempdir()
        .unwrap();
    let project = tempfile::tempdir().unwrap();
    fs::write(
        project.path().join("keep.txt"),
        "unchanged generated repository fixture",
    )
    .unwrap();
    let store = Arc::new(
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap(),
    );
    let runner = RunnerSupervisor::fixture(
        store.clone(),
        std::env::current_exe().unwrap(),
        vec![
            "--ignored".into(),
            "--exact".into(),
            child.into(),
            "--nocapture".into(),
            "--test-threads=1".into(),
        ],
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: data.path().to_owned(),
        repository_root: Some(project.path().to_owned()),
    };
    let app = router(AppState::new(config, store.clone()).with_runner(runner.clone()));
    Fixture {
        data: EvidenceDirectory(data),
        project,
        store,
        runner,
        app,
    }
}

/**
 * Captures a generated standard-flow intake without starting any worker.
 */
fn create(fixture: &Fixture, ticket: &str) -> Value {
    let input: RunInput = serde_json::from_value(json!({"source":"Manual","ticket":ticket,
        "projectRoot":fixture.project.path().to_string_lossy(),"ticketText":"Generated criteria",
        "customPrompt":"Keep source files unchanged","mode":"AnalyzeOnly","maxConcurrentWorkers":3})).unwrap();
    fixture.store.create_run(input).unwrap()
}

/**
 * Constructs only the approved simulation request with a stable retry identity.
 */
fn start_body(saved: &Value, request_id: &str) -> Value {
    json!({"action":"analyze","dryRun":true,"confirmCodeChanges":false,
        "expectedUpdatedAt":saved["updatedAt"],"requestId":request_id})
}

/**
 * Exercises the real local middleware, router, JSON validation, and supervisor.
 */
async fn send(app: Router, method: &str, path: &str, body: Value) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", HOST)
        .header("content-type", "application/json")
        .body(Body::from(if body.is_null() {
            String::new()
        } else {
            body.to_string()
        }))
        .unwrap();
    let response = app.oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&bytes).unwrap())
}

/**
 * Resolves only a server-generated ticket key from the fixture response.
 */
fn route(saved: &Value) -> String {
    format!("{RUNS_ROUTE}/{}", saved["ticketKey"].as_str().unwrap())
}

/**
 * Locates the isolated attempt using the returned execution identity.
 */
fn attempt_folder(fixture: &Fixture, accepted: &Value) -> PathBuf {
    let key = accepted["ticketKey"].as_str().unwrap();
    fixture
        .data
        .path()
        .join("executions")
        .join(key)
        .join(accepted["executionId"].as_str().unwrap())
        .join("squad")
        .join("runs")
        .join(key)
}

/**
 * Waits for a server-confirmed terminal state using bounded polling.
 */
async fn terminal(fixture: &Fixture, saved: &Value) -> Value {
    terminal_with_limit(fixture, saved, WAIT_LIMIT).await
}

/**
 * Allows the observed PowerShell startup and three simulated analysis stages their own bounded deadline.
 */
async fn terminal_with_limit(fixture: &Fixture, saved: &Value, timeout: Duration) -> Value {
    let deadline = Instant::now() + timeout;
    loop {
        let (status, detail) = send(fixture.app.clone(), "GET", &route(saved), Value::Null).await;
        assert_eq!(status, StatusCode::OK);
        if matches!(
            detail["execution"]["state"].as_str(),
            Some("completed" | "failed" | "cancelled" | "interrupted")
        ) {
            return detail;
        }
        assert!(
            Instant::now() < deadline,
            "simulation never reached a terminal state: {}; root: {}; logs: {}",
            detail["execution"],
            fixture.data.path().display(),
            fixture_logs(
                &fixture
                    .data
                    .path()
                    .join("executions")
                    .join(detail["ticketKey"].as_str().unwrap())
                    .join(detail["execution"]["executionId"].as_str().unwrap())
                    .join("squad/runs")
                    .join(detail["ticketKey"].as_str().unwrap())
            )
        );
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/**
 * Waits for an owned fixture file rather than assuming a child has already started.
 */
#[cfg(windows)]
async fn wait_file(path: &Path) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !path.is_file() {
        assert!(
            Instant::now() < deadline,
            "fixture output did not appear: {}; logs: {}",
            path.display(),
            fixture_logs(path.parent().unwrap())
        );
        tokio::time::sleep(POLL_INTERVAL).await;
    }
}

/**
 * Guards ignored subprocess entrypoints against execution in a real repository.
 */
fn fixture_folder() -> PathBuf {
    let folder = std::env::current_dir().unwrap();
    assert!(
        folder.join(FIXTURE_MARKER).is_file(),
        "simulation marker is required before any fixture writes"
    );
    folder
}

/**
 * Waits only inside the disposable attempt, and bounds lifetime even if a test fails.
 */
fn wait_release(folder: &Path) {
    let deadline = Instant::now() + CHILD_LIMIT;
    while !folder.join(FIXTURE_RELEASE).is_file() {
        assert!(Instant::now() < deadline, "fixture release timed out");
        std::thread::sleep(POLL_INTERVAL);
    }
}

/**
 * Emits both redirected streams and a harmless artifact after an explicit test release.
 */
#[test]
#[ignore = "only launched by guarded supervisor integration tests"]
fn fixture_complete() {
    let folder = fixture_folder();
    fs::write(
        folder.join("analysis/fixture-argv.json"),
        serde_json::to_vec(&std::env::args().collect::<Vec<_>>()).unwrap(),
    )
    .unwrap();
    println!("{STDOUT_TEXT}");
    eprintln!("{STDERR_TEXT}");
    io::stdout().flush().unwrap();
    io::stderr().flush().unwrap();
    wait_release(&folder);
    fs::create_dir_all(folder.join("analysis")).unwrap();
    fs::write(
        folder.join("analysis/simulation-result.json"),
        r#"{"fixture":true,"liveAgentCalls":0}"#,
    )
    .unwrap();
}

/**
 * Produces a deterministic nonzero exit without invoking a shell or model.
 */
#[test]
#[ignore = "only launched by guarded supervisor integration tests"]
fn fixture_fail() {
    let folder = fixture_folder();
    wait_release(&folder);
    eprintln!("{STDERR_TEXT}");
    io::stderr().flush().unwrap();
    std::process::exit(7);
}

/**
 * Immediately creates an owned descendant to exercise containment before cancellation.
 */
#[test]
#[ignore = "only launched by guarded supervisor integration tests"]
fn fixture_tree() {
    let folder = fixture_folder();
    println!("{STDOUT_TEXT}");
    io::stdout().flush().unwrap();
    fs::write(
        folder.join("analysis/fixture-argv.json"),
        serde_json::to_vec(&std::env::args().collect::<Vec<_>>()).unwrap(),
    )
    .unwrap();
    let mut child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "fixture_grandchild",
            "--nocapture",
            "--test-threads=1",
        ])
        .current_dir(&folder)
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    fs::write(folder.join(FIXTURE_PID), child.id().to_string()).unwrap();
    wait_release(&folder);
    let _ = child.kill();
    let _ = child.wait();
}

/**
 * Records a bounded heartbeat so cleanup can be observed without signalling an arbitrary PID.
 */
#[test]
#[ignore = "only launched by guarded supervisor integration tests"]
fn fixture_grandchild() {
    let folder = fixture_folder();
    let deadline = Instant::now() + CHILD_LIMIT;
    let mut count = 0;
    while Instant::now() < deadline {
        fs::write(folder.join(FIXTURE_HEARTBEAT), count.to_string()).unwrap();
        count += 1;
        std::thread::sleep(POLL_INTERVAL);
    }
}

/**
 * Verifies default construction and malformed/live requests never acquire execution capability.
 */
#[tokio::test]
async fn disabled_runtime_and_live_requests_fail_closed() {
    let fixture = environment("fixture_complete");
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: fixture.data.path().to_owned(),
        repository_root: Some(fixture.project.path().to_owned()),
    };
    let disabled = router(AppState::new(config, fixture.store.clone()));
    let saved = create(&fixture, "DISABLED-1");
    let (status, runtime) = send(disabled.clone(), "GET", RUNTIME_ROUTE, Value::Null).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(runtime["liveExecutionAvailable"], false);
    assert_eq!(runtime["dryRunAvailable"], false);
    assert_eq!(runtime["effectiveWorkerLimit"], 1);
    assert_eq!(runtime["maxConcurrentRuns"], 1);
    let (_, detail) = send(disabled.clone(), "GET", &route(&saved), Value::Null).await;
    assert_eq!(detail["capabilities"]["canSimulate"], false);
    assert_eq!(detail["capabilities"]["canStart"], false);
    for payload in [
        json!({}),
        json!({"confirmCodeChanges":true}),
        json!({"action":"analyze","dryRun":false,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":"live-request"}),
        json!({"action":"implement","dryRun":true,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":"wrong-action"}),
    ] {
        let (status, _) = send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            payload,
        )
        .await;
        assert!(
            status.is_client_error() || status == StatusCode::NOT_IMPLEMENTED,
            "unsafe request accepted: {status}"
        );
    }
    let (_, detail) = send(fixture.app.clone(), "GET", &route(&saved), Value::Null).await;
    assert!(detail["execution"].is_null());
    assert!(!fixture.data.path().join("executions").exists());
    fixture.runner.shutdown().await;
}

/**
 * Covers materialization, retry identity, isolated output previews, logs, and persisted completion.
 */
#[tokio::test]
async fn simulation_materializes_captured_agents_and_completes_without_source_writes() {
    let fixture = environment("fixture_complete");
    let saved = create(&fixture, "SIMULATION-1");
    let body = start_body(&saved, "completion-request");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        body.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["dryRun"], true);
    assert_eq!(accepted["run"]["maxConcurrentWorkers"], 3);
    let folder = attempt_folder(&fixture, &accepted);
    assert!(folder.join(FIXTURE_MARKER).is_file());
    let profiles: Value =
        serde_json::from_slice(&fs::read(folder.join("agent-definitions.json")).unwrap()).unwrap();
    let models: Value =
        serde_json::from_slice(&fs::read(folder.join("agent-models.json")).unwrap()).unwrap();
    let captured = saved["agentSnapshot"].as_array().unwrap();
    assert_eq!(profiles.as_array().unwrap().len(), captured.len());
    for (profile, configuration) in profiles.as_array().unwrap().iter().zip(captured) {
        assert_eq!(profile, &configuration["agent"]);
        assert!(profile.get("agent").is_none());
        let id = profile["id"].as_str().unwrap();
        assert_eq!(models[id]["model"], configuration["model"]);
        assert_eq!(
            models[id]["reasoningEffort"],
            configuration["reasoningEffort"]
        );
    }
    let (retry_status, retry) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        body,
    )
    .await;
    assert_eq!(retry_status, StatusCode::ACCEPTED, "{retry}");
    assert_eq!(retry["executionId"], accepted["executionId"]);
    fs::write(folder.join(FIXTURE_RELEASE), "release generated worker").unwrap();
    let completed = terminal(&fixture, &saved).await;
    assert_eq!(
        completed["execution"]["state"], "completed",
        "{}",
        completed["execution"]
    );
    assert_eq!(completed["execution"]["dryRun"], true);
    assert_eq!(completed["execution"]["exitCode"], 0);
    assert!(completed["execution"]["endedAt"].is_string());
    assert_eq!(completed["capabilities"]["canStart"], false);
    assert_eq!(completed["isActive"], false);
    let id = accepted["executionId"].as_str().unwrap();
    for (stream, expected) in [("stdout", STDOUT_TEXT), ("stderr", STDERR_TEXT)] {
        let name = format!("logs/{id}-{stream}.log");
        assert!(
            completed["logs"]
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["relativePath"] == name)
        );
        let (_, content) = send(
            fixture.app.clone(),
            "GET",
            &format!("{}/file?path={name}", route(&saved)),
            Value::Null,
        )
        .await;
        assert!(
            content["content"].as_str().unwrap().contains(expected),
            "{content}"
        );
    }
    let (_, artifact) = send(
        fixture.app.clone(),
        "GET",
        &(route(&saved) + "/file?path=analysis/simulation-result.json"),
        Value::Null,
    )
    .await;
    assert!(
        artifact["content"]
            .as_str()
            .unwrap()
            .contains("liveAgentCalls")
    );
    for path in [
        "..%2Fruns.json",
        "..%2F..%2Fkeep.txt",
        "%2Fetc%2Fpasswd",
        ".d9-simulation",
    ] {
        assert_eq!(
            send(
                fixture.app.clone(),
                "GET",
                &format!("{}/file?path={path}", route(&saved)),
                Value::Null
            )
            .await
            .0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        "unchanged generated repository fixture"
    );
    assert_eq!(fs::read_dir(fixture.project.path()).unwrap().count(), 1);
    fixture.runner.shutdown().await;
    let expected = completed["execution"].clone();
    let data_path = fixture.data.path().to_owned();
    let root_path = fixture.project.path().to_owned();
    drop(fixture.app);
    drop(fixture.runner);
    drop(fixture.store);
    let reopened = Store::open_with_repository_root(&data_path, Some(root_path)).unwrap();
    assert_eq!(
        reopened.run(saved["ticketKey"].as_str().unwrap()).unwrap()["execution"],
        expected
    );
}

/**
 * Ensures the global single-flight gate and pending metadata edits share one serialization boundary.
 */
#[tokio::test]
async fn competing_starts_and_pending_edits_are_serialized() {
    let fixture = environment("fixture_complete");
    let first = create(&fixture, "RACE-1");
    let second = create(&fixture, "RACE-2");
    let first_path = route(&first) + "/start";
    let second_path = route(&second) + "/start";
    let (left, right) = tokio::join!(
        send(
            fixture.app.clone(),
            "POST",
            &first_path,
            start_body(&first, "race-first")
        ),
        send(
            fixture.app.clone(),
            "POST",
            &second_path,
            start_body(&second, "race-second")
        )
    );
    assert!(
        matches!(
            (left.0, right.0),
            (StatusCode::ACCEPTED, StatusCode::CONFLICT)
                | (StatusCode::CONFLICT, StatusCode::ACCEPTED)
        ),
        "{left:?} {right:?}"
    );
    let (saved, accepted) = if left.0 == StatusCode::ACCEPTED {
        (&first, left.1)
    } else {
        (&second, right.1)
    };
    assert_eq!(
        send(
            fixture.app.clone(),
            "PUT",
            &route(saved),
            json!({"customPrompt":"must not overwrite pending execution"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(fixture.app.clone(), "DELETE", &route(saved), Value::Null)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(saved) + "/start"),
            start_body(saved, "different-request")
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    fs::write(
        attempt_folder(&fixture, &accepted).join(FIXTURE_RELEASE),
        "release",
    )
    .unwrap();
    let _ = terminal(&fixture, saved).await;
    fixture.runner.shutdown().await;
}

/**
 * Rejects stale intake, unsupported modes, and custom graphs before materializing a process.
 */
#[tokio::test]
async fn stale_and_unsupported_intakes_cannot_start() {
    let fixture = environment("fixture_complete");
    let saved = create(&fixture, "STALE-START");
    fixture
        .store
        .update_run(
            saved["ticketKey"].as_str().unwrap(),
            serde_json::from_value(json!({"customPrompt":"newer saved context"})).unwrap(),
        )
        .unwrap();
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            start_body(&saved, "stale-request")
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    for mode in ["ReviewOnly", "VerifyOnly"] {
        let run = create(&fixture, mode);
        let changed = fixture
            .store
            .update_run(
                run["ticketKey"].as_str().unwrap(),
                serde_json::from_value(json!({"mode":mode})).unwrap(),
            )
            .unwrap();
        let (status, _) = send(
            fixture.app.clone(),
            "POST",
            &(route(&changed) + "/start"),
            start_body(&changed, mode),
        )
        .await;
        assert!(status.is_client_error() || status == StatusCode::NOT_IMPLEMENTED);
    }
    let workflow = serde_json::from_value(json!({"id":"simulation-custom","name":"Generated custom flow","steps":[{"id":"task","type":"agent","name":"Analyze","agentId":"ba-analyst"}],"connections":[]})).unwrap();
    fixture.store.save(workflow, None).unwrap();
    let custom = create(&fixture, "CUSTOM-START");
    let captured = fixture
        .store
        .update_run(
            custom["ticketKey"].as_str().unwrap(),
            serde_json::from_value(json!({"workflowId":"simulation-custom"})).unwrap(),
        )
        .unwrap();
    let (status, _) = send(
        fixture.app.clone(),
        "POST",
        &(route(&captured) + "/start"),
        start_body(&captured, "custom-request"),
    )
    .await;
    assert!(status.is_client_error() || status == StatusCode::NOT_IMPLEMENTED);
    assert!(!fixture.data.path().join("executions").exists());
    fixture.runner.shutdown().await;
}

/**
 * Reports nonzero worker exits truthfully and keeps their diagnostic stream available.
 */
#[tokio::test]
async fn failed_worker_records_exit_code_and_stderr() {
    let fixture = environment("fixture_fail");
    let saved = create(&fixture, "FAILURE-1");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "failure-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    fs::write(
        attempt_folder(&fixture, &accepted).join(FIXTURE_RELEASE),
        "release",
    )
    .unwrap();
    let failed = terminal(&fixture, &saved).await;
    assert_eq!(failed["execution"]["state"], "failed", "{failed}");
    assert_eq!(failed["execution"]["exitCode"], 7);
    assert_eq!(failed["capabilities"]["canCancel"], false);
    assert_eq!(failed["isActive"], false);
    fixture.runner.shutdown().await;
}

/**
 * Verifies matching cancellation is idempotent and stale attempt identities cannot cancel a new one.
 */
#[tokio::test]
async fn cancel_is_idempotent_and_rejects_obsolete_execution_ids() {
    let fixture = environment("fixture_complete");
    let saved = create(&fixture, "CANCEL-1");
    let (_, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "cancel-request"),
    )
    .await;
    let cancel_path = route(&saved) + "/cancel";
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &cancel_path,
            json!({"executionId":"obsolete-attempt"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let payload = json!({"executionId":accepted["executionId"]});
    let (status, cancel_response) =
        send(fixture.app.clone(), "POST", &cancel_path, payload.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        matches!(
            cancel_response["execution"]["state"].as_str(),
            Some("cancelling" | "cancelled")
        ),
        "first cancellation: {}",
        cancel_response["execution"]
    );
    let cancelled = terminal(&fixture, &saved).await;
    assert_eq!(cancelled["execution"]["state"], "cancelled", "{cancelled}");
    let (status, again) = send(fixture.app.clone(), "POST", &cancel_path, payload.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(again["execution"]["executionId"], accepted["executionId"]);
    let (new_status, newer) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&cancelled, "newer-request"),
    )
    .await;
    assert_eq!(new_status, StatusCode::ACCEPTED, "{newer}");
    assert_ne!(newer["executionId"], accepted["executionId"]);
    assert_eq!(
        send(fixture.app.clone(), "POST", &cancel_path, payload)
            .await
            .0,
        StatusCode::CONFLICT
    );
    fs::write(
        attempt_folder(&fixture, &newer).join(FIXTURE_RELEASE),
        "release",
    )
    .unwrap();
    let finished = terminal(&fixture, &saved).await;
    assert_eq!(
        finished["execution"]["executionId"], newer["executionId"],
        "newer retry terminal"
    );
    fixture.runner.shutdown().await;
}

/**
 * Proves Windows containment stops an immediate descendant instead of only the direct child.
 */
#[cfg(windows)]
#[tokio::test]
async fn cancellation_stops_the_owned_process_tree() {
    let fixture = environment("fixture_tree");
    let saved = create(&fixture, "TREE-1");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "tree-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let folder = attempt_folder(&fixture, &accepted);
    wait_file(&folder.join(FIXTURE_PID)).await;
    wait_file(&folder.join(FIXTURE_HEARTBEAT)).await;
    let (status, _) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/cancel"),
        json!({"executionId":accepted["executionId"]}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        terminal(&fixture, &saved).await["execution"]["state"],
        "cancelled"
    );
    let heartbeat = fs::read(folder.join(FIXTURE_HEARTBEAT)).unwrap();
    tokio::time::sleep(POLL_INTERVAL * 8).await;
    assert_eq!(
        fs::read(folder.join(FIXTURE_HEARTBEAT)).unwrap(),
        heartbeat,
        "a descendant kept working after cancellation"
    );
    fixture.runner.shutdown().await;
}

/**
 * Awaits shutdown cleanup and makes the persisted attempt terminal before releasing store ownership.
 */
#[tokio::test]
async fn shutdown_cancels_the_active_simulation_without_retaining_a_pid() {
    let fixture = environment("fixture_complete");
    let saved = create(&fixture, "SHUTDOWN-1");
    let (status, _) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "shutdown-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    fixture.runner.shutdown().await;
    let final_run = fixture
        .store
        .run(saved["ticketKey"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        final_run["execution"]["state"], "cancelled",
        "{}",
        final_run["execution"]
    );
    assert_eq!(final_run["isActive"], false);
    assert!(final_run["execution"]["endedAt"].is_string());
    assert!(final_run["execution"].get("pid").is_none());
    assert!(final_run["execution"].get("processId").is_none());
}

/**
 * Limits failure diagnostics to logs owned by one disposable attempt.
 */
fn fixture_logs(folder: &Path) -> String {
    fs::read_dir(folder.join("logs"))
        .unwrap()
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .path()
                .extension()
                .is_some_and(|extension| extension == "log")
        })
        .filter_map(|entry| fs::read_to_string(entry.path()).ok())
        .collect::<Vec<_>>()
        .join("\n")
}

/**
 * Writes beyond both pipe capacities to exercise continuous draining and bounded storage.
 */
#[test]
#[ignore = "only launched by guarded supervisor integration tests"]
fn fixture_verbose() {
    let folder = fixture_folder();
    wait_release(&folder);
    let bytes = vec![b'x'; STREAM_LIMIT * 2];
    io::stdout().write_all(&bytes).unwrap();
    io::stdout().flush().unwrap();
    io::stderr().write_all(&bytes).unwrap();
    io::stderr().flush().unwrap();
}

/**
 * Keeps verbose children from deadlocking while bounding each stored output stream.
 */
#[tokio::test]
async fn verbose_output_is_drained_and_bounded() {
    let fixture = environment("fixture_verbose");
    let saved = create(&fixture, "VERBOSE-1");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "verbose-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let folder = attempt_folder(&fixture, &accepted);
    fs::write(folder.join(FIXTURE_RELEASE), "release").unwrap();
    let completed = terminal(&fixture, &saved).await;
    assert_eq!(
        completed["execution"]["state"], "completed",
        "{}",
        completed["execution"]
    );
    for stream in ["stdout", "stderr"] {
        let log = folder.join(format!(
            "logs/{}-{stream}.log",
            accepted["executionId"].as_str().unwrap()
        ));
        assert_eq!(fs::metadata(log).unwrap().len(), STREAM_LIMIT as u64);
    }
    fixture.runner.shutdown().await;
}

/**
 * Records a launch failure durably without publishing an active or resumable worker.
 */
#[tokio::test]
async fn missing_worker_executable_becomes_a_terminal_failure() {
    let mut fixture = environment("fixture_complete");
    fixture.runner = RunnerSupervisor::fixture(
        fixture.store.clone(),
        fixture.data.path().join("missing-worker.exe"),
        Vec::new(),
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: fixture.data.path().to_owned(),
        repository_root: Some(fixture.project.path().to_owned()),
    };
    fixture.app =
        router(AppState::new(config, fixture.store.clone()).with_runner(fixture.runner.clone()));
    let saved = create(&fixture, "SPAWN-FAILURE");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "missing-worker-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(accepted["state"], "failed");
    let detail = terminal(&fixture, &saved).await;
    assert!(
        detail["execution"]["diagnostic"]
            .as_str()
            .unwrap()
            .contains("could not start")
    );
    assert_eq!(detail["isActive"], false);
    assert_eq!(detail["capabilities"]["canCancel"], false);
    fixture.runner.shutdown().await;
}

/**
 * Owns a deliberately unrelated fixture process so assertions cannot leak it on failure.
 */
struct UnrelatedChild(std::process::Child);
impl Drop for UnrelatedChild {
    /**
     * Cleans only the live child handle created by this test, never a saved numeric PID.
     */
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/**
 * Models a persisted crash snapshot and ensures obsolete numeric identities never target another process.
 */
#[tokio::test]
async fn restart_interrupts_saved_attempt_without_resuming_or_signalling_a_reused_pid() {
    let fixture = environment("fixture_complete");
    let saved = create(&fixture, "RESTART-1");
    let (_, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "restart-request"),
    )
    .await;
    let mut crashed: Value =
        serde_json::from_slice(&fs::read(fixture.data.path().join("runs.json")).unwrap()).unwrap();
    let unrelated_folder = tempfile::tempdir().unwrap();
    fs::write(
        unrelated_folder.path().join(FIXTURE_MARKER),
        "generated unrelated fixture",
    )
    .unwrap();
    let mut unrelated = UnrelatedChild(
        Command::new(std::env::current_exe().unwrap())
            .args([
                "--ignored",
                "--exact",
                "fixture_grandchild",
                "--nocapture",
                "--test-threads=1",
            ])
            .current_dir(unrelated_folder.path())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    crashed[0]["executions"][0]["execution"]["processId"] = json!(unrelated.0.id());
    fixture.runner.shutdown().await;
    let data_path = fixture.data.path().to_owned();
    let project_path = fixture.project.path().to_owned();
    drop(fixture.app);
    drop(fixture.runner);
    drop(fixture.store);
    fs::write(
        data_path.join("runs.json"),
        serde_json::to_vec_pretty(&crashed).unwrap(),
    )
    .unwrap();
    let reopened =
        Arc::new(Store::open_with_repository_root(&data_path, Some(project_path)).unwrap());
    let recovered = RunnerSupervisor::fixture(
        reopened.clone(),
        std::env::current_exe().unwrap(),
        vec!["never-resume".into()],
    );
    let detail = reopened.run(saved["ticketKey"].as_str().unwrap()).unwrap();
    assert_eq!(detail["execution"]["state"], "interrupted");
    assert_eq!(detail["execution"]["executionId"], accepted["executionId"]);
    assert_eq!(detail["isActive"], false);
    assert!(detail["execution"].get("processId").is_none());
    assert!(
        unrelated.0.try_wait().unwrap().is_none(),
        "restart signalled an unrelated live process"
    );
    assert_eq!(
        fs::read_dir(
            data_path
                .join("executions")
                .join(saved["ticketKey"].as_str().unwrap())
        )
        .unwrap()
        .count(),
        1
    );
    recovered.shutdown().await;
    assert!(unrelated.0.try_wait().unwrap().is_none());
}

/**
 * Resolves the already-installed native PowerShell from this test process's executable search path.
 */
#[cfg(windows)]
fn powershell() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|directory| directory.join("pwsh.exe"))
        .find(|path| path.is_file())
        .map(|path| fs::canonicalize(path).unwrap())
        .expect("native dry-run requires installed pwsh on PATH")
}

/**
 * Exercises the actual vendored PowerShell analysis path with its fixed fail-on-call Codex stub.
 */
#[cfg(windows)]
#[tokio::test]
async fn vendored_legacy_dry_run_produces_simulated_analysis_without_codex_or_source_writes() {
    let mut fixture = environment("fixture_complete");
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("runner");
    fixture.runner = RunnerSupervisor::new(
        fixture.store.clone(),
        RunnerSettings {
            enabled: true,
            powershell_path: Some(powershell()),
            bundle_root: Some(bundle.clone()),
            ..RunnerSettings::default()
        },
    );
    assert_eq!(
        fixture.runner.runtime()["dryRunAvailable"],
        true,
        "{}",
        fixture.runner.runtime()
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: fixture.data.path().to_owned(),
        repository_root: Some(fixture.project.path().to_owned()),
    };
    fixture.app =
        router(AppState::new(config, fixture.store.clone()).with_runner(fixture.runner.clone()));
    let saved = create(&fixture, "LEGACY-DRY-RUN");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "legacy-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let completed = terminal_with_limit(&fixture, &saved, NATIVE_WAIT_LIMIT).await;
    let folder = attempt_folder(&fixture, &accepted);
    assert_eq!(
        completed["execution"]["state"],
        "completed",
        "{}; logs: {}",
        completed["execution"],
        fixture_logs(&folder)
    );
    assert_eq!(completed["execution"]["exitCode"], 0);
    assert!(folder.join("analysis/requirements.md").is_file());
    assert!(folder.join("analysis/specification.md").is_file());
    assert!(
        fs::read_to_string(folder.join("analysis/requirements.md"))
            .unwrap()
            .to_lowercase()
            .contains("simulation only")
    );
    let staged_stub = folder
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .join("scripts/Reject-Codex.ps1");
    assert_eq!(
        fs::read(staged_stub).unwrap(),
        fs::read(bundle.join("scripts/Reject-Codex.ps1")).unwrap()
    );
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        "unchanged generated repository fixture"
    );
    assert_eq!(fs::read_dir(fixture.project.path()).unwrap().count(), 1);
    fixture.runner.shutdown().await;
}

/**
 * Retains only generated fixture state on assertion failures for reproducible diagnostics.
 */
struct EvidenceDirectory(tempfile::TempDir);
impl std::ops::Deref for EvidenceDirectory {
    type Target = tempfile::TempDir;
    /**
     * Delegates temporary-path access without changing cleanup on successful tests.
     */
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for EvidenceDirectory {
    /**
     * Preserves the failed fixture and prints its exact location before normal field cleanup.
     */
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.disable_cleanup(true);
            eprintln!(
                "Retained generated runner failure evidence: {}",
                self.0.path().display()
            );
        }
    }
}

/**
 * Verifies the native process adapter preserves spaces, quotes, and trailing backslashes literally.
 */
#[tokio::test]
async fn fixture_arguments_are_preserved_without_shell_interpolation() {
    let mut fixture = environment("fixture_complete");
    let quoted = r#"unmatched filter "with quotes" and trailing\"#;
    let args: Vec<String> = [
        "--ignored",
        "--exact",
        "fixture_complete",
        "--nocapture",
        "--test-threads=1",
        "--skip",
        quoted,
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    fixture.runner = RunnerSupervisor::fixture(
        fixture.store.clone(),
        std::env::current_exe().unwrap(),
        args.clone(),
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: fixture.data.path().to_owned(),
        repository_root: Some(fixture.project.path().to_owned()),
    };
    fixture.app =
        router(AppState::new(config, fixture.store.clone()).with_runner(fixture.runner.clone()));
    let saved = create(&fixture, "ARGV-1");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start_body(&saved, "argv-request"),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    let folder = attempt_folder(&fixture, &accepted);
    fs::write(folder.join(FIXTURE_RELEASE), "release").unwrap();
    let completed = terminal(&fixture, &saved).await;
    assert_eq!(completed["execution"]["state"], "completed");
    let actual: Vec<String> =
        serde_json::from_slice(&fs::read(folder.join("analysis/fixture-argv.json")).unwrap())
            .unwrap();
    assert_eq!(&actual[1..], args.as_slice());
    fixture.runner.shutdown().await;
}

/**
 * Exercises offline custom workflow dispatch and the human review boundary through HTTP.
 */
#[tokio::test]
async fn offline_custom_workflow_simulation_uses_the_saved_graph() {
    let mut fixture = environment("fixture_complete");
    fixture.runner = RunnerSupervisor::new(
        fixture.store.clone(),
        RunnerSettings {
            workflow_simulation_enabled: true,
            ..RunnerSettings::default()
        },
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: fixture.data.path().to_owned(),
        repository_root: Some(fixture.project.path().to_owned()),
    };
    fixture.app =
        router(AppState::new(config, fixture.store.clone()).with_runner(fixture.runner.clone()));
    for (ticket, review_type) in [("WORKFLOW-SAMPLE", "agent"), ("WORKFLOW-GATE", "review")] {
        let workflow = serde_json::from_value(json!({
            "id":ticket, "name":ticket,
            "steps":[
                {"id":"analyze","type":"agent","name":"Analyze","agentId":"ba-analyst"},
                {"id":"spec","type":"custom","name":"Specification","agentId":"ba-analyst"},
                {"id":"report","type":"custom","name":"Report","agentId":"ba-analyst"},
                {"id":"review","type":review_type,"name":"Review","agentId":"ba-analyst"},
                {"id":"done","type":"end","name":"Finish"}
            ],
            "connections":[{"from":"analyze","to":"spec"},{"from":"analyze","to":"report"},
                {"from":"spec","to":"review"},{"from":"report","to":"review"},{"from":"review","to":"done"}]
        })).unwrap();
        fixture.store.save(workflow, None).unwrap();
        let saved = fixture.store.create_run(serde_json::from_value(json!({
            "source":"Manual","ticket":ticket,
            "ticketText":"Generated criteria","workflowId":ticket,"maxConcurrentWorkers":2
        })).unwrap()).unwrap();
        let key = saved["ticketKey"].as_str().unwrap();
        let route = route(&saved);
        let start = route.clone() + "/start";
        assert_eq!(saved["projectRoot"], "");
        let (_, detail) = send(fixture.app.clone(), "GET", &route, Value::Null).await;
        assert_eq!(detail["execution"], Value::Null);
        assert_eq!(detail["capabilities"]["canSimulate"], true);
        assert_eq!(detail["capabilities"]["canAnalyze"], false);
        let mut forbidden = start_body(&saved, "forbidden-real");
        forbidden["dryRun"] = json!(false);
        assert_eq!(
            send(fixture.app.clone(), "POST", &start, forbidden).await.0,
            StatusCode::BAD_REQUEST
        );
        assert!(fixture.store.run_record(key).unwrap().executions.is_empty());

        let request = start_body(&saved, "offline-workflow");
        let (status, ack) = send(fixture.app.clone(), "POST", &start, request.clone()).await;
        assert_eq!(status, StatusCode::ACCEPTED, "{ack}");
        let id = ack["executionId"].as_str().unwrap();
        let (_, result) = send(fixture.app.clone(), "GET", &route, Value::Null).await;
        assert_eq!(result["execution"]["executor"], "offline-workflow");
        assert_eq!(result["execution"]["state"], "completed");
        assert_eq!(result["isActive"], false);
        let report = &result["workflowSimulation"];
        assert_eq!(report["executionId"], id);
        let steps = report["steps"].as_array().unwrap();
        for (step, batch) in steps.iter().zip([1, 2, 2, 3]) {
            assert_eq!(step["batch"], batch);
        }
        for step in &steps[1..3] {
            assert_eq!(step["status"], "complete");
            let path = step["artifactPath"].as_str().unwrap();
            let path = format!("{route}/file?path={path}&expectedExecutionId={id}");
            let (status, file) = send(fixture.app.clone(), "GET", &path, Value::Null).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(file["executionId"], id);
            assert!(file["content"].as_str().unwrap().starts_with("# SAMPLE"));
        }
        if review_type == "review" {
            assert_eq!(report["status"], "waiting-review");
            assert_eq!(steps[3]["status"], "waiting-review");
            assert_eq!(steps[4]["status"], "not-started");
            assert_eq!(steps[4]["artifactPath"], Value::Null);
            assert_eq!(result["capabilities"]["canApproveWorkflowReview"], true);
            let review_route = route.clone() + "/workflow-review";
            let decision = json!({"executionId":id,"stepId":"review","expectedUpdatedAt":report["updatedAt"]});
            for (field, bad) in [("executionId", "old-attempt"), ("stepId", "done"), ("expectedUpdatedAt", "old-checkpoint")] {
                let mut stale = decision.clone();
                stale[field] = json!(bad);
                assert_eq!(send(fixture.app.clone(), "POST", &review_route, stale).await.0, StatusCode::CONFLICT);
            }
            let (status, approved) = send(fixture.app.clone(), "POST", &review_route, decision.clone()).await;
            assert_eq!(status, StatusCode::OK, "{approved}");
            assert_eq!(approved["workflowSimulation"]["status"], "complete");
            assert_eq!(approved["workflowSimulation"]["steps"][4]["status"], "complete");
            assert_eq!(approved["workflowSimulation"]["approvals"][0]["stepId"], "review");
            let (status, replayed) = send(fixture.app.clone(), "POST", &review_route, decision).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(approved["workflowSimulation"], replayed["workflowSimulation"]);
        } else {
            assert_eq!(report["status"], "complete");
            assert_eq!(steps[3]["status"], "complete");
            assert_eq!(steps[4]["status"], "complete");
        }
        let (_, replay) = send(fixture.app.clone(), "POST", &start, request).await;
        assert_eq!(replay["executionId"], id);
        assert_eq!(fixture.store.run_record(key).unwrap().executions.len(), 1);
    }
    assert_eq!(fixture.runner.runtime()["liveExecutionAvailable"], false);
    assert_eq!(fixture.runner.runtime()["dryRunAvailable"], false);
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        "unchanged generated repository fixture"
    );
}
