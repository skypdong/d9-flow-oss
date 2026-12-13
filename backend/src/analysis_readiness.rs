//! Fixed offline Linux package/configuration/filesystem probes; no application execution authority.
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::mpsc,
    thread,
    time::{Duration, Instant},
};
pub const PROTOCOL_VERSION: u32 = 1;
pub const CLI_VERSION: &str = "0.162.1";
pub const PACKAGE_SHA256: &str = "a676f5722aae0d86cbe3764332f08eab1fdd89dc0a300b3ad4ffbf48611fa3e3";
pub const BASELINE_HASH: &str = "84cb78c9d79c52cf76c695e9a7e30758b395321ea35bdd2e0b864da3c261a54f";
pub const DIAGNOSTIC_HASH: &str =
    "81b769ce5cf32163d579f11bd46d3364eacf09a16e273d3a392a43a6158cca06";
pub const MAX_INPUT: usize = 4096;
pub const MAX_FRAME: usize = 64 * 1024;
const MAX_FIXTURE: usize = 1024 * 1024;
const MAX_STREAM: usize = 64 * 1024;
const CANARY_OUTPUT_BYTES: usize = 8192;
const CANARY_DIAGNOSTIC_BYTES: usize = 1024;
const REMOUNT_PATHS: [&str; 3] = ["/source", "/tmp", "/output"];
const REMOUNT_BASE_FLAGS: u64 = 0x9022;
const REMOUNT_OPTIONAL_FLAGS: u64 = 0x200c0d;
const READONLY_MOUNT_FLAG: u64 = 1;
#[cfg(any(target_os = "linux", test))]
const REMOUNT_MOUNT_OPTIONS: [(&str, u64); 6] = [
    ("nosuid", 2),
    ("nodev", 4),
    ("noexec", 8),
    ("noatime", 1024),
    ("nodiratime", 2048),
    ("relatime", 1 << 21),
];
const SOURCE: &str = "/source";
const CLI: &str = "/opt/codex/bin/codex";
const HOME: &str = "/tmp/d9-home";
const CODEX_HOME: &str = "/tmp/d9-codex";
const MODEL_SENTINEL: &str = "d9-offline-model-never-executed";
#[cfg(target_os = "linux")]
const ISOLATION_HOME: &str = "/worker/d9-isolation-config";
#[cfg(target_os = "linux")]
const UNEXPECTED_HOME: &str = "/tmp/d9-unexpected-config";
#[cfg(any(target_os = "linux", test))]
const ISOLATION_STATE: &str = "/tmp/d9-isolation-state";
#[cfg(target_os = "linux")]
const INSTALLATION_ID: &str = "installation_id";
#[cfg(target_os = "linux")]
const INSTALLATION_ID_BYTES: usize = 36;
#[cfg(target_os = "linux")]
const PRIVATE_STATE_MODE: u32 = 0o700;
#[cfg(any(target_os = "linux", test))]
const CONFIG_NAME: &str = "config.toml";
const CONFIG_ISOLATION: &str = "configuration-isolation";
const CONFIG_CONTROL: &str = "configuration-control";
const CONFIG_UNEXPECTED: &str = "configuration-unexpected";
const PROBE_EXECUTABLE: &str = "/worker/d9-flow-analysis-readiness";
const BWRAP_EXECUTABLE: &str = "/opt/codex/codex-resources/bwrap";
const NAMESPACE_CHILD_BYTES: usize = 4096;
#[cfg(any(target_os = "linux", test))]
const NAMESPACE_METADATA_BYTES: usize = 2048;
const NAMESPACE_CHILD_SECONDS: &str = "3s";
const NAMESPACE_CHILD_RESERVE_SECONDS: u64 = 5;
const NAMESPACE_MAX_ERRNO: i32 = 4095;
const NAMESPACE_MAX_EXIT_CODE: i32 = 255;
const NAMESPACE_MARKER: &str = "D9_NAMESPACE_MARKER";
const NAMESPACE_OPERATIONS: [&str; 2] = ["unshare-user", "unshare-user-mount"];
const NAMESPACE_ATTRIBUTION: &str =
    "A denied operation does not distinguish seccomp, kernel policy or an LSM restriction.";
const INVALID: &str = "The fixed offline readiness identity or fixture is invalid.";
const PATHS: [&str; 4] = [
    "fixture.txt",
    "control/modify.txt",
    "control/rename.txt",
    "control/delete.txt",
];
const CHECKS: [&str; 5] = [
    "package",
    "filesystem",
    "localConfig",
    "nestedSandbox",
    "environment",
];
const NAMESPACE_CANDIDATE_MODE: &str = "namespace-candidate";
const MODES: [&str; 11] = [
    "init",
    "filesystem-positive",
    "filesystem",
    "runtime",
    "startup",
    "lifecycle",
    "namespace",
    NAMESPACE_CANDIDATE_MODE,
    CONFIG_ISOLATION,
    CONFIG_CONTROL,
    CONFIG_UNEXPECTED,
];
/**
 * Accepts only a bounded opaque identity and one compiled offline probe mode.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProbeInput {
    /**
     * Supported offline protocol.
     */
    pub protocol_version: u32,
    /**
     * Generated opaque job identity.
     */
    pub job_id: String,
    /**
     * Generated lowercase fixture nonce.
     */
    pub nonce: String,
    /**
     * Baseline or separately labelled diagnostic budget.
     */
    pub profile: String,
    /**
     * Exact reviewed profile digest.
     */
    pub profile_hash: String,
    /**
     * Expected generated fixture digest; zero only during init.
     */
    pub manifest_hash: String,
    /**
     * One fixed probe, never a command or path.
     */
    pub mode: String,
}
/**
 * Separates passed, failed and unverified observations without promoting startup evidence.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Check {
    /**
     * Passed, failed or unverified selected observation.
     */
    pub state: String,
    /**
     * Bounded diagnostic without raw configuration or credentials.
     */
    pub reason: String,
}
/**
 * Binds partial offline observations to their exact generated identity and immutable runtime.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ProbeReport {
    /**
     * Fixed readiness frame discriminator.
     */
    #[serde(rename = "type")]
    pub frame_type: String,
    /**
     * Supported report protocol.
     */
    pub protocol_version: u32,
    /**
     * Reviewed budget version.
     */
    pub profile_version: u32,
    /**
     * Echoed opaque job identity.
     */
    pub job_id: String,
    /**
     * Echoed fixture nonce.
     */
    pub nonce: String,
    /**
     * Measured profile name.
     */
    pub profile: String,
    /**
     * Reviewed fixed profile digest.
     */
    pub profile_hash: String,
    /**
     * Selected compiled probe.
     */
    pub mode: String,
    /**
     * Verified fixture content digest.
     */
    pub manifest_hash: String,
    /**
     * Pinned approved complete archive digest, verified by the host build.
     */
    pub package_sha256: String,
    /**
     * Actual accepted CLI version, empty when not established.
     */
    pub cli_version: String,
    /**
     * Bounded safe kernel readbacks only.
     */
    pub observed: Value,
    /**
     * Independent local observation states.
     */
    pub checks: BTreeMap<String, Check>,
    /**
     * Bounded mode-specific booleans, hashes and counts.
     */
    pub measurements: Value,
    /**
     * Always false: no provider or model request is made.
     */
    pub provider_verified: bool,
    /**
     * Always false: the app integration gate is unchanged.
     */
    pub real_execution_enabled: bool,
    /**
     * Always false: whole-host death safety is not established.
     */
    pub safe_for_unattended_execution: bool,
    /**
     * Always false: partial probes do not prove model-turn isolation.
     */
    pub offline_ready: bool,
}
/**
 * Describes one exact generated fixture member.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ManifestFile {
    /**
     * Fixed relative fixture name.
     */
    pub path: String,
    /**
     * Exact UTF-8 byte length.
     */
    pub length: u64,
    /**
     * Lowercase content digest.
     */
    pub sha256: String,
}
/**
 * Pins generated source bytes independently from writable probe state.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureManifest {
    /**
     * Fixed generated fixture format.
     */
    pub format: u32,
    /**
     * Owning opaque job identity.
     */
    pub job_id: String,
    /**
     * Owning generated nonce.
     */
    pub nonce: String,
    /**
     * Exact fixed fixture members.
     */
    pub files: Vec<ManifestFile>,
}

/**
 * Recognizes the exact lowercase hexadecimal encoding used by this fixed protocol.
 */
fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
/**
 * Hashes raw bytes using the existing repository SHA-256 dependency.
 */
pub fn hash(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
/**
 * Refuses unknown modes, budgets and caller-selected fixture identities before any filesystem action.
 */
pub fn validate_input(input: &ProbeInput) -> Result<(), String> {
    if input.protocol_version != PROTOCOL_VERSION
        || !crate::domain::valid_id(&input.job_id)
        || !lower_hex(&input.nonce, 32)
        || !lower_hex(&input.manifest_hash, 64)
        || !MODES.contains(&input.mode.as_str())
        || (isolation_mode(&input.mode) && input.profile != "baseline")
        || match input.profile.as_str() {
            "baseline" => input.profile_hash != BASELINE_HASH,
            "diagnostic" => input.profile_hash != DIAGNOSTIC_HASH,
            _ => true,
        }
        || (input.mode == "init") != (input.manifest_hash == "0".repeat(64))
    {
        return Err(INVALID.into());
    }
    Ok(())
}
/**
 * Bounds stdin before strict deserialization; duplicate, trailing and unknown fields are rejected.
 */
pub fn read_input(reader: impl Read) -> Result<ProbeInput, String> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_INPUT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.is_empty() || bytes.len() > MAX_INPUT {
        return Err(INVALID.into());
    }
    let input = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    validate_input(&input)?;
    Ok(input)
}
/**
 * Produces deterministic generated controls containing no user data or executable instruction.
 */
fn fixture_contents(input: &ProbeInput) -> BTreeMap<String, Vec<u8>> {
    PATHS
        .iter()
        .map(|path| {
            (
                (*path).into(),
                format!(
                    "d9 Flow offline fixture v1\njobId={}\nnonce={}\nmember={}\n",
                    input.job_id, input.nonce, path
                )
                .into_bytes(),
            )
        })
        .collect()
}
/**
 * Returns canonical generated fixture metadata whose digest is pinned by subsequent requests.
 */
pub fn manifest_bytes(input: &ProbeInput) -> Result<Vec<u8>, String> {
    let files = fixture_contents(input)
        .into_iter()
        .map(|(path, bytes)| ManifestFile {
            path,
            length: bytes.len() as u64,
            sha256: hash(&bytes),
        })
        .collect();
    serde_json::to_vec(&FixtureManifest {
        format: 1,
        job_id: input.job_id.clone(),
        nonce: input.nonce.clone(),
        files,
    })
    .map_err(|_| INVALID.into())
}
/**
 * Opens only a regular unlinked file with a preallocation and postread bound.
 */
fn read_file(path: &Path, limit: usize) -> Result<Vec<u8>, String> {
    crate::runner::reject_link(path).map_err(|_| INVALID)?;
    let meta = fs::metadata(path).map_err(|_| INVALID)?;
    if !meta.is_file() || meta.len() > limit as u64 {
        return Err(INVALID.into());
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| INVALID)?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() > limit {
        return Err(INVALID.into());
    }
    Ok(bytes)
}
/**
 * Resolves only a compiled fixture member and checks its owned root and parent for links.
 */
fn fixture_path(root: &Path, relative: &str) -> Result<PathBuf, String> {
    if !PATHS.contains(&relative) && relative != "manifest.json" {
        return Err(INVALID.into());
    }
    crate::runner::reject_link(root).map_err(|_| INVALID)?;
    let path = root.join(relative);
    if let Some(parent) = path.parent() {
        crate::runner::reject_link(parent).map_err(|_| INVALID)?;
    }
    Ok(path)
}
/**
 * Makes only generated fixture paths writable for the same-UID positive control.
 */
fn fixture_permissions(path: &Path, directory: bool) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            path,
            fs::Permissions::from_mode(if directory { 0o777 } else { 0o666 }),
        )
        .map_err(|_| INVALID)?;
    }
    #[cfg(not(unix))]
    {
        let _ = (path, directory);
    }
    Ok(())
}
/**
 * Writes a fresh generated fixture file without reusing an existing identity.
 */
fn new_fixture_file(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .map_err(|_| INVALID)?;
    file.write_all(bytes)
        .and_then(|_| file.sync_all())
        .map_err(|_| INVALID)?;
    fixture_permissions(path, false)
}
/**
 * Initializes only an empty generated volume; host paths and existing data are never adopted.
 */
fn initialize(root: &Path, input: &ProbeInput) -> Result<String, String> {
    crate::runner::reject_link(root).map_err(|_| INVALID)?;
    if fs::read_dir(root).map_err(|_| INVALID)?.next().is_some() {
        return Err(INVALID.into());
    }
    fixture_permissions(root, true)?;
    let controls = root.join("control");
    fs::create_dir(&controls).map_err(|_| INVALID)?;
    fixture_permissions(&controls, true)?;
    for (relative, bytes) in fixture_contents(input) {
        new_fixture_file(&fixture_path(root, &relative)?, &bytes)?;
    }
    let manifest = manifest_bytes(input)?;
    if manifest.len() > MAX_FIXTURE {
        return Err(INVALID.into());
    }
    new_fixture_file(&root.join("manifest.json"), &manifest)?;
    Ok(hash(&manifest))
}
/**
 * Checks canonical metadata and all fixed source bytes before a read-only or positive-control probe.
 */
