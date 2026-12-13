//! Windows Job Object kill-on-close proof using a forcibly terminated, guarded fixture host.
#![cfg(windows)]

use d9_flow_server::{
    runner::{RunnerSupervisor, StartRequest},
    runs::RunInput,
    storage::Store,
};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

const ROOT_ENV: &str = "D9_CRASH_FIXTURE_ROOT";
const ROOT_MARKER: &str = ".d9-crash-fixture";
const ROOT_MARKER_CONTENT: &str = "d9 Flow phase 4A guarded crash fixture only";
const READY_FILE: &str = "host-ready.json";
const WORKER_HEARTBEAT: &str = "worker-heartbeat";
const GRANDCHILD_HEARTBEAT: &str = "grandchild-heartbeat";
const WAIT_LIMIT: Duration = Duration::from_secs(15);
const FIXTURE_LIMIT: Duration = Duration::from_secs(25);
const POLL_INTERVAL: Duration = Duration::from_millis(25);

/**
 * Retains only generated fixture evidence when a crash-cleanup assertion fails.
 */
struct FixtureRoot(Option<tempfile::TempDir>);
impl FixtureRoot {
    fn path(&self) -> &Path {
        self.0.as_ref().unwrap().path()
    }
}
impl Drop for FixtureRoot {
    fn drop(&mut self) {
        if thread::panicking()
            && let Some(directory) = self.0.take()
        {
            eprintln!(
                "Retained guarded crash fixture: {}",
                directory.keep().display()
            );
        }
    }
}

/**
 * Owns the host process directly so every exit path cleans it without signalling a numeric saved PID.
 */
