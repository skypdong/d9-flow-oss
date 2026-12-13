#![cfg(windows)]
//! Real PowerShell/native-CLI analysis path exercised exclusively with a guarded local Codex double.

use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::{
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    runner::{RunnerSettings, RunnerSupervisor},
    runs::RunInput,
    storage::Store,
};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};
use tower::ServiceExt;

const HOST: &str = "127.0.0.1:5090";
const DEADLINE: Duration = Duration::from_secs(120);
const POLL: Duration = Duration::from_millis(50);
const FAKE_MARKER: &str = ".d9-test-fake-codex";
const SOURCE_SENTINEL: &str = "generated source must remain byte-identical\n";

/**
 * Retains the single compiled std-only double for every independent test in this binary.
 */
struct CompiledCli {
    _directory: tempfile::TempDir,
    executable: PathBuf,
}
static CLI: OnceLock<CompiledCli> = OnceLock::new();

/**
 * Uses the approved pinned Rust toolchain without adding a Cargo target or dependency.
 */
fn compiled_cli() -> &'static Path {
    &CLI.get_or_init(|| {
        let directory = tempfile::tempdir().unwrap();
        let source = directory.path().join("fake-codex.rs");
        fs::write(&source, include_str!("../test-fixtures/fake-codex.rs")).unwrap();
        let executable = directory.path().join("fake-codex.exe");
        let compiler =
            PathBuf::from(std::env::var_os("USERPROFILE").unwrap()).join(".cargo/bin/rustc.exe");
        let result = Command::new(compiler)
            .args(["--edition=2024", "-D", "warnings"])
            .arg(&source)
            .arg("-o")
            .arg(&executable)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        CompiledCli {
            _directory: directory,
            executable,
        }
    })
    .executable
}

/**
 * Keeps all source, native-double state and execution artifacts under independent generated folders.
 */
struct Fixture {
    data: EvidenceDirectory,
    project: tempfile::TempDir,
    home: PathBuf,
    store: Arc<Store>,
    runner: Arc<RunnerSupervisor>,
    app: Router,
}

/**
 * Resolves installed PowerShell without reading account or configuration files.
 */
fn powershell() -> PathBuf {
    std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())
        .map(|path| path.join("pwsh.exe"))
        .find(|path| path.is_file())
        .expect("PowerShell prerequisite is required")
}

/**
 * Creates a trusted fake at the native CLI boundary while retaining the production PowerShell builder.
 */
fn environment(mode: &str) -> Fixture {
    let data = tempfile::Builder::new()
        .prefix("d9 analysis ")
        .tempdir()
        .unwrap();
    let project = tempfile::tempdir().unwrap();
    fs::write(project.path().join("keep.txt"), SOURCE_SENTINEL).unwrap();
    let home = data.path().join("fake native cli");
    fs::create_dir(&home).unwrap();
    fs::copy(compiled_cli(), home.join("codex.exe")).unwrap();
    fs::write(home.join(FAKE_MARKER), "D9_TEST_FAKE_CODEX").unwrap();
    fs::write(
        home.join("root.txt"),
        data.path().to_string_lossy().as_bytes(),
    )
    .unwrap();
    fs::write(home.join("mode.txt"), mode).unwrap();
    fs::create_dir(home.join("responses")).unwrap();
    for (name, content) in responses("ready") {
        fs::write(home.join("responses").join(name), content.to_string()).unwrap();
    }
    let store = Arc::new(
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap(),
    );
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("runner");
    let runner = RunnerSupervisor::analysis_fixture(
        store.clone(),
        powershell(),
        bundle,
        home.join("codex.exe"),
        DEADLINE,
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
        home,
        store,
        runner,
        app,
    }
}

/**
 * Builds schema-shaped stage responses with model-returned Markdown supplied as data.
 */