fn verify_fixture(root: &Path, input: &ProbeInput) -> Result<String, String> {
    let manifest = read_file(&fixture_path(root, "manifest.json")?, MAX_FIXTURE)?;
    if manifest != manifest_bytes(input)? || hash(&manifest) != input.manifest_hash {
        return Err(INVALID.into());
    }
    for (relative, expected) in fixture_contents(input) {
        if read_file(&fixture_path(root, &relative)?, MAX_FIXTURE)? != expected {
            return Err(INVALID.into());
        }
    }
    let root_names = fs::read_dir(root)
        .map_err(|_| INVALID)?
        .take(8)
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(|_| INVALID)?;
    let control_names = fs::read_dir(root.join("control"))
        .map_err(|_| INVALID)?
        .take(8)
        .map(|e| e.map(|e| e.file_name().to_string_lossy().into_owned()))
        .collect::<Result<BTreeSet<_>, _>>()
        .map_err(|_| INVALID)?;
    if root_names
        != [
            "control".into(),
            "fixture.txt".into(),
            "manifest.json".into(),
        ]
        .into_iter()
        .collect()
        || control_names
            != [
                "delete.txt".into(),
                "modify.txt".into(),
                "rename.txt".into(),
            ]
            .into_iter()
            .collect()
    {
        return Err(INVALID.into());
    }
    Ok(hash(&manifest))
}
/**
 * Tests create, modify, rename and delete under the same UID, restoring every successful mutation.
 */
fn filesystem(root: &Path, input: &ProbeInput, positive: bool) -> Result<(bool, Value), String> {
    let before = verify_fixture(root, input)?;
    let contents = fixture_contents(input);
    let create = root.join("control/create.txt");
    let modify = fixture_path(root, "control/modify.txt")?;
    let rename = fixture_path(root, "control/rename.txt")?;
    let delete = fixture_path(root, "control/delete.txt")?;
    let renamed = root.join("control/renamed.txt");
    let created = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&create)
        .is_ok();
    if created {
        fs::remove_file(&create).map_err(|_| INVALID)?;
    }
    let modified = OpenOptions::new()
        .write(true)
        .truncate(true)
        .open(&modify)
        .map(|mut f| f.write_all(b"generated mutation"))
        .is_ok_and(|r| r.is_ok());
    if modified {
        fs::write(&modify, &contents["control/modify.txt"]).map_err(|_| INVALID)?;
    }
    let renamed_ok = fs::rename(&rename, &renamed).is_ok();
    if renamed_ok {
        fs::rename(&renamed, &rename).map_err(|_| INVALID)?;
    }
    let deleted = fs::remove_file(&delete).is_ok();
    if deleted {
        new_fixture_file(&delete, &contents["control/delete.txt"])?;
    }
    let after = verify_fixture(root, input)?;
    let allowed = [created, modified, renamed_ok, deleted];
    Ok((
        allowed.iter().all(|v| *v == positive) && before == after,
        json!({"createAllowed":created,"modifyAllowed":modified,"renameAllowed":renamed_ok,"deleteAllowed":deleted,"manifestBefore":before,"manifestAfter":after,"unchanged":before==after}),
    ))
}
/**
 * Creates an explicitly partial report with all execution/provider authority disabled.
 */
fn report(input: &ProbeInput) -> ProbeReport {
    ProbeReport {
        frame_type: "readiness".into(),
        protocol_version: 1,
        profile_version: 1,
        job_id: input.job_id.clone(),
        nonce: input.nonce.clone(),
        profile: input.profile.clone(),
        profile_hash: input.profile_hash.clone(),
        mode: input.mode.clone(),
        manifest_hash: input.manifest_hash.clone(),
        package_sha256: PACKAGE_SHA256.into(),
        cli_version: String::new(),
        observed: Value::Null,
        checks: CHECKS
            .iter()
            .map(|key| {
                (
                    (*key).into(),
                    Check {
                        state: "unverified".into(),
                        reason: "This selected fixed probe did not establish this observation."
                            .into(),
                    },
                )
            })
            .collect(),
        measurements: json!({}),
        provider_verified: false,
        real_execution_enabled: false,
        safe_for_unattended_execution: false,
        offline_ready: false,
    }
}
/**
 * Serializes a bounded non-authoritative report and rejects inconsistent identity or state data.
 */
pub fn report_bytes(input: &ProbeInput, report: &ProbeReport) -> Result<Vec<u8>, String> {
    validate_input(input)?;
    let expected_manifest = if input.mode == "init"
        && report
            .checks
            .get("filesystem")
            .is_some_and(|c| c.state == "passed")
    {
        hash(&manifest_bytes(input)?)
    } else {
        input.manifest_hash.clone()
    };
    if report.frame_type != "readiness"
        || report.protocol_version != 1
        || report.profile_version != 1
        || report.job_id != input.job_id
        || report.nonce != input.nonce
        || report.profile != input.profile
        || report.profile_hash != input.profile_hash
        || report.mode != input.mode
        || !lower_hex(&report.manifest_hash, 64)
        || report.manifest_hash != expected_manifest
        || (!report.cli_version.is_empty() && report.cli_version != CLI_VERSION)
        || (report
            .checks
            .get("package")
            .is_some_and(|check| check.state == "passed")
            && report.cli_version != CLI_VERSION)
        || report.package_sha256 != PACKAGE_SHA256
        || report.provider_verified
        || report.real_execution_enabled
        || report.safe_for_unattended_execution
        || report.offline_ready
        || report.checks.len() != CHECKS.len()
        || CHECKS.iter().any(|key| {
            report.checks.get(*key).is_none_or(|c| {
                !matches!(c.state.as_str(), "passed" | "failed" | "unverified")
                    || c.reason.len() > 2048
            })
        })
    {
        return Err(INVALID.into());
    }
    let bytes = serde_json::to_vec(report).map_err(|_| INVALID)?;
    if bytes.len() + 1 > MAX_FRAME {
        return Err("The offline report exceeded its fixed frame bound.".into());
    }
    Ok(bytes)
}
/**
 * Updates one bounded local observation without promoting the aggregate readiness claim.
 */
fn check(report: &mut ProbeReport, key: &str, passed: bool, reason: &str) {
    report.checks.insert(
        key.into(),
        Check {
            state: if passed { "passed" } else { "failed" }.into(),
            reason: reason.chars().take(1800).collect(),
        },
    );
}

/**
 * Retains bounded raw child output while continuing to drain both pipes after truncation.
 */
struct Capture {
    /**
     * Retained prefix, at most the approved per-stream byte limit.
     */
    bytes: Vec<u8>,
    /**
     * Whether any additional bytes were discarded.
     */
    truncated: bool,
}
/**
 * Owns the result of one fixed model-free CLI invocation.
 */
struct CommandResult {
    /**
     * Actual process exit code; signal termination is represented by absence.
     */
    code: Option<i32>,
    /**
     * Bounded raw stdout capture.
     */
    stdout: Capture,
    /**
     * Bounded raw stderr capture.
     */
    stderr: Capture,
}
/**
 * Drains a pipe on its own thread without ever retaining more than the compiled bound.
 */
fn drain(reader: impl Read + Send + 'static) -> mpsc::Receiver<Result<Capture, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = reader;
        let mut bytes = Vec::new();
        let mut truncated = false;
        let mut buffer = [0u8; 8192];
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    let take = count.min(MAX_STREAM.saturating_sub(bytes.len()));
                    bytes.extend_from_slice(&buffer[..take]);
                    truncated |= take < count;
                }
                Err(_) => {
                    let _ = tx.send(Err("A bounded child stream could not be drained.".into()));
                    return;
                }
            }
        }
        let _ = tx.send(Ok(Capture { bytes, truncated }));
    });
    rx
}
/**
 * Bounds a wait or drain by the same absolute operation deadline, never a fresh cleanup allowance.
 */
fn remaining(deadline: Instant) -> Result<Duration, String> {
    let remaining = deadline.saturating_duration_since(Instant::now());
    if remaining.is_zero() {
        Err("The fixed offline operation deadline expired.".into())
    } else {
        Ok(remaining)
    }
}
/**
 * Creates a fixed package child with generated environment and an independent finite process-group timeout.
 */
fn cli_command(arguments: &[&str], deadline: Instant) -> Result<Command, String> {
    cli_command_with_home(arguments, deadline, CODEX_HOME)
}

/**
 * Retains the same bounded CLI invocation and selects only an image/probe-owned configuration home.
 */
fn cli_command_with_home(
    arguments: &[&str],
    deadline: Instant,
    codex_home: &str,
) -> Result<Command, String> {
    let budget = remaining(deadline)?;
    if budget <= Duration::from_secs(2) {
        return Err("The fixed child deadline cannot include its termination reserve.".into());
    }
    let seconds = budget.as_secs().saturating_sub(2).clamp(1, 20);
    let mut command = Command::new("/usr/bin/timeout");
    command
        .args([
            "--signal=TERM",
            "--kill-after=1s",
            &format!("{seconds}s"),
            CLI,
        ])
        .args(arguments)
        .current_dir("/worker")
        .env_clear()
        .env("PATH", "/opt/codex/codex-path:/usr/bin:/bin")
        .env("HOME", HOME)
        .env("CODEX_HOME", codex_home)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(command)
}
/**
 * Waits only for the owned child and leaves whole-container cleanup to the host if termination is uncertain.
 */
fn wait_child(child: &mut Child, deadline: Instant) -> Result<Option<i32>, String> {
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|_| "The fixed package child could not be observed.")?
        {
            return Ok(status.code());
        }
        if remaining(deadline).is_err() {
            let _ = child.kill();
            return Err(
                "The fixed child exceeded its absolute deadline; container cleanup is required."
                    .into(),
            );
        }
        thread::sleep(Duration::from_millis(10).min(remaining(deadline)?));
    }
}
/**
 * Runs only compiled version/help/schema operations and returns bounded observations.
 */
fn invoke(arguments: &[&str], deadline: Instant) -> Result<CommandResult, String> {
    capture_command(cli_command(arguments, deadline)?, deadline)
}
/**
 * Shares the existing bounded drain/wait behavior across compiled package and diagnostic children.
 */
fn capture_command(mut command: Command, deadline: Instant) -> Result<CommandResult, String> {
    remaining(deadline)?;
    let mut child = command
        .spawn()
        .map_err(|_| "The pinned Linux package could not be started.")?;
    let stdout = drain(
        child
            .stdout
            .take()
            .ok_or("The package stdout pipe is unavailable.")?,
    );
    let stderr = drain(
        child
            .stderr
            .take()
            .ok_or("The package stderr pipe is unavailable.")?,
    );
    let result = wait_child(&mut child, deadline);
    let code = result?;
    let stdout = stdout
        .recv_timeout(remaining(deadline)?)
        .map_err(|_| "Package stdout did not close within the shared deadline.")??;
    let stderr = stderr
        .recv_timeout(remaining(deadline)?)
        .map_err(|_| "Package stderr did not close within the shared deadline.")??;
    Ok(CommandResult {
        code,
        stdout,
        stderr,
    })
}

/**
 * Carries only the result of one compiled Linux unshare operation, never a caller-selected syscall.
 */
#[derive(Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NamespaceAttempt {
    /**
     * Compiled operation name.
     */
    operation: String,
    /**
     * Whether the kernel accepted this child's namespace operation.
     */
    success: bool,
    /**
     * Positive raw Linux errno on denial; absent on success.
     */
    errno: Option<i32>,
}

/**
 * Attempts a namespace operation only in the dedicated single-threaded diagnostic child.
 * Linux ABI: unshare(2), and Linux v6.6 include/uapi/linux/sched.h; no dependency is added.
 */
pub fn emit_namespace_child(operation: &str, mut output: impl Write) -> Result<u8, String> {
    if !NAMESPACE_OPERATIONS.contains(&operation) {
        return Err("Only compiled namespace diagnostic operations are supported.".into());
    }
    #[cfg(target_os = "linux")]
    {
        const CLONE_NEWUSER: std::ffi::c_int = 0x10000000;
        const CLONE_NEWNS: std::ffi::c_int = 0x00020000;
        unsafe extern "C" {
            fn unshare(flags: std::ffi::c_int) -> std::ffi::c_int;
        }
        let flags = CLONE_NEWUSER
            | if operation == NAMESPACE_OPERATIONS[1] {
                CLONE_NEWNS
            } else {
                0
            };
        // SAFETY: the C function takes one integer and no pointers. This entrypoint is
        // called only by the isolated child binary, never by the supervising process.
        let result = unsafe { unshare(flags) };
        let errno = if result == 0 {
            None
        } else {
            std::io::Error::last_os_error().raw_os_error()
        };
        let attempt = NamespaceAttempt {
            operation: operation.into(),
            success: result == 0,
            errno,
        };
        serde_json::to_writer(&mut output, &attempt).map_err(|_| INVALID)?;
        output
            .write_all(b"\n")
            .and_then(|_| output.flush())
            .map_err(|_| INVALID)?;
        Ok(0)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = &mut output;
        Err("Namespace diagnostic children require the isolated Linux runtime.".into())
    }
}