struct OwnedHost(Child);
impl Drop for OwnedHost {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/**
 * Restricts every ignored entrypoint to a disposable, explicitly marked system temporary directory.
 */
fn guarded_root() -> PathBuf {
    let root = PathBuf::from(std::env::var_os(ROOT_ENV).expect("guarded fixture root required"));
    assert!(root.is_absolute());
    let root = fs::canonicalize(root).unwrap();
    let temporary = fs::canonicalize(std::env::temp_dir()).unwrap();
    assert!(
        root.starts_with(temporary),
        "crash fixtures are restricted to system temporary storage"
    );
    assert_eq!(
        fs::read_to_string(root.join(ROOT_MARKER)).unwrap(),
        ROOT_MARKER_CONTENT
    );
    root
}

/**
 * Requires the server-created attempt marker before any worker writes or descendants are launched.
 */
fn guarded_attempt() -> PathBuf {
    let root = guarded_root();
    let folder = fs::canonicalize(std::env::current_dir().unwrap()).unwrap();
    assert!(folder.starts_with(root.join("data/executions")));
    assert!(folder.join(".d9-simulation").is_file());
    folder
}

/**
 * Starts a bounded ignored test entrypoint directly, preserving argument boundaries without a shell.
 */
fn fixture_command(name: &str) -> Command {
    let mut command = Command::new(std::env::current_exe().unwrap());
    command.args([
        "--ignored",
        "--exact",
        name,
        "--nocapture",
        "--test-threads=1",
    ]);
    command
}

/**
 * Records real writes from a live fixture and bounds its lifetime if the containing test fails.
 */
fn heartbeat(folder: &Path, filename: &str) {
    let deadline = Instant::now() + FIXTURE_LIMIT;
    let mut count = 0u64;
    while Instant::now() < deadline {
        fs::write(folder.join(filename), count.to_string()).unwrap();
        count += 1;
        thread::sleep(POLL_INTERVAL);
    }
}

/**
 * Acts as the server process owning the supervisor's non-inheritable kill-on-close job handle.
 */
#[test]
#[ignore = "only invoked by the guarded crash cleanup integration test"]
fn crash_host() {
    let root = guarded_root();
    fs::write(root.join("host-progress.txt"), "host entered").unwrap();
    let project = root.join("project");
    let store = Arc::new(
        Store::open_with_repository_root(&root.join("data"), Some(project.clone())).unwrap(),
    );
    let input: RunInput = serde_json::from_value(json!({"source":"Manual","ticket":"CRASH-FIXTURE","mode":"AnalyzeOnly",
        "projectRoot":project.to_string_lossy(),"ticketText":"Generated crash containment fixture"})).unwrap();
    let run = store.create_run(input).unwrap();
    let key = run["ticketKey"].as_str().unwrap();
    let runner = RunnerSupervisor::fixture(
        store,
        std::env::current_exe().unwrap(),
        vec![
            "--ignored".into(),
            "--exact".into(),
            "crash_worker".into(),
            "--nocapture".into(),
            "--test-threads=1".into(),
        ],
    );
    fs::write(root.join("host-progress.txt"), "starting owned worker").unwrap();
    let accepted = runner
        .start(
            key,
            StartRequest {
                action: "analyze".into(),
                dry_run: true,
                confirm_code_changes: false,
                expected_updated_at: run["updatedAt"].as_str().unwrap().into(),
                request_id: "guarded-host-crash".into(),
            },
        )
        .unwrap();
    let folder = root
        .join("data/executions")
        .join(key)
        .join(accepted["executionId"].as_str().unwrap())
        .join("squad/runs")
        .join(key);
    fs::write(
        root.join("host-progress.txt"),
        serde_json::to_vec(&json!({"executionId":accepted["executionId"],"state":accepted["state"],"ticketKey":accepted["ticketKey"]})).unwrap(),
    )
    .unwrap();
    let deadline = Instant::now() + WAIT_LIMIT;
    while !folder.join(WORKER_HEARTBEAT).is_file() || !folder.join(GRANDCHILD_HEARTBEAT).is_file() {
        assert!(
            Instant::now() < deadline,
            "owned worker and descendant did not both start"
        );
        thread::sleep(POLL_INTERVAL);
    }
    fs::write(
        root.join("host-ready.tmp"),
        serde_json::to_vec(&json!({"folder":folder})).unwrap(),
    )
    .unwrap();
    fs::rename(root.join("host-ready.tmp"), root.join(READY_FILE)).unwrap();
    thread::sleep(FIXTURE_LIMIT);
    drop(runner);
}

/**
 * Creates a descendant immediately, then independently writes until its owning job is destroyed.
 */
#[test]
#[ignore = "only invoked inside an owned simulation attempt"]
fn crash_worker() {
    let folder = guarded_attempt();
    let mut descendant = fixture_command("crash_grandchild")
        .current_dir(&folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    heartbeat(&folder, WORKER_HEARTBEAT);
    let _ = descendant.kill();
    let _ = descendant.wait();
}

/**
 * Demonstrates containment of a separate descendant which does not retain redirected output pipes.
 */
#[test]
#[ignore = "only invoked by the guarded owned worker"]
fn crash_grandchild() {
    heartbeat(&guarded_attempt(), GRANDCHILD_HEARTBEAT);
}

/**
 * Proves server death closes its job and stops both generations without cancellation or PID lookup.
 */
#[test]
fn forced_host_exit_stops_worker_and_grandchild() {
    let root = FixtureRoot(Some(tempfile::tempdir().unwrap()));
    fs::write(root.path().join(ROOT_MARKER), ROOT_MARKER_CONTENT).unwrap();
    fs::create_dir(root.path().join("project")).unwrap();
    let output = File::create(root.path().join("host-stdout.log")).unwrap();
    let errors = File::create(root.path().join("host-stderr.log")).unwrap();
    let child = fixture_command("crash_host")
        .env(ROOT_ENV, root.path())
        .current_dir(root.path())
        .stdin(Stdio::null())
        .stdout(output)
        .stderr(errors)
        .spawn()
        .unwrap();
    let mut host = OwnedHost(child);
    let deadline = Instant::now() + WAIT_LIMIT;
    let ready = root.path().join(READY_FILE);
    while !ready.is_file() {
        if let Some(status) = host.0.try_wait().unwrap() {
            panic!(
                "fixture host exited {status}: {}",
                fs::read_to_string(root.path().join("host-stderr.log")).unwrap_or_default()
            );
        }
        assert!(
            Instant::now() < deadline,
            "fixture host did not become ready: progress={} stdout={} stderr={}",
            fs::read_to_string(root.path().join("host-progress.txt")).unwrap_or_default(),
            fs::read_to_string(root.path().join("host-stdout.log")).unwrap_or_default(),
            fs::read_to_string(root.path().join("host-stderr.log")).unwrap_or_default()
        );
        thread::sleep(POLL_INTERVAL);
    }
    let info: Value = serde_json::from_slice(&fs::read(ready).unwrap()).unwrap();
    let folder = fs::canonicalize(info["folder"].as_str().unwrap()).unwrap();
    assert!(folder.starts_with(fs::canonicalize(root.path()).unwrap()));
    let before = fs::read(folder.join(WORKER_HEARTBEAT)).unwrap();
    thread::sleep(POLL_INTERVAL * 4);
    assert_ne!(
        fs::read(folder.join(WORKER_HEARTBEAT)).unwrap(),
        before,
        "worker must be active before killing its host"
    );
    // Kill uses the Child handle owned by this test, never a PID loaded from execution metadata.
    host.0.kill().unwrap();
    host.0.wait().unwrap();
    thread::sleep(POLL_INTERVAL * 8);
    let worker_stopped = fs::read(folder.join(WORKER_HEARTBEAT)).unwrap();
    let descendant_stopped = fs::read(folder.join(GRANDCHILD_HEARTBEAT)).unwrap();
    thread::sleep(POLL_INTERVAL * 8);
    assert_eq!(
        fs::read(folder.join(WORKER_HEARTBEAT)).unwrap(),
        worker_stopped,
        "worker survived its host's job handle closing"
    );
    assert_eq!(
        fs::read(folder.join(GRANDCHILD_HEARTBEAT)).unwrap(),
        descendant_stopped,
        "grandchild survived its host's job handle closing"
    );
}