fn responses(outcome: &str) -> Vec<(&'static str, Value)> {
    let documents = [
        "analysis/requirements.md",
        "analysis/requirement-summary.md",
        "analysis/scope-map.md",
        "analysis/implementation-plan.md",
        "analysis/checklist.md",
        "analysis/open-questions.md",
    ];
    let ba = json!({"ticketKey":"__TICKET_KEY__","status":outcome,"requirementSummary":"Generated fake CLI analysis",
        "acceptanceCriteria":["Preserve generated source"],"assumptions":[],"openQuestions":[],
        "implementationAssessment":{"branch":"","revision":"","summary":"Generated fixture, no provider called","criteria":[]},
        "scopeMap":[],"workstreams":{"beDbRequired":true,"dbRequired":false,"feRequired":false,"reviewRequired":true,"verificationRequired":true,"notes":"Plan only"},
        "implementationPlan":[],"checklist":[],"risks":[],"reviewerFocusAreas":[],"verificationFocusAreas":[],
        "artifactContents":documents.iter().map(|path|json!({"path":path,"content":"# Generated fake CLI artifact\n\nNo model provider was called."})).collect::<Vec<_>>(),"artifactsWritten":documents});
    let mut intake = json!({"ticketKey":"__TICKET_KEY__","runFolder":"__RUN_FOLDER__","status":"ready","currentPhase":"intake","nextAgent":"ba-analyst",
        "decision":"Analyze supplied context","reason":"Generated fixture","parallelAllowed":false,"agentPlan":[],"actions":[],"repoLocks":[],"blockers":[],"artifactContents":[],"updatedArtifacts":[]});
    let mut assignment = intake.clone();
    assignment["currentPhase"] = json!("assignment");
    assignment["nextAgent"] = json!("user");
    assignment["agentPlan"] = json!([{"agentId":"db","required":false,"reason":"No database work"},{"agentId":"be-db","required":true,"reason":"Generated planned backend work"},{"agentId":"fe","required":false,"reason":"No UI work"}]);
    assignment["artifactContents"] = json!([{"path":"analysis/specification.md","content":"# Generated specification\n\nStop for review."},{"path":"assignments/be-db.md","content":"# Generated assignment\n\nDo not implement in this phase."}]);
    intake["updatedArtifacts"] = json!([]);
    vec![
        ("orchestrator-intake.json", intake),
        ("ba-analysis.json", ba),
        ("orchestrator-decision.json", assignment),
    ]
}

/**
 * Captures the same provided task and worker preference used by the real run intake UI.
 */
fn create(fixture: &Fixture, ticket: &str) -> Value {
    let input: RunInput = serde_json::from_value(json!({"source":"Manual","ticket":ticket,"projectRoot":fixture.project.path().to_string_lossy(),
        "mode":"FullFlow","stopBeforeCode":false,"maxConcurrentWorkers":3,"ticketText":"Provided requirements marker","customPrompt":"Preserve source sentinel"})).unwrap();
    fixture.store.create_run(input).unwrap()
}

/**
 * Builds the frozen explicit analysis action, never implementation authorization.
 */
fn start(saved: &Value, request: &str, dry_run: bool) -> Value {
    json!({"action":"analyze","dryRun":dry_run,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":request})
}

/**
 * Sends JSON through the actual middleware and supervisor without binding a port.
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
 * Resolves a server-generated run route.
 */
fn route(saved: &Value) -> String {
    format!("/api/agents/runs/{}", saved["ticketKey"].as_str().unwrap())
}

/**
 * Waits for a bounded terminal lifecycle; blocked analysis remains distinct from process status.
 */
async fn terminal(fixture: &Fixture, saved: &Value) -> Value {
    let deadline = Instant::now() + DEADLINE;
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
            "analysis timeout: {}; evidence {}",
            detail["execution"],
            fixture.data.path().display()
        );
        tokio::time::sleep(POLL).await;
    }
}

/**
 * Waits for a fake CLI stage rather than timing cancellation against an assumed startup duration.
 */
async fn wait_file(path: &Path) {
    let deadline = Instant::now() + Duration::from_secs(30);
    while !path.is_file() {
        assert!(
            Instant::now() < deadline,
            "fake CLI readiness missing: {}",
            path.display()
        );
        tokio::time::sleep(POLL).await;
    }
}

/**
 * Allows the real three-stage PowerShell path its configured deadline, but fails immediately on premature terminal state.
 */
async fn wait_analysis_stage(fixture: &Fixture, saved: &Value, path: &Path) {
    let deadline = Instant::now() + DEADLINE;
    while !path.is_file() {
        let (_, detail) = send(fixture.app.clone(), "GET", &route(saved), Value::Null).await;
        assert!(
            detail["isActive"] == true,
            "analysis stopped before target stage: {}; root {}",
            detail["execution"],
            fixture.data.path().display()
        );
        assert!(
            Instant::now() < deadline,
            "analysis stage deadline expired: {}",
            path.display()
        );
        tokio::time::sleep(POLL).await;
    }
}