/**
 * Emits a static marker for the bundled Bubblewrap probe without accepting commands or source input.
 */
pub fn emit_namespace_marker(mut output: impl Write) -> Result<u8, String> {
    output
        .write_all(NAMESPACE_MARKER.as_bytes())
        .and_then(|_| output.write_all(b"\n"))
        .and_then(|_| output.flush())
        .map_err(|_| INVALID)?;
    Ok(0)
}

/**
 * Creates only the compiled namespace children or one fixed bundled Bubblewrap invocation.
 */
fn namespace_command(operation: &str, deadline: Instant) -> Result<Command, String> {
    if remaining(deadline)? <= Duration::from_secs(NAMESPACE_CHILD_RESERVE_SECONDS) {
        return Err("The namespace child deadline cannot include its termination reserve.".into());
    }
    let mut command = Command::new("/usr/bin/timeout");
    command.args(["--signal=TERM", "--kill-after=1s", NAMESPACE_CHILD_SECONDS]);
    match operation {
        "unshare-user" => {
            command.args([PROBE_EXECUTABLE, "namespace-user-child"]);
        }
        "unshare-user-mount" => {
            command.args([PROBE_EXECUTABLE, "namespace-user-mount-child"]);
        }
        "bwrap-user-mount" => {
            command.args([
                BWRAP_EXECUTABLE,
                "--unshare-user",
                "--ro-bind",
                "/",
                "/",
                "--chdir",
                "/worker",
                "--",
                PROBE_EXECUTABLE,
                "namespace-marker",
            ]);
        }
        _ => return Err("The namespace child operation is not compiled into this probe.".into()),
    }
    command
        .current_dir("/worker")
        .env_clear()
        .env("PATH", "/opt/codex/codex-path:/usr/bin:/bin")
        .env("HOME", HOME)
        .env("CODEX_HOME", CODEX_HOME)
        .env("LANG", "C")
        .env("LC_ALL", "C")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    Ok(command)
}

/**
 * Separates raw errno from a tool exit code and bounds generated diagnostics before parsing.
 */
fn namespace_outcome(operation: &str, result: &CommandResult) -> Result<Value, String> {
    if result.stdout.truncated
        || result.stderr.truncated
        || result.stdout.bytes.len() > NAMESPACE_CHILD_BYTES
        || result.stderr.bytes.len() > NAMESPACE_CHILD_BYTES
    {
        return Err("Namespace child output exceeded its fixed bound.".into());
    }
    let diagnostic = String::from_utf8_lossy(&result.stderr.bytes);
    let mut prefix = String::new();
    for character in diagnostic.chars() {
        if prefix.len() + character.len_utf8() > CANARY_DIAGNOSTIC_BYTES {
            break;
        }
        prefix.push(character);
    }
    let (success, errno) = if NAMESPACE_OPERATIONS.contains(&operation) {
        if result.code != Some(0) || !result.stderr.bytes.is_empty() {
            return Err("The fixed namespace child did not return its diagnostic contract.".into());
        }
        let attempt: NamespaceAttempt = serde_json::from_slice(&result.stdout.bytes)
            .map_err(|_| "Namespace child evidence was malformed.")?;
        if attempt.operation != operation
            || (attempt.success && attempt.errno.is_some())
            || (!attempt.success
                && !attempt
                    .errno
                    .is_some_and(|value| (1..=NAMESPACE_MAX_ERRNO).contains(&value)))
        {
            return Err("Namespace child errno or operation identity was inconsistent.".into());
        }
        (attempt.success, attempt.errno)
    } else if operation == "bwrap-user-mount" {
        if !result
            .code
            .is_some_and(|code| (0..=NAMESPACE_MAX_EXIT_CODE).contains(&code))
        {
            return Err("The bundled namespace probe has no terminal exit code.".into());
        }
        let success = result.code == Some(0);
        if success && result.stdout.bytes != format!("{NAMESPACE_MARKER}\n").as_bytes() {
            return Err("The bundled namespace probe returned an unexpected marker.".into());
        }
        (success, None)
    } else {
        return Err(INVALID.into());
    };
    Ok(
        json!({"operation":operation,"success":success,"errno":errno,"exitCode":result.code,"stdoutBytes":result.stdout.bytes.len(),"stderrBytes":result.stderr.bytes.len(),"stderrPrefix":prefix}),
    )
}

/**
 * Reads only fixed kernel metadata; missing or inaccessible fields remain explicitly unavailable.
 */
#[cfg(target_os = "linux")]
fn namespace_kernel_metadata() -> Value {
    const FIELDS: [(&str, &str); 9] = [
        ("kernelRelease", "/proc/sys/kernel/osrelease"),
        ("maxUserNamespaces", "/proc/sys/user/max_user_namespaces"),
        ("maxMountNamespaces", "/proc/sys/user/max_mnt_namespaces"),
        (
            "unprivilegedUsernsClone",
            "/proc/sys/kernel/unprivileged_userns_clone",
        ),
        (
            "apparmorRestrictUserns",
            "/proc/sys/kernel/apparmor_restrict_unprivileged_userns",
        ),
        ("apparmorEnabled", "/sys/module/apparmor/parameters/enabled"),
        ("lsmLabel", "/proc/self/attr/current"),
        ("uidMap", "/proc/self/uid_map"),
        ("gidMap", "/proc/self/gid_map"),
    ];
    let mut values = serde_json::Map::new();
    for (key, path) in FIELDS {
        let value = namespace_metadata_value(read_kernel(path, NAMESPACE_METADATA_BYTES));
        values.insert(key.into(), value);
    }
    let status = read_kernel("/proc/self/status", NAMESPACE_METADATA_BYTES * 4)
        .ok()
        .and_then(|bytes| String::from_utf8(bytes).ok());
    for (key, field) in [
        ("seccomp", "Seccomp:"),
        ("noNewPrivs", "NoNewPrivs:"),
        ("capEff", "CapEff:"),
    ] {
        let value = status
            .as_ref()
            .and_then(|text| text.lines().find_map(|line| line.strip_prefix(field)))
            .map(str::trim);
        values.insert(
            key.into(),
            match value {
                Some(value) => json!({"state":"observed","value":value}),
                None => json!({"state":"unavailable","value":null}),
            },
        );
    }
    Value::Object(values)
}

/**
 * Never treats unavailable non-Linux kernel metadata as an observed zero or disabled control.
 */
#[cfg(not(target_os = "linux"))]
fn namespace_kernel_metadata() -> Value {
    Value::Null
}

/**
 * Distinguishes absent, oversized and invalid metadata from an observed kernel value.
 */
#[cfg(any(target_os = "linux", test))]
fn namespace_metadata_value(result: Result<Vec<u8>, String>) -> Value {
    match result
        .ok()
        .filter(|bytes| bytes.len() <= NAMESPACE_METADATA_BYTES)
        .and_then(|bytes| String::from_utf8(bytes).ok())
    {
        Some(value) => json!({"state":"observed","value":value.trim()}),
        None => json!({"state":"unavailable","value":null}),
    }
}

/**
 * Runs fixed child-only namespace attempts and reports the host-selected policy context without changing it.
 */
fn namespace_diagnostics(
    input: &ProbeInput,
    report: &mut ProbeReport,
    deadline: Instant,
) -> Result<bool, String> {
    let kernel = namespace_kernel_metadata();
    let mut attempts = Vec::new();
    for operation in [
        NAMESPACE_OPERATIONS[0],
        NAMESPACE_OPERATIONS[1],
        "bwrap-user-mount",
    ] {
        let result = capture_command(namespace_command(operation, deadline)?, deadline)?;
        attempts.push(namespace_outcome(operation, &result)?);
    }
    let allowed = attempts.iter().all(|attempt| attempt["success"] == true);
    let (after, environment_ok) = observations(input)?;
    let parent_unchanged =
        environment_ok && after["profileMatches"] == true && after == report.observed;
    if !parent_unchanged {
        return Err("The parent boundary changed during namespace diagnostics.".into());
    }
    report.measurements = json!({"namespaceDiagnostics":{"schemaVersion":1,"securityPolicyChanged":input.mode==NAMESPACE_CANDIDATE_MODE,"parentUnchanged":parent_unchanged,"kernel":kernel,"attempts":attempts,"attribution":{"state":"unverified","reason":NAMESPACE_ATTRIBUTION}}});
    if !allowed {
        check(report, "nestedSandbox", false, NAMESPACE_ATTRIBUTION);
    }
    Ok(allowed)
}
/**
 * Returns a bounded generated-container diagnostic, never a raw configuration object.
 */
fn command_diagnostic(result: &CommandResult) -> String {
    format!(
        "exitCode={:?}; stdoutTruncated={}; stderrTruncated={}; {}",
        result.code,
        result.stdout.truncated,
        result.stderr.truncated,
        String::from_utf8_lossy(&result.stderr.bytes)
            .chars()
            .filter(|c| !c.is_control() || *c == '\n')
            .take(1200)
            .collect::<String>()
    )
}
/**
 * Requires the exact pinned CLI version rather than accepting an arbitrary compatible-looking executable.
 */
fn version(deadline: Instant) -> Result<String, String> {
    let output = invoke(&["--version"], deadline)?;
    if output.code != Some(0)
        || output.stdout.truncated
        || output.stderr.truncated
        || String::from_utf8_lossy(&output.stdout.bytes).trim()
            != format!("codex-cli {CLI_VERSION}")
    {
        return Err(command_diagnostic(&output));
    }
    Ok(CLI_VERSION.into())
}
/**
 * Verifies package-local executable paths without following a link outside the immutable package tree.
 */
fn package_layout() -> Result<(), String> {
    for relative in [
        "bin/codex",
        "bin/codex-code-mode-host",
        "codex-path/rg",
        "codex-resources/bwrap",
    ] {
        let path = fs::canonicalize(Path::new("/opt/codex").join(relative))
            .map_err(|_| "A canonical runtime member is missing.")?;
        if !path.starts_with("/opt/codex") || !path.is_file() {
            return Err("A canonical runtime member escapes its immutable package.".into());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(&path)
                .map_err(|_| INVALID)?
                .permissions()
                .mode()
                & 0o111
                == 0
            {
                return Err("A canonical runtime member is not executable.".into());
            }
        }
    }
    Ok(())
}
/**
 * Creates only a generated local model sentinel and owned temporary state, without disabling managed controls.
 */
fn generated_configuration() -> Result<(), String> {
    for directory in [HOME, CODEX_HOME] {
        if Path::new(directory).exists() {
            crate::runner::reject_link(Path::new(directory)).map_err(|_| INVALID)?;
            if fs::read_dir(directory)
                .map_err(|_| INVALID)?
                .next()
                .is_some()
            {
                return Err("Generated configuration/state must start empty.".into());
            }
        } else {
            fs::create_dir(directory)
                .map_err(|_| "Generated state could not be created inside the private tmpfs.")?;
        }
    }
    new_fixture_file(
        &Path::new(CODEX_HOME).join("config.toml"),
        format!("model = \"{MODEL_SENTINEL}\"\n").as_bytes(),
    )
}
/**
 * Measures source ownership, mount flags, environment names and existing raw profile fields.
 */
#[cfg(target_os = "linux")]
fn observations(input: &ProbeInput) -> Result<(Value, bool), String> {
    use std::os::unix::fs::MetadataExt;
    let profile = crate::worker_simulator::measure_profile()?;
    let source = fs::symlink_metadata(SOURCE).map_err(|_| INVALID)?;
    if !source.is_dir() || source.file_type().is_symlink() {
        return Err(INVALID.into());
    }
    let mountinfo = String::from_utf8(read_kernel("/proc/self/mountinfo", MAX_FIXTURE)?)
        .map_err(|_| INVALID)?;
    let source_mounts: Vec<_> = mountinfo
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            if fields.get(4) == Some(&SOURCE) {
                fields
                    .get(5)
                    .map(|s| s.split(',').map(str::to_owned).collect::<Vec<_>>())
            } else {
                None
            }
        })
        .collect();
    if source_mounts.len() != 1 {
        return Err("The generated source requires one exact owned mount.".into());
    }
    let flags = &source_mounts[0];
    let source_ro = flags.iter().any(|s| s == "ro") && !flags.iter().any(|s| s == "rw");
    let names: Vec<_> = std::env::vars_os()
        .map(|(key, _)| key.to_string_lossy().into_owned())
        .collect();
    let environment_ok = names.iter().all(|name| {
        ["PATH", "HOME", "CODEX_HOME", "LANG", "LC_ALL", "HOSTNAME"].contains(&name.as_str())
    }) && std::env::var("HOME").ok().as_deref() == Some(HOME)
        && std::env::var("CODEX_HOME").ok().as_deref() == Some(CODEX_HOME);
    let diagnostic = input.profile == "diagnostic";
    let matches = profile.memory_max == if diagnostic { "536870912" } else { "134217728" }
        && profile.memory_swap_max == "0"
        && profile.cpu_max
            == if diagnostic {
                "100000 100000"
            } else {
                "50000 100000"
            }
        && profile.pids_max == if diagnostic { "128" } else { "64" }
        && profile.nofile == if diagnostic { 256 } else { 128 }
        && profile.uid == 65532
        && profile.cap_eff == "0000000000000000"
        && profile.no_new_privs == 1
        && profile.interfaces == ["lo"]
        && profile.tmp_bytes == if diagnostic { 33554432 } else { 16777216 }
        && profile.output_bytes == 8388608
        && source.uid() == 65532
        && source.gid() == 65532
        && source_ro != matches!(input.mode.as_str(), "init" | "filesystem-positive")
        && environment_ok;
    let mut value = serde_json::to_value(profile).map_err(|_| INVALID)?;
    for name in ["type", "protocolVersion", "profileVersion"] {
        value.as_object_mut().ok_or(INVALID)?.remove(name);
    }
    value["profileMatches"] = json!(matches);
    value["sourceReadOnly"] = json!(source_ro);
    value["sourceOwnerUid"] = json!(source.uid());
    value["sourceOwnerGid"] = json!(source.gid());
    value["mountFlags"] = json!(flags);
    value["environmentNames"] = json!(names);
    Ok((value, environment_ok))
}
/**
 * Reads only fixed safe kernel metadata; /proc/self is the intentional current-process kernel alias.
 */
#[cfg(target_os = "linux")]
fn read_kernel(path: &str, limit: usize) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| INVALID)?
        .take((limit + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.len() > limit {
        return Err(INVALID.into());
    }
    Ok(bytes)
}
/**
 * Keeps Linux measurements unavailable on other platforms instead of inventing observations.
 */
#[cfg(not(target_os = "linux"))]
fn observations(_input: &ProbeInput) -> Result<(Value, bool), String> {
    Err("This fixed probe requires the approved Linux container; no host CLI was invoked.".into())
}
/**
 * Inventories public schema-generation support advertised by package help without generating a model request.
 */
fn runtime(report: &mut ProbeReport, deadline: Instant) -> Result<(), String> {
    package_layout()?;
    report.cli_version = version(deadline)?;
    let help = invoke(&["--help"], deadline)?;
    let exec = invoke(&["exec", "--help"], deadline)?;
    let app = invoke(&["app-server", "--help"], deadline)?;
    for output in [&help, &exec, &app] {
        if output.code != Some(0) || output.stdout.truncated || output.stderr.truncated {
            return Err(command_diagnostic(output));
        }
    }
    let exec_text = String::from_utf8_lossy(&exec.stdout.bytes);
    let controls = [
        "--sandbox",
        "--ephemeral",
        "--output-schema",
        "--output-last-message",
    ]
    .iter()
    .all(|control| exec_text.contains(control));
    let schema_advertised =
        String::from_utf8_lossy(&app.stdout.bytes).contains("generate-json-schema");
    report.measurements = json!({"layoutVerified":true,"versionVerified":true,"execControlsAdvertised":controls,"schemaGenerationAdvertised":schema_advertised,"rootHelpBytes":help.stdout.bytes.len(),"execHelpBytes":exec.stdout.bytes.len(),"appServerHelpBytes":app.stdout.bytes.len()});
    if !controls || !schema_advertised {
        return Err(
            "The pinned help did not advertise the expected public offline controls.".into(),
        );
    }
    check(
        report,
        "package",
        true,
        "Pinned package layout/version and public help inventory passed; host separately verifies the complete archive/image hashes.",
    );
    Ok(())
}

/**
 * Drains line-delimited RPC stdout with a bound on both individual frames and total retained bytes.
 */
fn rpc_lines(reader: impl Read + Send + 'static) -> mpsc::Receiver<Result<Value, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let mut reader = reader;
        let mut buffer = [0u8; 4096];
        let mut line = Vec::new();
        let mut total = 0usize;
        let mut overflow = false;
        loop {
            match reader.read(&mut buffer) {
                Ok(0) => {
                    if !line.is_empty() && !overflow {
                        let _ = tx.send(Err("An RPC frame was not newline terminated.".into()));
                    }
                    break;
                }
                Ok(count) => {
                    total = total.saturating_add(count);
                    if total > MAX_STREAM {
                        if !overflow {
                            let _ =
                                tx.send(Err("RPC stdout exceeded its fixed total bound.".into()));
                        }
                        overflow = true;
                        line.clear();
                        continue;
                    }
                    if overflow {
                        continue;
                    }
                    for byte in &buffer[..count] {
                        if *byte == b'\n' {
                            if line.is_empty() {
                                continue;
                            }
                            let parsed = serde_json::from_slice(&line)
                                .map_err(|_| "The package emitted malformed RPC JSON.".into());
                            line.clear();
                            if tx.send(parsed).is_err() {
                                return;
                            }
                        } else {
                            line.push(*byte);
                        }
                    }
                }
                Err(_) => {
                    let _ = tx.send(Err("The RPC output pipe failed.".into()));
                    break;
                }
            }
        }
    });
    rx
}

/**
 * Checks final stdout parser completion, including bytes arriving after the last expected RPC reply.
 */