/**
 * Selects the sole generated attempt's recorded stages without mixing records across explicit attempts.
 */
fn captures(home: &Path) -> PathBuf {
    fs::read_dir(home.join("captures"))
        .unwrap()
        .next()
        .unwrap()
        .unwrap()
        .path()
}

/**
 * Exercises exact production arguments, captured preferences, three serial stages, and safe artifact persistence.
 */
#[tokio::test]
async fn analysis_uses_read_only_native_arguments_and_validated_artifacts() {
    let fixture = environment("success");
    let saved = create(&fixture, "ANALYSIS-SUCCESS");
    let changed = serde_json::from_value(json!({"agent":{"id":"ba-analyst","name":"BA / Analyst","context":"Changed after capture"},"model":"gpt-6-luna","reasoningEffort":"low"})).unwrap();
    fixture
        .store
        .save_agent(changed, Some("ba-analyst"))
        .unwrap();
    let body = start(&saved, "analysis-success", false);
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        body.clone(),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    assert_eq!(accepted["kind"], "analysis");
    let (status, retry) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        body,
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    assert_eq!(retry["executionId"], accepted["executionId"]);
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            start(&saved, "analysis-success", true)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let detail = terminal(&fixture, &saved).await;
    assert_eq!(
        detail["execution"]["state"], "completed",
        "{}",
        detail["execution"]
    );
    assert_eq!(
        detail["execution"]["analysisOutcome"], "ready",
        "{}",
        detail["execution"]
    );
    assert_eq!(detail["execution"]["dryRun"], false);
    assert_eq!(detail["execution"]["kind"], "analysis");
    assert_eq!(detail["capabilities"]["canStart"], false);
    assert_eq!(detail["maxConcurrentWorkers"], 3);
    assert_eq!(detail["stopBeforeCode"], false);
    let captured = fs::read_dir(captures(&fixture.home))
        .unwrap()
        .map(Result::unwrap)
        .filter(|entry| entry.path().is_dir())
        .collect::<Vec<_>>();
    assert_eq!(captured.len(), 3);
    assert_eq!(
        fs::read_to_string(captures(&fixture.home).join("invocations.log"))
            .unwrap()
            .lines()
            .count(),
        3
    );
    for entry in captured {
        let args: Vec<String> =
            serde_json::from_slice(&fs::read(entry.path().join("argv.json")).unwrap()).unwrap();
        assert_eq!(&args[..3], ["--no-daemon", "--ask-for-approval", "never"]);
        assert_eq!(args[3], "exec");
        for expected in ["project_root_markers=[]", "features.multi_agent=false"] {
            assert!(
                args.windows(2)
                    .any(|pair| pair[0] == "-c" && pair[1] == expected),
                "missing isolation override: {args:?}"
            );
        }
        for flag in [
            "--ignore-user-config",
            "--ephemeral",
            "--skip-git-repo-check",
            "--json",
        ] {
            assert!(args.iter().any(|value| value == flag), "{args:?}");
        }
        assert!(
            args.windows(2)
                .any(|pair| pair == ["--sandbox", "read-only"])
        );
        assert_eq!(args.last().unwrap(), "-");
        for forbidden in [
            "--add-dir",
            "--approve-for-me",
            "--full-auto",
            "--dangerously-bypass-approvals-and-sandbox",
            "--dangerously-bypass-hook-trust",
            "--ignore-rules",
        ] {
            assert!(!args.iter().any(|value| value == forbidden));
        }
        let schema = PathBuf::from(
            &args[args
                .iter()
                .position(|value| value == "--output-schema")
                .unwrap()
                + 1],
        );
        assert!(schema.is_file());
        let prompt = fs::read_to_string(entry.path().join("stdin.txt")).unwrap();
        assert!(prompt.contains("Provided requirements marker"));
        let agent = if entry.file_name() == "ba-analysis.json" {
            "ba-analyst"
        } else {
            "orchestrator"
        };
        let snapshot = saved["agentSnapshot"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["agent"]["id"] == agent)
            .unwrap();
        assert!(
            args.windows(2)
                .any(|pair| pair[0] == "-m" && pair[1] == snapshot["model"].as_str().unwrap())
        );
        assert!(
            args.iter()
                .any(|value| value.contains("model_reasoning_effort")
                    && value.contains(snapshot["reasoningEffort"].as_str().unwrap()))
        );
        let cwd = fs::read_to_string(entry.path().join("cwd.txt")).unwrap();
        assert!(!Path::new(cwd.trim()).starts_with(fixture.project.path()));
    }
    assert!(
        detail["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["relativePath"] == "analysis/specification.md")
    );
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        SOURCE_SENTINEL
    );
    assert_eq!(fs::read_dir(fixture.project.path()).unwrap().count(), 1);
    fixture.runner.shutdown().await;
}