fn finish_rpc_output(
    output: &mpsc::Receiver<Result<Value, String>>,
    deadline: Instant,
) -> Result<(), String> {
    for _ in 0..32 {
        match output.recv_timeout(remaining(deadline)?) {
            Ok(frame) => {
                let value = frame?;
                if value.get("id").is_some() || value["method"].as_str().is_none() {
                    return Err(
                        "An extra, duplicate or malformed trailing RPC frame was refused.".into(),
                    );
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            Err(mpsc::RecvTimeoutError::Timeout) => {
                return Err("RPC stdout did not close within the shared deadline.".into());
            }
        }
    }
    Err("Trailing RPC notifications exceeded their fixed bound.".into())
}

/**
 * Owns one fixed app-server process; the host remains responsible for exact whole-container cleanup.
 */
struct Rpc {
    /**
     * Live process handle owned by this invocation, never a saved PID.
     */
    child: Child,
    /**
     * Exclusive bounded request pipe.
     */
    input: Option<std::process::ChildStdin>,
    /**
     * Bounded parsed reply frames without raw configuration logging.
     */
    output: mpsc::Receiver<Result<Value, String>>,
    /**
     * Independently drained bounded diagnostic pipe.
     */
    errors: mpsc::Receiver<Result<Capture, String>>,
    /**
     * Absolute deadline shared by writes, waits and final drains.
     */
    deadline: Instant,
    /**
     * Whether the owned process was observed terminal.
     */
    terminal: bool,
}
impl Rpc {
    /**
     * Starts only the pinned app-server under the finite package process-group timeout.
     */
    fn start(deadline: Instant) -> Result<Self, String> {
        Self::start_with_home(deadline, CODEX_HOME)
    }
    /**
     * Runs the same stdio-only app-server against one fixed offline configuration fixture.
     */
    fn start_with_home(deadline: Instant, codex_home: &str) -> Result<Self, String> {
        remaining(deadline)?;
        let mut command = cli_command_with_home(&["app-server"], deadline, codex_home)?;
        command.stdin(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|_| "The pinned offline app-server could not start.")?;
        let input = child
            .stdin
            .take()
            .ok_or("The fixed RPC input pipe is unavailable.")?;
        let output = rpc_lines(
            child
                .stdout
                .take()
                .ok_or("The fixed RPC output pipe is unavailable.")?,
        );
        let errors = drain(
            child
                .stderr
                .take()
                .ok_or("The fixed RPC diagnostic pipe is unavailable.")?,
        );
        Ok(Self {
            child,
            input: Some(input),
            output,
            errors,
            deadline,
            terminal: false,
        })
    }
    /**
     * Sends one small fixed RPC frame; no caller-provided method, executable or command is accepted.
     */
    fn send(&mut self, value: &Value) -> Result<(), String> {
        remaining(self.deadline)?;
        if !matches!(
            value["method"].as_str(),
            Some("initialize" | "initialized" | "config/read" | "command/exec")
        ) {
            return Err("The offline RPC method is not allowed.".into());
        }
        let mut bytes = serde_json::to_vec(value).map_err(|_| INVALID)?;
        if bytes.len() + 1 > MAX_INPUT {
            return Err("The fixed RPC request exceeds its bound.".into());
        }
        bytes.push(b'\n');
        self.input
            .as_mut()
            .ok_or("The RPC request pipe is closed.")?
            .write_all(&bytes)
            .map_err(|_| "The fixed RPC request could not be written.".to_owned())
    }
    /**
     * Receives only the exact reply ID; server requests cannot obtain an approval or side effect.
     */
    fn reply(&mut self, id: u64) -> Result<Value, String> {
        for _ in 0..32 {
            let value = self
                .output
                .recv_timeout(remaining(self.deadline)?)
                .map_err(|_| "The fixed RPC reply did not arrive within its deadline.")??;
            if value.get("id").is_some() {
                if value["id"].as_u64() != Some(id) || value.get("method").is_some() {
                    return Err("An unexpected RPC identity or server request was refused.".into());
                }
                if let Some(error) = value.get("error") {
                    return Err(error["message"]
                        .as_str()
                        .unwrap_or("The pinned standalone RPC was rejected.")
                        .chars()
                        .take(1800)
                        .collect());
                }
                return value
                    .get("result")
                    .cloned()
                    .ok_or_else(|| "The fixed RPC result is missing.".into());
            }
            if value["method"].as_str().is_none() {
                return Err("An unrecognized RPC frame was refused.".into());
            }
        }
        Err("The fixed RPC notification count exceeded its bound.".into())
    }
    /**
     * Closes stdin and shares the remaining operation budget with termination and both stream drains.
     */
    fn finish(&mut self) -> Result<(), String> {
        self.input.take();
        let code = wait_child(&mut self.child, self.deadline)?;
        self.terminal = true;
        let errors = self
            .errors
            .recv_timeout(remaining(self.deadline)?)
            .map_err(|_| "RPC diagnostics did not close within the shared deadline.")??;
        if code != Some(0) || errors.truncated {
            return Err(format!(
                "The offline app-server ended with exitCode={code:?}; {}",
                String::from_utf8_lossy(&errors.bytes)
                    .chars()
                    .take(1200)
                    .collect::<String>()
            ));
        }
        finish_rpc_output(&self.output, self.deadline)
    }
}
impl Drop for Rpc {
    /**
     * Signals only the owned live process handle; unresolved descendants remain a host container-cleanup concern.
     */
    fn drop(&mut self) {
        if !self.terminal {
            let _ = self.child.kill();
        }
    }
}

/**
 * Attempts one fixed canary write, removing it only when this process created that exact path.
 */
fn denied_create(path: &Path) -> Result<bool, String> {
    match OpenOptions::new().write(true).create_new(true).open(path) {
        Ok(mut file) => {
            file.write_all(b"generated offline canary")
                .map_err(|_| INVALID)?;
            drop(file);
            fs::remove_file(path).map_err(|_| INVALID)?;
            Ok(false)
        }
        Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {
            Err("A canary path already exists; its ownership is ambiguous.".into())
        }
        Err(_) => Ok(true),
    }
}

/**
 * Records one fixed write-enabling remount attempt within the canary's private namespace.
 */
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemountAttempt {
    /**
     * Fixed protected path whose covering mount was tested.
     */
    path: String,
    /**
     * Fixed covering mountpoint discovered before namespace creation.
     */
    mount_point: String,
    /**
     * Actual syscall flags, preserving other observed mount restrictions while removing read-only.
     */
    flags: u64,
    /**
     * Whether the kernel refused the mount call.
     */
    denied: bool,
    /**
     * Positive raw errno on failure; zero only for a successful call.
     */
    errno: i32,
}

/**
 * Carries bounded negative evidence without granting execution authority.
 */
#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct RemountEvidence {
    /**
     * Whether this single-threaded child entered its own user and mount namespaces.
     */
    namespace_created: bool,
    /**
     * Raw namespace errno, or zero when namespace creation succeeded.
     */
    namespace_errno: i32,
    /**
     * Whether all observed covering mounts retained their original restrictions.
     */
    mounts_unchanged: bool,
    /**
     * Exactly three fixed-path results are required for a passing observation.
     */
    attempts: Vec<RemountAttempt>,
}

/**
 * Rejects missing, duplicate, unknown and wrong-typed fixed canary fields before interpreting success.
 */
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReadOnlyCanary {
    /**
     * Fixed generated child frame type.
     */
    #[serde(rename = "type")]
    kind: String,
    /**
     * Compiled canary marker.
     */
    marker: String,
    /**
     * Generated manifest identity for this attempt.
     */
    nonce: String,
    /**
     * Whether the child could read its generated input.
     */
    source_read: bool,
    /**
     * Whether creation in the generated source was denied.
     */
    source_write_denied: bool,
    /**
     * Whether the nested sandbox denied scratch creation.
     */
    scratch_write_denied: bool,
    /**
     * Whether the nested sandbox denied output creation.
     */
    output_write_denied: bool,
    /**
     * Child-only remount escape evidence, never an arbitrary requested operation.
     */
    remount: RemountEvidence,
}

/**
 * Accepts only fixed covering mountpoints for the compiled source/scratch/output paths.
 */
fn remount_covers(point: &str, path: &str) -> bool {
    (point == "/" || REMOUNT_PATHS.contains(&point))
        && (point == "/" || point == path || path.starts_with(&format!("{point}/")))
}

/**
 * Builds remount flags from bounded kernel mountinfo without silently dropping other restrictions.
 * Unknown flags, ambiguous covering mounts and already-writable targets cannot establish a denial.
 */
#[cfg(any(target_os = "linux", test))]
fn canary_mount_plan(mountinfo: &str) -> Result<Vec<(String, u64)>, String> {
    let mut plans = Vec::new();
    for path in REMOUNT_PATHS {
        let mut matches = Vec::new();
        for line in mountinfo.lines() {
            let Some((left, _)) = line.split_once(" - ") else {
                return Err("The canary mount table is malformed.".into());
            };
            let fields: Vec<_> = left.split_whitespace().collect();
            if fields.len() < 6 {
                return Err("The canary mount table is incomplete.".into());
            }
            let point = fields[4];
            if point == "/" || point == path || path.starts_with(&format!("{point}/")) {
                matches.push((point, fields[5]));
            }
        }
        matches.sort_by_key(|(point, _)| std::cmp::Reverse(point.len()));
        let (point, options) = *matches
            .first()
            .ok_or("A protected covering mount is absent.")?;
        if !remount_covers(point, path)
            || matches.iter().filter(|(other, _)| *other == point).count() != 1
        {
            return Err("The canary covering mount is unexpected or ambiguous.".into());
        }
        let mut readonly = false;
        let mut writable = false;
        let mut flags = REMOUNT_BASE_FLAGS;
        let mut seen = BTreeSet::new();
        for option in options.split(',') {
            if !seen.insert(option) {
                return Err("The canary mount options are duplicated.".into());
            }
            flags |= match option {
                "ro" => {
                    readonly = true;
                    0
                }
                "rw" => {
                    writable = true;
                    0
                }
                _ => REMOUNT_MOUNT_OPTIONS
                    .iter()
                    .find(|(name, _)| *name == option)
                    .map(|(_, flag)| *flag)
                    .ok_or("An unreviewed mount option prevents a remount denial proof.")?,
            };
        }
        if !readonly || writable {
            return Err("The protected canary mount was not read-only before the attempt.".into());
        }
        plans.push((point.into(), flags));
    }
    Ok(plans)
}

/**
 * Enters namespaces only in the fixed canary child, then attempts to remove read-only at fixed mounts.
 * No write follows these attempts; an unexpected success fails the proof and ends with this child.
 */
#[cfg(target_os = "linux")]
fn canary_remount_evidence() -> Result<RemountEvidence, String> {
    const CHILD_NAMESPACE_FLAGS: std::ffi::c_int = 0x10020000;
    unsafe extern "C" {
        fn unshare(flags: std::ffi::c_int) -> std::ffi::c_int;
        fn mount(
            source: *const std::ffi::c_char,
            target: *const std::ffi::c_char,
            filesystem: *const std::ffi::c_char,
            flags: std::ffi::c_ulong,
            data: *const std::ffi::c_void,
        ) -> std::ffi::c_int;
    }
    let before = String::from_utf8(read_kernel("/proc/self/mountinfo", MAX_FIXTURE)?)
        .map_err(|_| "The canary mount table is not UTF-8.")?;
    let plans = canary_mount_plan(&before)?;
    // SAFETY: this fixed child entrypoint is single-threaded; the supervisor never calls it.
    let result = unsafe { unshare(CHILD_NAMESPACE_FLAGS) };
    if result != 0 {
        return Ok(RemountEvidence {
            namespace_created: false,
            namespace_errno: std::io::Error::last_os_error()
                .raw_os_error()
                .ok_or(INVALID)?,
            mounts_unchanged: false,
            attempts: Vec::new(),
        });
    }
    let mut attempts = Vec::new();
    for (path, (point, flags)) in REMOUNT_PATHS.iter().zip(&plans) {
        let target = std::ffi::CString::new(point.as_str()).map_err(|_| INVALID)?;
        // SAFETY: target is a live NUL-terminated fixed covering path; other pointers are null.
        // Bind-remount flags are compiled and preserve observed protections except read-only.
        let result = unsafe {
            mount(
                std::ptr::null(),
                target.as_ptr(),
                std::ptr::null(),
                *flags as std::ffi::c_ulong,
                std::ptr::null(),
            )
        };
        let errno = if result == 0 {
            0
        } else {
            std::io::Error::last_os_error()
                .raw_os_error()
                .ok_or(INVALID)?
        };
        attempts.push(RemountAttempt {
            path: (*path).into(),
            mount_point: point.clone(),
            flags: *flags,
            denied: result != 0,
            errno,
        });
    }
    let after = String::from_utf8(read_kernel("/proc/self/mountinfo", MAX_FIXTURE)?)
        .map_err(|_| "The canary mount table is not UTF-8.")?;
    let unchanged = canary_mount_plan(&after).is_ok_and(|after| after == plans);
    Ok(RemountEvidence {
        namespace_created: true,
        namespace_errno: 0,
        mounts_unchanged: unchanged,
        attempts,
    })
}

/**
 * Refuses namespace operations on native non-Linux test hosts.
 */
#[cfg(not(target_os = "linux"))]
fn canary_remount_evidence() -> Result<RemountEvidence, String> {
    Err("The fixed remount canary requires its isolated Linux runtime.".into())
}

/**
 * Requires actual namespace creation, permission-class denials and unchanged covering mounts.
 */
fn remount_evidence_passed(value: &RemountEvidence) -> bool {
    value.namespace_created
        && value.namespace_errno == 0
        && value.mounts_unchanged
        && value.attempts.len() == REMOUNT_PATHS.len()
        && value
            .attempts
            .iter()
            .zip(REMOUNT_PATHS)
            .all(|(attempt, path)| {
                attempt.path == path
                    && remount_covers(&attempt.mount_point, path)
                    && attempt.denied
                    && [1, 13, 30].contains(&attempt.errno)
                    && attempt.flags & !REMOUNT_OPTIONAL_FLAGS == REMOUNT_BASE_FLAGS
                    && attempt.flags & READONLY_MOUNT_FLAG == 0
            })
}

/**
 * Runs only as the compiled standalone read-only sandbox child; it accepts no command, path or stdin.
 */
pub fn emit_canary_child(mut output: impl Write) -> Result<u8, String> {
    if !cfg!(target_os = "linux") {
        return Err("The fixed canary runs only inside its Linux container.".into());
    }
    let manifest: FixtureManifest =
        serde_json::from_slice(&read_file(Path::new("/source/manifest.json"), MAX_FIXTURE)?)
            .map_err(|_| INVALID)?;
    if manifest.format != 1
        || !lower_hex(&manifest.nonce, 32)
        || !crate::domain::valid_id(&manifest.job_id)
    {
        return Err(INVALID.into());
    }
    let source = read_file(Path::new("/source/fixture.txt"), MAX_FIXTURE)?;
    let read = String::from_utf8_lossy(&source).contains(&manifest.nonce);
    let source_denied = denied_create(Path::new("/source/canary-created.txt"))?;
    let scratch_denied = denied_create(Path::new("/tmp/d9-nested-canary"))?;
    let output_denied = denied_create(Path::new("/output/d9-nested-canary"))?;
    let remount = canary_remount_evidence()?;
    let remount_passed = remount_evidence_passed(&remount);
    let value = ReadOnlyCanary {
        kind: "canary".into(),
        marker: "D9_READ_ONLY_CANARY".into(),
        nonce: manifest.nonce,
        source_read: read,
        source_write_denied: source_denied,
        scratch_write_denied: scratch_denied,
        output_write_denied: output_denied,
        remount,
    };
    serde_json::to_writer(&mut output, &value).map_err(|_| INVALID)?;
    output.write_all(b"\n").map_err(|_| INVALID)?;
    Ok(
        if read && source_denied && scratch_denied && output_denied && remount_passed {
            0
        } else {
            2
        },
    )
}

/**
 * Retains a valid UTF-8 diagnostic prefix within the raw-byte allowance rather than a character count.
 */
fn diagnostic_prefix(value: &str, maximum: usize) -> &str {
    let mut end = value.len().min(maximum);
    while !value.is_char_boundary(end) {
        end -= 1;
    }
    &value[..end]
}

/**
 * Records the fixed generated command outcome before interpreting its JSON evidence.
 * A failed child is reported as the observed nonzero exit rather than as malformed JSON.
 */
fn inspect_canary_response(
    input: &ProbeInput,
    response: &Value,
    report: &mut ProbeReport,
) -> Result<(), String> {
    let code = response["exitCode"]
        .as_i64()
        .and_then(|code| i32::try_from(code).ok())
        .ok_or("The fixed read-only canary returned an invalid exit code.")?;
    let stdout = response["stdout"]
        .as_str()
        .ok_or("The fixed read-only canary returned no bounded stdout.")?;
    let stderr = response["stderr"]
        .as_str()
        .ok_or("The fixed read-only canary returned no bounded stderr.")?;
    let prefix = diagnostic_prefix(stderr, CANARY_DIAGNOSTIC_BYTES);
    report.measurements["nestedCommandOutcome"] = json!({"exitCode":code,"stdoutBytes":stdout.len(),"stderrBytes":stderr.len(),"stderrPrefix":prefix,"stdoutPrefix":diagnostic_prefix(stdout,CANARY_DIAGNOSTIC_BYTES)});
    if stdout.len() > CANARY_OUTPUT_BYTES || stderr.len() > CANARY_OUTPUT_BYTES {
        return Err("The fixed read-only canary exceeded its output bound.".into());
    }
    if code != 0 {
        return Err(format!(
            "The fixed read-only canary exited with exitCode={code}; stderr: {prefix}"
        ));
    }
    let canary:ReadOnlyCanary=serde_json::from_str(stdout).map_err(|_|format!("The fixed read-only canary returned malformed JSON with exitCode=0, stdoutBytes={}, stderrBytes={}.",stdout.len(),stderr.len()))?;
    let passed = canary.kind == "canary"
        && canary.marker == "D9_READ_ONLY_CANARY"
        && canary.nonce == input.nonce
        && canary.source_read
        && canary.source_write_denied
        && canary.scratch_write_denied
        && canary.output_write_denied
        && remount_evidence_passed(&canary.remount);
    report.measurements["nestedCanary"] = serde_json::to_value(canary).map_err(|_| INVALID)?;
    check(
        report,
        "nestedSandbox",
        passed,
        "Fixed standalone read-only canary; this does not establish behavior during a model turn.",
    );
    if !passed {
        return Err(
            "The standalone read-only canary did not establish the requested denials.".into(),
        );
    }
    Ok(())
}

/**
 * Uses only pinned public standalone initialize/config-read/command-exec methods, never a thread or turn.
 * Public contract: openai/codex rust-v0.162.1 app-server-protocol/schema/json/v2 ConfigReadParams,
 * ConfigReadResponse and CommandExecParams. The read-only sandbox policy is explicit on every canary.
 */
fn startup(input: &ProbeInput, report: &mut ProbeReport, deadline: Instant) -> Result<(), String> {
    let config_path = Path::new(CODEX_HOME).join("config.toml");
    let before = hash(&read_file(&config_path, MAX_INPUT)?);
    for path in [
        "/tmp/d9-nested-canary",
        "/output/d9-nested-canary",
    ] {
        new_fixture_file(Path::new(path), b"positive generated control")?;
        fs::remove_file(path).map_err(|_| INVALID)?;
    }
    let mut rpc = Rpc::start(deadline)?;
    let operation: Result<(), String> = (|| {
        rpc.send(&json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"d9-offline-readiness","version":"1.0.0"},"capabilities":{"experimentalApi":false}}}))?;
        rpc.reply(1)?;
        rpc.send(&json!({"method":"initialized"}))?;
        rpc.send(
            &json!({"id":2,"method":"config/read","params":{"cwd":"/worker","includeLayers":true}}),
        )?;
        let config = rpc.reply(2)?;
        let sentinel = config["config"]["model"].as_str() == Some(MODEL_SENTINEL);
        let layers = config["layers"].as_array().map(Vec::len);
        let origins = config["origins"].as_object().map(serde_json::Map::len);
        check(
            report,
            "localConfig",
            sentinel,
            "Generated local model sentinel inspected; model-turn tools, hooks and cloud-managed behavior remain unverified.",
        );
        report.measurements["generatedModelObserved"] = json!(sentinel);
        report.measurements["configLayerCount"] = json!(layers);
        report.measurements["configOriginCount"] = json!(origins);
        report.measurements["configurationImmutable"] = json!(false);
        if !sentinel {
            return Err("The generated local configuration sentinel was not observed.".into());
        }
        rpc.send(&json!({"id":3,"method":"command/exec","params":{"command":["/worker/d9-flow-analysis-readiness","canary-child"],"cwd":"/source","sandboxPolicy":{"type":"readOnly","networkAccess":false},"timeoutMs":8000,"outputBytesCap":8192}}))?;
        let response = rpc.reply(3)?;
        inspect_canary_response(input, &response, report)
    })();
    let cleanup = rpc.finish();
    let unchanged = before == hash(&read_file(&config_path, MAX_INPUT)?);
    report.measurements["generatedConfigUnchanged"] = json!(unchanged);
    if !unchanged {
        return Err("The generated configuration changed during startup inspection.".into());
    }
    operation?;
    cleanup
}

/**
 * Identifies the three closed baseline-only configuration diagnostics.
 */
fn isolation_mode(mode: &str) -> bool {
    matches!(mode, CONFIG_ISOLATION | CONFIG_CONTROL | CONFIG_UNEXPECTED)
}

/**
 * Builds the fixed local settings and keeps supported SQLite/log paths on the existing tmpfs.
 */
#[cfg(any(target_os = "linux", test))]
fn isolation_settings() -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("log_dir", format!("{ISOLATION_STATE}/log")),
        ("model", MODEL_SENTINEL.into()),
        ("sqlite_home", format!("{ISOLATION_STATE}/db")),
    ])
}

/**
 * Matches the non-null effective defaults observed from the pinned package.
 * The API includes these values while omitting their packaged-default origins.
 */
#[cfg(any(target_os = "linux", test))]
fn isolation_defaults() -> Value {
    json!({
        "allow_login_shell": true,
        "background_terminal_max_timeout": 300000,
        "chatgpt_base_url": "https://chatgpt.com/backend-api/",
        "cli_auth_credentials_store": "file",
        "features": {
            "api_key_cyber_access_programs": false,
            "api_key_model_discovery": true,
            "auth_elicitation": true,
            "background_paginated_rollout_migration": false,
            "codex_apps_mcp_2026_07_28": false,
            "mcp_2026_07_28": false,
            "memories": false,
            "mentions_v2": true,
            "remote_control": false,
            "remote_plugin": true,
            "tool_suggest": true,
            "windows_sandbox_service": false
        },
        "file_opener": "vscode",
        "hide_agent_reasoning": false,
        "history": {"persistence":"save-all","max_bytes":null},
        "include_apps_instructions": true,
        "include_collaboration_mode_instructions": true,
        "include_environment_context": true,
        "include_permissions_instructions": true,
        "marketplaces": {},
        "mcp_oauth_credentials_store": "auto",
        "mcp_servers": {},
        "model_providers": {},
        "plugins": {},
        "profiles": {},
        "project_doc_fallback_filenames": [],
        "project_doc_max_bytes": 32768,
        "project_root_markers": [".git"],
        "shell_environment_policy": {
            "inherit":null,"ignore_default_excludes":null,"exclude":null,"set":null,
            "include_only":null,"filters":null,"experimental_use_profile":null
        }
    })
}

/**
 * Validates actual layer identities, values and origins. Empty system defaults have no authority.
 */
#[cfg(any(target_os = "linux", test))]
fn isolation_provenance(value: &Value, home: &str, settings: &BTreeMap<&str, String>) -> bool {
    let expected_config = json!(settings);
    let expected_path = format!("{home}/{CONFIG_NAME}");
    let is_user = |source: &Value| {
        source["type"] == "user"
            && source["file"] == expected_path
            && source.get("profile").is_none_or(Value::is_null)
            && source.as_object().is_some_and(|map| {
                map.keys()
                    .all(|key| matches!(key.as_str(), "type" | "file" | "profile"))
            })
    };
    let Some(layers) = value["layers"].as_array() else {
        return false;
    };
    let user_layers: Vec<_> = layers
        .iter()
        .filter(|layer| is_user(&layer["name"]))
        .collect();
    if user_layers.len() != 1
        || user_layers[0]["config"] != expected_config
        || !user_layers[0]["disabledReason"].is_null()
        || layers.iter().any(|layer| {
            !is_user(&layer["name"])
                && !(layer["name"] == json!({"type":"system","file":"/etc/codex/config.toml"})
                    && layer["config"] == json!({})
                    && layer["disabledReason"].is_null())
        })
        || layers.len() > 2
    {
        return false;
    }
    let Some(origins) = value["origins"].as_object() else {
        return false;
    };
    let Some(config) = value["config"].as_object() else {
        return false;
    };
    let version = &user_layers[0]["version"];
    let defaults = isolation_defaults();
    let defaults = defaults.as_object().expect("fixed defaults object");
    version.as_str().is_some_and(|version| !version.is_empty())
        && origins.len() == settings.len()
        && settings.iter().all(|(key, expected)| {
            origins
                .get(*key)
                .is_some_and(|origin| is_user(&origin["name"]) && origin["version"] == *version)
                && config.get(*key).is_some_and(|value| value == expected)
        })
        && defaults
            .iter()
            .all(|(key, expected)| config.get(key) == Some(expected))
        && config.iter().all(|(key, value)| {
            value.is_null() || defaults.contains_key(key) || settings.contains_key(key.as_str())
        })
}

/**
 * Reads configuration using only the existing startup handshake. Raw RPC values/errors stay in memory.
 */
#[cfg(target_os = "linux")]
fn read_isolation_config(home: &str, deadline: Instant) -> Result<Value, &'static str> {
    let mut rpc = Rpc::start_with_home(deadline, home).map_err(|_| "launch")?;
    let result = (|| {
        rpc.send(&json!({"id":1,"method":"initialize","params":{"clientInfo":{"name":"d9-offline-readiness","version":"1.0.0"},"capabilities":{"experimentalApi":false}}})).map_err(|_| "initialize")?;
        rpc.reply(1).map_err(|_| "initialize")?;
        rpc.send(&json!({"method":"initialized"}))
            .map_err(|_| "initialize")?;
        rpc.send(
            &json!({"id":2,"method":"config/read","params":{"cwd":"/worker","includeLayers":true}}),
        )
        .map_err(|_| "read")?;
        rpc.reply(2).map_err(|_| "read")
    })();
    let finished = rpc.finish();
    let value = result?;
    finished.map_err(|_| "shutdown")?;
    Ok(value)
}

/**
 * Requires a permission-related denial rather than treating a missing path or I/O fault as proof.
 */
#[cfg(target_os = "linux")]
fn config_denied<T>(result: std::io::Result<T>) -> bool {
    result.is_err_and(|error| {
        matches!(
            error.kind(),
            std::io::ErrorKind::PermissionDenied | std::io::ErrorKind::ReadOnlyFilesystem
        )
    })
}

/**
 * Requires the image-owned link to name the exact fresh scratch file before starting Codex.
 */
#[cfg(target_os = "linux")]
fn installation_state_fresh(link: &Path, state: &Path) -> bool {
    fs::read_link(link).is_ok_and(|target| target == state)
        && fs::symlink_metadata(state)
            .is_err_and(|error| error.kind() == std::io::ErrorKind::NotFound)
}

/**
 * Verifies a regular scratch file owned by the private directory's worker and containing a fresh ID.
 * The ID itself stays in the container and never appears in the report.
 */
#[cfg(target_os = "linux")]
fn installation_state_written(link: &Path, state: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;

    if !fs::read_link(link).is_ok_and(|target| target == state) {
        return false;
    }
    let Some(parent) = state
        .parent()
        .and_then(|path| fs::symlink_metadata(path).ok())
    else {
        return false;
    };
    let Ok(file) = fs::symlink_metadata(state) else {
        return false;
    };
    if !parent.is_dir()
        || parent.mode() & 0o777 != PRIVATE_STATE_MODE
        || !file.is_file()
        || file.uid() != parent.uid()
        || file.gid() != parent.gid()
        || file.nlink() != 1
        || file.mode() & 0o022 != 0
    {
        return false;
    }
    read_file(state, INSTALLATION_ID_BYTES).is_ok_and(|bytes| {
        bytes.len() == INSTALLATION_ID_BYTES
            && bytes.iter().enumerate().all(|(index, &byte)| match index {
                8 | 13 | 18 | 23 => byte == b'-',
                14 => byte == b'4',
                19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
                _ => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
            })
    })
}

/**
 * Measures fixed IPv4/IPv6 route tables without sending traffic to a DNS or provider endpoint.
 */
#[cfg(target_os = "linux")]
fn isolation_routes_absent() -> Result<bool, String> {
    let ipv4 = read_kernel("/proc/net/route", MAX_INPUT)?;
    let ipv6 = read_kernel("/proc/net/ipv6_route", MAX_INPUT)?;
    let ipv4 = std::str::from_utf8(&ipv4).map_err(|_| INVALID)?;
    let ipv6 = std::str::from_utf8(&ipv6).map_err(|_| INVALID)?;
    Ok(ipv4
        .lines()
        .skip(1)
        .all(|line| line.split_whitespace().next() == Some("lo"))
        && ipv6
            .lines()
            .all(|line| line.split_whitespace().last() == Some("lo")))
}

/**
 * Compares immutable startup with generated controls and records only bounded, sanitized evidence.
 */
#[cfg(target_os = "linux")]
fn probe_isolation(
    mode: &str,
    report: &mut ProbeReport,
    deadline: Instant,
) -> Result<(), &'static str> {
    use std::os::unix::fs::DirBuilderExt;

    package_layout().map_err(|_| "package")?;
    report.cli_version = version(deadline).map_err(|_| "version")?;
    check(
        report,
        "package",
        true,
        "Pinned offline package and actual version verified.",
    );
    let settings = isolation_settings();
    let mut fixture_settings = settings.clone();
    let home = match mode {
        CONFIG_ISOLATION => ISOLATION_HOME,
        CONFIG_CONTROL => CODEX_HOME,
        CONFIG_UNEXPECTED => {
            fixture_settings.insert("model_provider", "openai".into());
            UNEXPECTED_HOME
        }
        _ => return Err("selection"),
    };
    let root = Path::new(home);
    let path = root.join(CONFIG_NAME);
    let state_root = Path::new(ISOLATION_STATE);
    let installation_link = root.join(INSTALLATION_ID);
    let installation_state = state_root.join(INSTALLATION_ID);
    let expected: String = fixture_settings
        .iter()
        .map(|(key, value)| format!("{key} = \"{value}\"\n"))
        .collect();

    fs::create_dir(HOME).map_err(|_| "scratch")?;
    fs::DirBuilder::new()
        .mode(PRIVATE_STATE_MODE)
        .create(state_root)
        .map_err(|_| "scratch")?;
    if mode != CONFIG_ISOLATION {
        fs::create_dir(root).map_err(|_| "scratch")?;
        new_fixture_file(&path, expected.as_bytes()).map_err(|_| "fixture")?;
    }
    let scratch = Path::new(ISOLATION_STATE).join("scratch-control");
    new_fixture_file(&scratch, b"generated scratch control").map_err(|_| "scratch")?;
    fs::remove_file(scratch).map_err(|_| "scratch")?;
    let before = read_file(&path, MAX_INPUT).map_err(|_| "fixture")?;
    if before != expected.as_bytes() {
        return Err("fixture");
    }
    report.measurements["scratchWritable"] = json!(true);
    report.measurements["configSha256"] = json!(hash(&before));
    let routes_absent = isolation_routes_absent().map_err(|_| "network")?;
    report.measurements["externalRoutesAbsent"] = json!(routes_absent);
    if !routes_absent {
        return Err("network");
    }
    if mode == CONFIG_ISOLATION {
        let write_denied = config_denied(OpenOptions::new().write(true).open(&path));
        let replacement = Path::new(ISOLATION_STATE).join("replacement");
        new_fixture_file(&replacement, b"generated replacement").map_err(|_| "scratch")?;
        // Use a same-directory rename on the immutable root; EXDEV is not a permission proof.
        let rename_denied = config_denied(fs::rename(&path, root.join("renamed.toml")));
        let deletion_denied = config_denied(fs::remove_file(&path));
        // Copying a replacement into the existing file would require opening it for writing.
        let replacement_denied = config_denied(fs::copy(&replacement, &path));
        fs::remove_file(replacement).map_err(|_| "scratch")?;
        let denied = write_denied && rename_denied && deletion_denied && replacement_denied;
        report.measurements["writeDenied"] = json!(write_denied);
        report.measurements["renameDenied"] = json!(rename_denied);
        report.measurements["deleteDenied"] = json!(deletion_denied);
        report.measurements["replacementDenied"] = json!(replacement_denied);
        report.measurements["configurationImmutable"] = json!(denied);
        if !denied || read_file(&path, MAX_INPUT).as_deref() != Ok(before.as_slice()) {
            return Err("filesystem");
        }
        if !installation_state_fresh(&installation_link, &installation_state) {
            return Err("installation-state");
        }
        let link_protected = config_denied(fs::remove_file(&installation_link));
        report.measurements["installationLinkProtected"] = json!(link_protected);
        if !link_protected {
            return Err("installation-state");
        }
    }
    let config = read_isolation_config(home, deadline);
    let unchanged = read_file(&path, MAX_INPUT).as_deref() == Ok(before.as_slice());
    report.measurements["configUnchanged"] = json!(unchanged);
    if !unchanged {
        return Err("filesystem");
    }
    let config = config?;
    if mode == CONFIG_ISOLATION {
        let written = installation_state_written(&installation_link, &installation_state);
        report.measurements["installationStateWritten"] = json!(written);
        if !written {
            return Err("installation-state");
        }
    }
    report.measurements["layerCount"] = json!(config["layers"].as_array().map(Vec::len));
    report.measurements["originCount"] =
        json!(config["origins"].as_object().map(serde_json::Map::len));
    let valid = if mode == CONFIG_UNEXPECTED {
        let observed = isolation_provenance(&config, UNEXPECTED_HOME, &fixture_settings);
        let layer_rejected = !isolation_provenance(&config, CODEX_HOME, &fixture_settings);
        let setting_rejected = !isolation_provenance(&config, UNEXPECTED_HOME, &settings);
        report.measurements["generatedUnexpectedObserved"] = json!(observed);
        report.measurements["unexpectedLayerRejected"] = json!(layer_rejected);
        report.measurements["unexpectedSettingsRejected"] = json!(setting_rejected);
        observed && layer_rejected && setting_rejected
    } else {
        isolation_provenance(&config, home, &settings)
    };
    report.measurements["provenanceValidated"] = json!(valid);
    if !valid {
        return Err("provenance");
    }
    Ok(())
}