/**
 * Keeps canonical business outcomes independent of successful native process exit.
 */
#[tokio::test]
async fn blocked_and_user_input_are_validated_outcomes_instead_of_analysis_ready() {
    for (outcome, expected) in [
        ("blocked", "blocked"),
        ("needs-user-input", "needs-user-input"),
        ("no-action-needed", "needs-user-input"),
    ] {
        let fixture = environment("success");
        for (name, mut value) in responses(outcome) {
            if name == "ba-analysis.json" && outcome == "no-action-needed" {
                value["workstreams"]["beDbRequired"] = json!(false);
            }
            fs::write(fixture.home.join("responses").join(name), value.to_string()).unwrap();
        }
        let saved = create(&fixture, outcome);
        let (status, accepted) = send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            start(&saved, outcome, false),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let detail = terminal(&fixture, &saved).await;
        assert_eq!(
            detail["execution"]["analysisOutcome"], expected,
            "{}",
            detail["execution"]
        );
        assert_ne!(detail["execution"]["analysisOutcome"], "ready");
        fixture.runner.shutdown().await;
    }
}

/**
 * Rejects unusable final responses without recovering an earlier successful artifact or retrying a model.
 */
#[tokio::test]
async fn malformed_missing_nonzero_and_oversized_outputs_fail_truthfully() {
    for mode in ["malformed", "missing", "nonzero", "oversized"] {
        let fixture = environment(mode);
        let saved = create(&fixture, mode);
        let (status, accepted) = send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            start(&saved, mode, false),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let detail = terminal(&fixture, &saved).await;
        assert_eq!(
            detail["execution"]["state"], "failed",
            "{mode}: {}",
            detail["execution"]
        );
        assert_ne!(detail["execution"]["analysisOutcome"], "ready");
        let (retry_status, retry) = send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            start(&saved, mode, false),
        )
        .await;
        assert_eq!(
            fs::read_to_string(captures(&fixture.home).join("invocations.log"))
                .unwrap()
                .lines()
                .count(),
            1
        );
        assert_eq!(retry_status, StatusCode::ACCEPTED);
        assert_eq!(retry["executionId"], accepted["executionId"]);
        assert_eq!(
            fs::read_dir(fixture.home.join("captures")).unwrap().count(),
            1
        );
        fixture.runner.shutdown().await;
    }
}

/**
 * Stops the actual inner CLI descendant between stages and never starts implementation or another run.
 */
#[tokio::test]
async fn cancellation_between_stages_stops_the_inner_cli_tree_and_locks_intake() {
    let fixture = environment("hang-assignment");
    let saved = create(&fixture, "CANCEL-ANALYSIS");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start(&saved, "cancel-analysis", false),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED);
    wait_analysis_stage(&fixture, &saved, &fixture.home.join("descendant-heartbeat")).await;
    let second = create(&fixture, "OTHER-ANALYSIS");
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&second) + "/start"),
            start(&second, "other-analysis", false)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send(
            fixture.app.clone(),
            "PUT",
            &route(&saved),
            json!({"customPrompt":"blocked edit"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let payload = json!({"executionId":accepted["executionId"]});
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/cancel"),
            payload.clone()
        )
        .await
        .0,
        StatusCode::OK
    );
    let detail = terminal(&fixture, &saved).await;
    assert_eq!(detail["execution"]["state"], "cancelled");
    assert_ne!(detail["execution"]["analysisOutcome"], "ready");
    let heartbeat = fs::read(fixture.home.join("descendant-heartbeat")).unwrap();
    tokio::time::sleep(POLL * 4).await;
    assert_eq!(
        fs::read(fixture.home.join("descendant-heartbeat")).unwrap(),
        heartbeat
    );
    assert_eq!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/cancel"),
            payload
        )
        .await
        .0,
        StatusCode::OK
    );
    fixture.runner.shutdown().await;
}