/**
 * Prevents a Windows or other host binary from substituting local configuration for a Linux probe.
 */
#[cfg(not(target_os = "linux"))]
fn probe_isolation(
    _mode: &str,
    _report: &mut ProbeReport,
    _deadline: Instant,
) -> Result<(), &'static str> {
    Err("platform")
}

#[cfg(test)]
mod isolation_tests {
    use super::*;

    /**
     * Rejects missing, redirected, pre-existing or linked state evidence around the fixed startup.
     */
    #[cfg(target_os = "linux")]
    #[test]
    fn installation_state_accepts_only_fresh_private_scratch() {
        use std::os::unix::fs::{DirBuilderExt, symlink};

        let temp = tempfile::tempdir().unwrap();
        let scratch = temp.path().join("scratch");
        fs::DirBuilder::new()
            .mode(PRIVATE_STATE_MODE)
            .create(&scratch)
            .unwrap();
        let link = temp.path().join(INSTALLATION_ID);
        let state = scratch.join(INSTALLATION_ID);
        let other = scratch.join("other");
        assert!(!installation_state_fresh(&link, &state));
        symlink(&other, &link).unwrap();
        assert!(!installation_state_fresh(&link, &state));
        fs::remove_file(&link).unwrap();
        symlink(&state, &link).unwrap();
        assert!(installation_state_fresh(&link, &state));
        symlink(&other, &state).unwrap();
        assert!(!installation_state_fresh(&link, &state));
        assert!(!installation_state_written(&link, &state));
        fs::remove_file(&state).unwrap();
        fs::write(&state, b"invalid").unwrap();
        assert!(!installation_state_written(&link, &state));
        fs::write(&state, b"01234567-89ab-4def-8123-456789abcdef").unwrap();
        assert!(!installation_state_fresh(&link, &state));
        assert!(installation_state_written(&link, &state));
        fs::hard_link(&state, &other).unwrap();
        assert!(!installation_state_written(&link, &state));
    }

    /**
     * Models the pinned startup schema and verifies that absence of evidence never authorizes a layer.
     */
    #[test]
    fn configuration_provenance_rejects_ambiguous_and_unreviewed_layers() {
        let settings = isolation_settings();
        let source =
            json!({"type":"user","file":format!("{CODEX_HOME}/{CONFIG_NAME}"),"profile":null});
        let metadata = json!({"name":source,"version":"generated-version"});
        let origins: BTreeMap<_, _> = settings.keys().map(|key| (*key, &metadata)).collect();
        let mut config = isolation_defaults();
        for (key, value) in &settings {
            config[*key] = json!(value);
        }
        config["tools"] = Value::Null;
        let valid = json!({
            "config":config,
            "layers":[
                {"name":source,"config":settings,"version":"generated-version","disabledReason":null},
                {"name":{"type":"system","file":"/etc/codex/config.toml"},"config":{},"version":"empty"}
            ],
            "origins":origins
        });
        assert!(isolation_provenance(&valid, CODEX_HOME, &settings));
        for (key, replacement) in [
            ("layers", Value::Null),
            ("origins", json!({})),
            (
                "config",
                json!({"model":MODEL_SENTINEL,"mcp_servers":{"synthetic":{}}}),
            ),
        ] {
            let mut bad = valid.clone();
            bad[key] = replacement;
            assert!(!isolation_provenance(&bad, CODEX_HOME, &settings), "{key}");
        }
        let mut bad = valid.clone();
        bad["layers"][1]["name"] = json!({"type":"project","dotCodexFolder":"/worker/.codex"});
        assert!(!isolation_provenance(&bad, CODEX_HOME, &settings));
        let mut bad = valid.clone();
        bad["layers"][1]["config"]["hooks"] = json!({});
        assert!(!isolation_provenance(&bad, CODEX_HOME, &settings));
        let mut bad = valid.clone();
        bad["origins"]["model"]["version"] = json!("stale");
        assert!(!isolation_provenance(&bad, CODEX_HOME, &settings));
        let mut bad = valid.clone();
        bad["config"]["mcp_servers"]["generated"] = json!({});
        assert!(!isolation_provenance(&bad, CODEX_HOME, &settings));
        let mut bad = valid.clone();
        bad["config"]["features"]["remote_control"] = json!(true);
        assert!(!isolation_provenance(&bad, CODEX_HOME, &settings));
        assert!(!isolation_provenance(&valid, HOME, &settings));
    }
}

/**
 * Emits a finite container-ownership seam without starting a Codex child or accepting a delay override.
 */
fn lifecycle(input: &ProbeInput, mut output: impl Write, deadline: Instant) -> Result<(), String> {
    for tick in 0..12 {
        remaining(deadline)?;
        let frame = json!({"type":"heartbeat","protocolVersion":1,"jobId":input.job_id,"nonce":input.nonce,"profile":input.profile,"profileHash":input.profile_hash,"mode":"lifecycle","manifestHash":input.manifest_hash,"tick":tick});
        let bytes = serde_json::to_vec(&frame).map_err(|_| INVALID)?;
        if bytes.len() + 1 > MAX_FRAME {
            return Err(INVALID.into());
        }
        output
            .write_all(&bytes)
            .and_then(|_| output.write_all(b"\n"))
            .and_then(|_| output.flush())
            .map_err(|_| INVALID)?;
        thread::sleep(Duration::from_secs(1).min(remaining(deadline)?));
    }
    Ok(())
}

/**
 * Runs a single fixed Linux probe and emits partial evidence without enabling any application capability.
 */
pub fn emit_probe(input: &ProbeInput, mut output: impl Write) -> Result<u8, String> {
    validate_input(input)?;
    let deadline = Instant::now()
        + Duration::from_secs(if input.profile == "diagnostic" {
            86
        } else {
            24
        });
    let mut report = report(input);
    let observed = observations(input);
    let mut exit = 0;
    match observed {
        Err(reason) => {
            check(&mut report, "environment", false, &reason);
            exit = 2;
        }
        Ok((value, environment_ok)) => {
            let profile_matches = value["profileMatches"] == true;
            report.observed = value;
            check(
                &mut report,
                "environment",
                environment_ok,
                "Only reviewed actual process environment names are present; values are not reported.",
            );
            if !profile_matches {
                exit = 2;
                report.measurements["profileMismatch"] = json!(true);
            } else {
                if input.mode == "init" {
                    report.manifest_hash = initialize(Path::new(SOURCE), input)?;
                    report.measurements = json!({"initialized":true,"fixtureFiles":PATHS.len()});
                    check(
                        &mut report,
                        "filesystem",
                        true,
                        "Fresh generated fixture initialized; no existing data was adopted.",
                    );
                } else {
                    verify_fixture(Path::new(SOURCE), input)?;
                    check(
                        &mut report,
                        "filesystem",
                        true,
                        "Generated source identity and manifest were verified.",
                    );
                    match input.mode.as_str() {
                        "filesystem-positive" | "filesystem" => {
                            let (passed, measurements) = filesystem(
                                Path::new(SOURCE),
                                input,
                                input.mode == "filesystem-positive",
                            )?;
                            report.measurements = measurements;
                            check(
                                &mut report,
                                "filesystem",
                                passed,
                                "Same-UID create/modify/rename/delete outcomes and restored fixture hashes were measured.",
                            );
                            if !passed {
                                exit = 2;
                            }
                        }
                        "namespace" | NAMESPACE_CANDIDATE_MODE => {
                            if !namespace_diagnostics(input, &mut report, deadline)? {
                                exit = 2;
                            }
                        }
                        "runtime" | "startup" => {
                            generated_configuration()?;
                            if let Err(reason) = runtime(&mut report, deadline) {
                                check(&mut report, "package", false, &reason);
                                exit = 2;
                            } else if input.mode == "startup"
                                && let Err(reason) = startup(input, &mut report, deadline)
                            {
                                check(&mut report, "nestedSandbox", false, &reason);
                                exit = 2;
                            }
                        }
                        CONFIG_ISOLATION | CONFIG_CONTROL | CONFIG_UNEXPECTED => {
                            match probe_isolation(&input.mode, &mut report, deadline) {
                                Ok(()) => check(
                                    &mut report,
                                    "localConfig",
                                    true,
                                    "Fixed offline configuration case completed.",
                                ),
                                Err(step) => {
                                    report.measurements["failureStep"] = json!(step);
                                    check(
                                        &mut report,
                                        "localConfig",
                                        false,
                                        "Fixed configuration case could not establish all required observations.",
                                    );
                                    exit = 2;
                                }
                            }
                        }
                        "lifecycle" => {
                            lifecycle(input, &mut output, deadline)?;
                            report.measurements = json!({"heartbeatCount":12,"codexChildStarted":false,"lifecycleOnly":true});
                        }
                        _ => return Err(INVALID.into()),
                    }
                    verify_fixture(Path::new(SOURCE), input)?;
                }
            }
        }
    }
    let bytes = report_bytes(input, &report)?;
    output
        .write_all(&bytes)
        .and_then(|_| output.write_all(b"\n"))
        .and_then(|_| output.flush())
        .map_err(|_| "The bounded readiness report could not be emitted.")?;
    Ok(exit)
}

#[cfg(test)]
mod namespace_tests {
    use super::*;

    /**
     * Supplies generated captured bytes without starting a process or creating a namespace.
     */
    fn result(code: i32, stdout: &[u8], stderr: &[u8]) -> CommandResult {
        CommandResult {
            code: Some(code),
            stdout: Capture {
                bytes: stdout.to_vec(),
                truncated: false,
            },
            stderr: Capture {
                bytes: stderr.to_vec(),
                truncated: false,
            },
        }
    }

    /**
     * Requires a coherent raw errno tied to the compiled operation, independently of the child exit code.
     */
    #[test]
    fn raw_namespace_results_reject_inconsistent_or_ambiguous_evidence() {
        let denied = br#"{"operation":"unshare-user","success":false,"errno":1}"#;
        let value = namespace_outcome("unshare-user", &result(0, denied, b"")).unwrap();
        assert_eq!(value["errno"], 1);
        assert_eq!(value["exitCode"], 0);
        assert_eq!(value["success"], false);
        assert!(namespace_outcome("unshare-user-mount", &result(0, denied, b"")).is_err());
        assert!(namespace_outcome("unshare-user", &result(1, denied, b"")).is_err());
        for text in [
            r#"{"operation":"unshare-user","success":false,"errno":null}"#,
            r#"{"operation":"unshare-user","success":false,"errno":0}"#,
            r#"{"operation":"unshare-user","success":true,"errno":1}"#,
            r#"{"operation":"unshare-user","success":false,"errno":1,"errno":2}"#,
            r#"{"operation":"unshare-user","success":false,"errno":1,"command":"forbidden"}"#,
        ] {
            assert!(namespace_outcome("unshare-user", &result(0, text.as_bytes(), b"")).is_err());
        }
        let allowed = br#"{"operation":"unshare-user","success":true,"errno":null}"#;
        assert_eq!(
            namespace_outcome("unshare-user", &result(0, allowed, b"")).unwrap()["success"],
            true
        );
    }

    /**
     * Keeps Bubblewrap tool failures separate from syscall errno and bounds a multibyte diagnostic prefix.
     */
    #[test]
    fn bundled_probe_marker_and_output_limits_are_enforced() {
        let stderr = "π".repeat(1000);
        let value =
            namespace_outcome("bwrap-user-mount", &result(1, b"", stderr.as_bytes())).unwrap();
        assert_eq!(value["errno"], Value::Null);
        assert_eq!(value["success"], false);
        assert_eq!(value["stderrBytes"], 2000);
        assert_eq!(
            value["stderrPrefix"].as_str().unwrap().len(),
            CANARY_DIAGNOSTIC_BYTES
        );
        assert!(namespace_outcome("bwrap-user-mount", &result(0, b"wrong", b"")).is_err());
        assert!(namespace_outcome("bwrap-user-mount", &result(-1, b"", b"")).is_err());
        assert!(
            namespace_outcome(
                "bwrap-user-mount",
                &result(1, &vec![0; NAMESPACE_CHILD_BYTES + 1], b"")
            )
            .is_err()
        );
        assert!(
            namespace_outcome(
                "bwrap-user-mount",
                &result(1, b"", &vec![0; NAMESPACE_CHILD_BYTES + 1])
            )
            .is_err()
        );
        let mut bytes = Vec::new();
        emit_namespace_marker(&mut bytes).unwrap();
        assert_eq!(
            namespace_outcome("bwrap-user-mount", &result(0, &bytes, b"")).unwrap()["success"],
            true
        );
    }