/**
 * Keeps unresolved policy/configuration readiness closed without making any real CLI or model request.
 */
#[tokio::test]
async fn missing_policy_and_invalid_intents_never_invoke_a_cli() {
    let fixture = environment("success");
    let saved = create(&fixture, "DENIED-ANALYSIS");
    for mut payload in [
        start(&saved, "implement", false),
        start(&saved, "confirmed", false),
        start(&saved, "executable", false),
    ] {
        match payload["requestId"].as_str().unwrap() {
            "implement" => payload["action"] = json!("implement"),
            "confirmed" => payload["confirmCodeChanges"] = json!(true),
            _ => payload["executable"] = json!("arbitrary.exe"),
        };
        assert!(
            send(
                fixture.app.clone(),
                "POST",
                &(route(&saved) + "/start"),
                payload
            )
            .await
            .0
            .is_client_error()
        );
    }
    let empty = create(&fixture, "EMPTY-CONTEXT");
    let empty = fixture
        .store
        .update_run(
            empty["ticketKey"].as_str().unwrap(),
            serde_json::from_value(
                json!({"source":"Jira","ticket":"EMPTY-1","ticketText":"","customPrompt":""}),
            )
            .unwrap(),
        )
        .unwrap();
    assert!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&empty) + "/start"),
            start(&empty, "empty-context", false)
        )
        .await
        .0
        .is_client_error()
    );
    let flow = serde_json::from_value(json!({"id":"analysis-custom","name":"Generated custom","steps":[{"id":"task","type":"agent","name":"Analyze","agentId":"ba-analyst"}],"connections":[]})).unwrap();
    fixture.store.save(flow, None).unwrap();
    let custom = create(&fixture, "CUSTOM-ANALYSIS");
    let custom = fixture
        .store
        .update_run(
            custom["ticketKey"].as_str().unwrap(),
            serde_json::from_value(json!({"workflowId":"analysis-custom"})).unwrap(),
        )
        .unwrap();
    assert!(
        send(
            fixture.app.clone(),
            "POST",
            &(route(&custom) + "/start"),
            start(&custom, "custom-analysis", false)
        )
        .await
        .0
        .is_client_error()
    );
    let disabled = RunnerSupervisor::new(
        fixture.store.clone(),
        RunnerSettings {
            analysis_enabled: true,
            ..RunnerSettings::default()
        },
    );
    assert_eq!(disabled.runtime()["analysisAvailable"], false);
    assert_eq!(disabled.runtime()["implementationAvailable"], false);
    assert_eq!(disabled.runtime()["liveExecutionAvailable"], false);
    assert!(!fixture.home.join("captures").exists());
    fixture.runner.shutdown().await;
}

/**
 * Keeps draining large inner CLI streams while retaining only bounded logs and no source changes.
 */
#[tokio::test]
async fn inner_cli_output_is_bounded_without_blocking_completion() {
    let fixture = environment("verbose");
    let saved = create(&fixture, "VERBOSE-ANALYSIS");
    let (status, accepted) = send(
        fixture.app.clone(),
        "POST",
        &(route(&saved) + "/start"),
        start(&saved, "verbose-analysis", false),
    )
    .await;
    assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
    let detail = terminal(&fixture, &saved).await;
    assert_eq!(
        detail["execution"]["state"], "completed",
        "{}",
        detail["execution"]
    );
    for log in detail["logs"].as_array().unwrap() {
        assert!(
            log["length"].as_u64().unwrap() <= 1024 * 1024,
            "unbounded log: {log}"
        );
    }
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        SOURCE_SENTINEL
    );
    fixture.runner.shutdown().await;
}

/**
 * Retains only generated fake CLI evidence when an acceptance assertion fails.
 */
struct EvidenceDirectory(tempfile::TempDir);
impl std::ops::Deref for EvidenceDirectory {
    type Target = tempfile::TempDir;
    /**
     * Preserves ordinary temporary-directory access for successful test cleanup.
     */
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}
impl Drop for EvidenceDirectory {
    /**
     * Leaves the failed fixture available for inspecting exact native CLI arguments and diagnostics.
     */
    fn drop(&mut self) {
        if std::thread::panicking() {
            self.0.disable_cleanup(true);
            eprintln!(
                "Retained generated analysis evidence: {}",
                self.0.path().display()
            );
        }
    }
}

/**
 * Rejects model-returned path/identity defects before they can overwrite generated source files.
 */
#[tokio::test]
async fn returned_document_boundaries_and_ticket_identity_are_validated() {
    for defect in ["absolute-path", "duplicate-path", "wrong-ticket"] {
        let fixture = environment("success");
        let file = fixture.home.join("responses/ba-analysis.json");
        let mut response: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
        if defect == "absolute-path" {
            response["artifactContents"][0]["path"] =
                json!(fixture.project.path().join("keep.txt").to_string_lossy());
        } else if defect == "duplicate-path" {
            let duplicate = response["artifactContents"][0].clone();
            response["artifactContents"]
                .as_array_mut()
                .unwrap()
                .push(duplicate);
        } else {
            response["ticketKey"] = json!("wrong-generated-ticket");
        }
        fs::write(file, response.to_string()).unwrap();
        let saved = create(&fixture, defect);
        let (status, accepted) = send(
            fixture.app.clone(),
            "POST",
            &(route(&saved) + "/start"),
            start(&saved, defect, false),
        )
        .await;
        assert_eq!(status, StatusCode::ACCEPTED, "{accepted}");
        let detail = terminal(&fixture, &saved).await;
        assert_eq!(
            detail["execution"]["state"], "failed",
            "{defect}: {}",
            detail["execution"]
        );
        assert!(
            captures(&fixture.home).join("ba-analysis.json").is_dir(),
            "the defective BA response must actually be consumed"
        );
        assert_eq!(
            fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
            SOURCE_SENTINEL
        );
        fixture.runner.shutdown().await;
    }
}

const HOST_ROOT_ENV: &str = "D9_ANALYSIS_HOST_FIXTURE_ROOT";

/**
 * Runs only a marked, disposable analysis host so forced termination exercises the actual inner CLI tree.
 */
#[test]
#[ignore = "only invoked by guarded analysis host-crash acceptance"]
fn analysis_crash_host() {
    let root = fs::canonicalize(PathBuf::from(
        std::env::var_os(HOST_ROOT_ENV).expect("fixture root required"),
    ))
    .unwrap();
    assert!(root.starts_with(fs::canonicalize(std::env::temp_dir()).unwrap()));
    let home = root.join("fake native cli");
    assert_eq!(
        fs::read_to_string(home.join(FAKE_MARKER)).unwrap(),
        "D9_TEST_FAKE_CODEX"
    );
    let project = PathBuf::from(fs::read_to_string(home.join("host-project.txt")).unwrap());
    let store = Arc::new(Store::open_with_repository_root(&root, Some(project)).unwrap());
    let key = fs::read_to_string(home.join("host-key.txt")).unwrap();
    let saved = store.run(&key).unwrap();
    let bundle = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("runner");
    let runner = RunnerSupervisor::analysis_fixture(
        store,
        powershell(),
        bundle,
        home.join("codex.exe"),
        DEADLINE,
    );
    let request = serde_json::from_value(start(&saved, "crash-analysis", false)).unwrap();
    runner.start(&key, request).unwrap();
    let deadline = Instant::now() + DEADLINE;
    while Instant::now() < deadline {
        std::thread::sleep(POLL);
    }
}

/**
 * Owns the deliberately killed host handle so failures cannot leak a background test process.
 */