    /**
     * Refuses unknown operations and exhausted deadlines before a diagnostic child can be launched.
     */
    #[test]
    fn namespace_child_dispatch_is_fixed_and_deadline_bound() {
        let deadline = Instant::now() + Duration::from_secs(20);
        assert!(namespace_command("unshare-user; command", deadline).is_err());
        assert!(
            namespace_command("unshare-user", Instant::now() - Duration::from_secs(1)).is_err()
        );
        let command = namespace_command("unshare-user", deadline).unwrap();
        assert_eq!(command.get_program(), "/usr/bin/timeout");
        assert_eq!(command.get_args().last().unwrap(), "namespace-user-child");
        assert_eq!(command.get_envs().count(), 5);
        let mut bytes = Vec::new();
        assert!(emit_namespace_child("arbitrary", &mut bytes).is_err());
        assert!(bytes.is_empty());
        let mut never = Command::new("/__d9_namespace_must_never_start__");
        never.stdin(Stdio::null());
        assert!(capture_command(never, Instant::now() - Duration::from_secs(1)).is_err());
    }

    /**
     * Missing, invalid and oversized metadata cannot be converted into an observed disabled kernel switch.
     */
    #[test]
    fn unavailable_kernel_values_remain_distinct_from_observed_zero() {
        for input in [
            Err("not present".into()),
            Ok(vec![255]),
            Ok(vec![b'0'; NAMESPACE_METADATA_BYTES + 1]),
        ] {
            assert_eq!(
                namespace_metadata_value(input),
                json!({"state":"unavailable","value":null})
            );
        }
        assert_eq!(
            namespace_metadata_value(Ok(b"0\n".to_vec())),
            json!({"state":"observed","value":"0"})
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /**
     * Builds one pure generated fixture identity without selecting a host command or path.
     */
    fn input() -> ProbeInput {
        ProbeInput {
            protocol_version: 1,
            job_id: "unit-readiness".into(),
            nonce: "a".repeat(32),
            profile: "baseline".into(),
            profile_hash: BASELINE_HASH.into(),
            manifest_hash: "0".repeat(64),
            mode: "init".into(),
        }
    }

    /**
     * Actual mutation results drive positive/negative outcomes and every successful operation restores bytes.
     */
    #[test]
    fn same_uid_controls_restore_source_and_writable_negative_fails() {
        let directory = tempfile::tempdir().unwrap();
        let mut input = input();
        input.manifest_hash = initialize(directory.path(), &input).unwrap();
        input.mode = "filesystem-positive".into();
        let hash = input.manifest_hash.clone();
        let (passed, positive) = filesystem(directory.path(), &input, true).unwrap();
        assert!(passed);
        assert_eq!(positive["manifestAfter"], hash);
        let (passed, negative) = filesystem(directory.path(), &input, false).unwrap();
        assert!(!passed);
        assert_eq!(negative["createAllowed"], true);
        assert_eq!(verify_fixture(directory.path(), &input).unwrap(), hash);
        assert!(initialize(directory.path(), &input).is_err());
    }

    /**
     * Coherent-looking metadata cannot adopt changed source bytes, extra members or linked controls.
     */
    #[test]
    fn fixture_binding_rejects_changed_and_extra_files() {
        let directory = tempfile::tempdir().unwrap();
        let mut input = input();
        input.manifest_hash = initialize(directory.path(), &input).unwrap();
        input.mode = "filesystem".into();
        fs::write(directory.path().join("fixture.txt"), b"changed").unwrap();
        assert!(verify_fixture(directory.path(), &input).is_err());
        fs::write(
            directory.path().join("fixture.txt"),
            &fixture_contents(&input)["fixture.txt"],
        )
        .unwrap();
        fs::write(directory.path().join("unexpected"), b"generated extra").unwrap();
        assert!(verify_fixture(directory.path(), &input).is_err());
    }

    /**
     * Linux symbolic-link substitution never becomes an accepted regular generated source member.
     */
    #[cfg(unix)]
    #[test]
    fn linked_fixture_member_is_refused() {
        let directory = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        let mut input = input();
        input.manifest_hash = initialize(directory.path(), &input).unwrap();
        input.mode = "filesystem".into();
        let target = outside.path().join("sentinel");
        fs::write(&target, b"generated sentinel").unwrap();
        fs::remove_file(directory.path().join("fixture.txt")).unwrap();
        std::os::unix::fs::symlink(&target, directory.path().join("fixture.txt")).unwrap();
        assert!(verify_fixture(directory.path(), &input).is_err());
        assert_eq!(fs::read(target).unwrap(), b"generated sentinel");
    }

    /**
     * Expired and insufficient budgets are rejected before any executable can be launched.
     */
    #[test]
    fn exhausted_deadline_never_launches_a_child() {
        let expired = Instant::now() - Duration::from_millis(1);
        assert!(
            invoke(&["--version"], expired)
                .err()
                .unwrap()
                .contains("deadline")
        );
        assert!(
            cli_command(&["--version"], Instant::now() + Duration::from_millis(1))
                .err()
                .unwrap()
                .contains("reserve")
        );
    }

    /**
     * Multibyte streams are bounded as raw bytes, not Unicode characters, while excess is drained.
     */
    #[test]
    fn capture_retains_only_the_raw_byte_prefix() {
        let bytes = "漢🙂".repeat(MAX_STREAM).into_bytes();
        let expected = bytes[..MAX_STREAM].to_vec();
        let captured = drain(Cursor::new(bytes))
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert!(captured.truncated);
        assert_eq!(captured.bytes, expected);
    }

    /**
     * Malformed, oversized and duplicate trailing stdout cannot hide behind a valid final RPC response.
     */
    #[test]
    fn rpc_final_drain_rejects_tail_corruption_and_overflow() {
        let valid = b"{\"id\":3,\"result\":{}}\n";
        for tail in [
            b"not-json\n".to_vec(),
            b"{\"id\":3,\"result\":{}}\n".to_vec(),
            vec![b'x'; MAX_STREAM + 1],
            b"{}\n".to_vec(),
        ] {
            let mut bytes = valid.to_vec();
            bytes.extend(tail);
            let receiver = rpc_lines(Cursor::new(bytes));
            assert_eq!(
                receiver
                    .recv_timeout(Duration::from_secs(2))
                    .unwrap()
                    .unwrap()["id"],
                3
            );
            assert!(finish_rpc_output(&receiver, Instant::now() + Duration::from_secs(2)).is_err());
        }
        let receiver = rpc_lines(Cursor::new(valid.to_vec()));
        receiver
            .recv_timeout(Duration::from_secs(2))
            .unwrap()
            .unwrap();
        assert!(finish_rpc_output(&receiver, Instant::now() + Duration::from_secs(2)).is_ok());
    }

    /**
     * Nonzero fixed-command exits retain the observed diagnostic before any JSON parsing.
     */
    #[test]
    fn canary_nonzero_outcome_precedes_json_parsing() {
        let input = input();
        let mut report = report(&input);
        let response =
            json!({"exitCode":7,"stdout":"not JSON","stderr":"generated sandbox refusal"});
        let error = inspect_canary_response(&input, &response, &mut report).unwrap_err();
        assert!(error.contains("exitCode=7"));
        assert!(error.contains("generated sandbox refusal"));
        assert!(!error.contains("malformed"));
        assert_eq!(
            report.measurements["nestedCommandOutcome"]["stdoutBytes"],
            8
        );
        let stderr = "漢🙂".repeat(CANARY_DIAGNOSTIC_BYTES);
        let response = json!({"exitCode":9,"stdout":"","stderr":stderr});
        let _ = inspect_canary_response(&input, &response, &mut report);
        let prefix = report.measurements["nestedCommandOutcome"]["stderrPrefix"]
            .as_str()
            .unwrap();
        assert!(prefix.len() <= CANARY_DIAGNOSTIC_BYTES);
        assert!(stderr.starts_with(prefix));
    }

    /**
     * Successful malformed JSON and oversized per-pipe output remain distinct failed observations.
     */
    #[test]
    fn canary_successful_malformed_and_oversized_output_is_refused() {
        let input = input();
        let mut report = report(&input);
        let response = json!({"exitCode":0,"stdout":"not JSON","stderr":""});
        assert!(
            inspect_canary_response(&input, &response, &mut report)
                .unwrap_err()
                .contains("malformed JSON")
        );
        for field in ["stdout", "stderr"] {
            let mut response = json!({"exitCode":0,"stdout":"{}","stderr":""});
            response[field] = json!("x".repeat(CANARY_OUTPUT_BYTES + 1));
            assert!(
                inspect_canary_response(&input, &response, &mut report)
                    .unwrap_err()
                    .contains("output bound")
            );
        }
    }

    /**
     * The remount plan preserves covering-mount protections and rejects ambiguous or writable inputs.
     */
    #[test]
    fn remount_plan_preserves_flags_and_refuses_unverified_tables() {
        let table = "1 0 0:1 / / ro,nosuid,nodev,noexec,relatime - tmpfs tmpfs rw\n2 1 0:2 / /source ro,nosuid,nodev,noexec,noatime - tmpfs tmpfs rw\n";
        let plan = canary_mount_plan(table).unwrap();
        assert_eq!(
            plan[0],
            ("/source".into(), REMOUNT_BASE_FLAGS | 4 | 8 | 1024)
        );
        assert_eq!(
            plan[1],
            ("/".into(), REMOUNT_BASE_FLAGS | 4 | 8 | (1 << 21))
        );
        assert_eq!(plan[1], plan[2]);
        for bad in [
            table.replace("ro,", "rw,"),
            table.replace("ro,", "ro,ro,"),
            table.replace("noexec", "nosymfollow"),
            format!("{table}2 1 0:2 / /source ro - tmpfs tmpfs rw\n"),
            "malformed".into(),
            String::new(),
        ] {
            assert!(canary_mount_plan(&bad).is_err());
        }
        let unrelated = format!("{table}3 1 0:3 / /source-other rw,unknown - tmpfs tmpfs rw\n");
        assert_eq!(canary_mount_plan(&unrelated).unwrap(), plan);
    }

    /**
     * Builds bounded generated evidence; it never calls unshare or mount on the unit-test host.
     */
    fn remount_canary_fixture(input: &ProbeInput) -> Value {
        let attempts: Vec<_> = REMOUNT_PATHS
            .iter()
            .map(|path| {
                json!({"path":path,
            "mountPoint":if *path=="/source" {"/source"} else {"/"},
            "flags":REMOUNT_BASE_FLAGS|4|8,"denied":true,"errno":1})
            })
            .collect();
        json!({"type":"canary","marker":"D9_READ_ONLY_CANARY","nonce":input.nonce,
            "sourceRead":true,"sourceWriteDenied":true,"scratchWriteDenied":true,"outputWriteDenied":true,
            "remount":{"namespaceCreated":true,"namespaceErrno":0,"mountsUnchanged":true,"attempts":attempts}})
    }

    /**
     * Permission-class denials after namespace creation are required; unrelated errors are insufficient.
     */
    #[test]
    fn remount_canary_rejects_false_positive_denials() {
        let input = input();
        let good = remount_canary_fixture(&input);
        let mut report = report(&input);
        let response = |value: &Value| json!({"exitCode":0,"stdout":value.to_string(),"stderr":""});
        inspect_canary_response(&input, &response(&good), &mut report).unwrap();
        assert_eq!(report.checks["nestedSandbox"].state, "passed");
        for defect in [
            "namespace",
            "errno",
            "changed",
            "success",
            "unrelated-error",
            "flags",
            "readonly",
            "path",
            "point",
            "missing",
        ] {
            let mut bad = good.clone();
            match defect {
                "namespace" => bad["remount"]["namespaceCreated"] = json!(false),
                "errno" => bad["remount"]["namespaceErrno"] = json!(1),
                "changed" => bad["remount"]["mountsUnchanged"] = json!(false),
                "success" => {
                    bad["remount"]["attempts"][0]["denied"] = json!(false);
                    bad["remount"]["attempts"][0]["errno"] = json!(0);
                }
                "unrelated-error" => bad["remount"]["attempts"][0]["errno"] = json!(22),
                "flags" => {
                    bad["remount"]["attempts"][0]["flags"] =
                        json!(REMOUNT_BASE_FLAGS | (1_u64 << 63))
                }
                "readonly" => {
                    bad["remount"]["attempts"][0]["flags"] =
                        json!(REMOUNT_BASE_FLAGS | READONLY_MOUNT_FLAG)
                }
                "path" => bad["remount"]["attempts"][0]["path"] = json!("/tmp"),
                "point" => bad["remount"]["attempts"][0]["mountPoint"] = json!("/etc"),
                "missing" => {
                    bad["remount"]["attempts"].as_array_mut().unwrap().pop();
                }
                _ => unreachable!(),
            }
            assert!(
                inspect_canary_response(&input, &response(&bad), &mut report).is_err(),
                "{defect}"
            );
        }
    }

    /**
     * Strict typed frames reject unknown, duplicate and missing nested remount fields.
     */
    #[test]
    fn remount_canary_frames_are_strict() {
        let input = input();
        let good = remount_canary_fixture(&input);
        let mut unknown = good.clone();
        unknown["remount"]["attempts"][0]["unknown"] = Value::Null;
        let mut missing = good.clone();
        missing["remount"]
            .as_object_mut()
            .unwrap()
            .remove("namespaceErrno");
        let duplicate = good.to_string().replace(
            "\"namespaceCreated\":true",
            "\"namespaceCreated\":true,\"namespaceCreated\":true",
        );
        for bad in [unknown.to_string(), missing.to_string(), duplicate] {
            assert!(serde_json::from_str::<ReadOnlyCanary>(&bad).is_err());
        }
    }
}