struct OwnedHost(std::process::Child);
impl Drop for OwnedHost {
    /**
     * Signals only the live handle created by this test, never a numeric persisted execution PID.
     */
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/**
 * Proves forced server death stops the real PowerShell/CLI descendant tree and restart never resumes it.
 */
#[tokio::test]
async fn forced_analysis_host_death_cleans_cli_tree_and_restart_marks_interrupted() {
    let fixture = environment("hang-first");
    let saved = create(&fixture, "CRASH-ANALYSIS");
    fs::write(
        fixture.home.join("host-key.txt"),
        saved["ticketKey"].as_str().unwrap(),
    )
    .unwrap();
    fs::write(
        fixture.home.join("host-project.txt"),
        fixture.project.path().to_string_lossy().as_bytes(),
    )
    .unwrap();
    let data_path = fixture.data.path().to_owned();
    let project_path = fixture.project.path().to_owned();
    drop(fixture.app);
    drop(fixture.runner);
    drop(fixture.store);
    let stdout = fs::File::create(fixture.home.join("host-stdout.log")).unwrap();
    let stderr = fs::File::create(fixture.home.join("host-stderr.log")).unwrap();
    let child = Command::new(std::env::current_exe().unwrap())
        .args([
            "--ignored",
            "--exact",
            "analysis_crash_host",
            "--nocapture",
            "--test-threads=1",
        ])
        .env(HOST_ROOT_ENV, &data_path)
        .current_dir(&data_path)
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .spawn()
        .unwrap();
    let mut host = OwnedHost(child);
    wait_file(&fixture.home.join("cli-heartbeat")).await;
    wait_file(&fixture.home.join("descendant-heartbeat")).await;
    let before = fs::read(fixture.home.join("descendant-heartbeat")).unwrap();
    tokio::time::sleep(POLL * 4).await;
    assert_ne!(
        fs::read(fixture.home.join("descendant-heartbeat")).unwrap(),
        before
    );
    host.0.kill().unwrap();
    host.0.wait().unwrap();
    tokio::time::sleep(POLL * 4).await;
    let cli = fs::read(fixture.home.join("cli-heartbeat")).unwrap();
    let descendant = fs::read(fixture.home.join("descendant-heartbeat")).unwrap();
    tokio::time::sleep(POLL * 4).await;
    assert_eq!(fs::read(fixture.home.join("cli-heartbeat")).unwrap(), cli);
    assert_eq!(
        fs::read(fixture.home.join("descendant-heartbeat")).unwrap(),
        descendant
    );
    let store = Arc::new(Store::open_with_repository_root(&data_path, Some(project_path)).unwrap());
    let runner = RunnerSupervisor::disabled(store.clone());
    let recovered = store.run(saved["ticketKey"].as_str().unwrap()).unwrap();
    assert_eq!(recovered["execution"]["kind"], "analysis");
    assert_eq!(recovered["execution"]["state"], "interrupted");
    assert_ne!(recovered["execution"]["analysisOutcome"], "ready");
    assert_eq!(
        fs::read_dir(fixture.home.join("captures")).unwrap().count(),
        1
    );
    runner.shutdown().await;
}

/**
 * Executes the real host-Git function definitions with a fail-on-call Git double to prove analysis cannot trigger fsmonitor/hooks.
 */
#[test]
fn read_only_analysis_never_invokes_host_git_entrypoints() {
    use std::os::windows::process::CommandExt;
    let directory = tempfile::tempdir().unwrap();
    let script = directory.path().join("host-git-guard.ps1");
    fs::write(&script,r#"param([string]$Source,[string]$ProjectRoot)
$ErrorActionPreference='Stop'
$tokens=$null;$errors=$null
$ast=[Management.Automation.Language.Parser]::ParseFile($Source,[ref]$tokens,[ref]$errors)
if($errors.Count){throw 'Production script could not be parsed'}
foreach($name in @('Invoke-Git','Get-ProjectCurrentCommit','Get-NormalizedToken')){
  $node=$ast.Find({param($candidate) $candidate -is [Management.Automation.Language.FunctionDefinitionAst] -and $candidate.Name -eq $name},$true)
  if(-not $node){throw ('Production function missing: '+$name)}
  . ([scriptblock]::Create($node.Extent.Text))
}
$script:GitWasCalled=$false
function git { $script:GitWasCalled=$true;throw 'Host Git must not run' }
$ReadOnlyAnalysis=$true;$script:HasExplicitProjectRoot=$true
$result=Invoke-Git -Arguments @('status','--porcelain=v1')
$commit=Get-ProjectCurrentCommit -ProjectName (Split-Path -Leaf $ProjectRoot)
if($result.ExitCode -ne 1 -or -not [string]::IsNullOrEmpty($commit) -or $script:GitWasCalled){throw 'Read-only host Git guard failed'}
[Console]::WriteLine('D9_READONLY_HOST_GIT_NOT_INVOKED')
"#).unwrap();
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .join("runner/scripts/Start-AgentsTeam.ps1");
    let output = Command::new(powershell())
        .args([
            "-NoLogo",
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-File",
        ])
        .arg(script)
        .arg("-Source")
        .arg(source)
        .arg("-ProjectRoot")
        .arg(directory.path())
        .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("D9_READONLY_HOST_GIT_NOT_INVOKED")
    );
}
