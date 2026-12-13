//! Fail-closed native analysis policy, supplied-context eligibility, and validated host outcomes.

use crate::{runner_process::Worker, runs::RunRecord};
use serde_json::{Value, json};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    thread,
    time::{Duration, Instant, SystemTime},
};

pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(600);
pub const MAX_TIMEOUT: Duration = DEFAULT_TIMEOUT;
pub const CLI_VERSION: &str = "0.162.1";
pub const POLICY_SCRIPT: &str = "scripts/Test-ReadOnlyAnalysisPolicy.ps1";
const PROBE_TIMEOUT: Duration = Duration::from_secs(90);
const MAX_PROBE_BYTES: usize = 64 * 1024;
const MAX_RESULT_BYTES: u64 = 8 * 1024 * 1024;
const MAX_DOCUMENT_BYTES: u64 = 1024 * 1024;
const FIXTURE_MARKER: &str = ".d9-test-fake-codex";
const POLL: Duration = Duration::from_millis(25);
const APPROVED_OVERRIDES: &[&str] = &[
    "project_root_markers=[]",
    "features.multi_agent=false",
    "features.apps=false",
    "features.plugins=false",
    "windows.sandbox=\"mxc\"",
];

/**
 * Retains executable identity so an upgrade cannot silently reuse an earlier policy proof.
 */
#[derive(Clone)]
struct Fingerprint {
    path: PathBuf,
    length: u64,
    modified: SystemTime,
}
impl Fingerprint {
    /**
     * Captures only public executable/asset metadata, never authentication or configuration contents.
     */
    fn capture(path: &Path) -> io::Result<Self> {
        crate::runner::reject_link(path)?;
        let metadata = fs::metadata(path)?;
        Ok(Self {
            path: path.to_owned(),
            length: metadata.len(),
            modified: metadata.modified()?,
        })
    }
    /**
     * Invalidates cached proof when an executable or its policy input changes.
     */
    fn unchanged(&self) -> bool {
        fs::metadata(&self.path).is_ok_and(|metadata| {
            metadata.len() == self.length && metadata.modified().ok() == Some(self.modified)
        })
    }
}

/**
 * Cached model-free policy result; no browser request can turn an unavailable gate into ready.
 */
pub(crate) struct Runtime {
    pub configured: bool,
    pub reason: String,
    pub cli_version: String,
    pub auth_status: String,
    pub codex: Option<PathBuf>,
    pub isolation_arguments: Vec<String>,
    pub timeout: Duration,
    pub fixture: bool,
    fingerprints: Vec<Fingerprint>,
}
impl Runtime {
    /**
     * Supplies an actionable unavailable result without invoking a CLI or reading personal files.
     */
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self {
            configured: false,
            reason: reason.into(),
            cli_version: String::new(),
            auth_status: "unknown".into(),
            codex: None,
            isolation_arguments: Vec::new(),
            timeout: DEFAULT_TIMEOUT,
            fixture: false,
            fingerprints: Vec::new(),
        }
    }
    /**
     * Runs the fixed model-free policy script inside a bounded, owned process tree once at startup.
     */
    pub fn probe(
        data: &Path,
        powershell: &Path,
        bundle: &Path,
        codex: &Path,
        timeout: Duration,
    ) -> Self {
        let mut runtime = Self::unavailable("Read-only analysis policy has not been established.");
        runtime.configured = true;
        runtime.timeout = timeout;
        if timeout.is_zero() || timeout > MAX_TIMEOUT {
            runtime.reason =
                "Set D9_ANALYSIS_TIMEOUT_SECONDS to a value from 1 through 600.".into();
            return runtime;
        }
        if !codex.is_absolute()
            || !codex.is_file()
            || codex
                .extension()
                .is_none_or(|value| !value.eq_ignore_ascii_case("exe"))
        {
            runtime.reason="Set D9_CODEX_PATH to an absolute native codex.exe, not a PowerShell/npm shim.".into();
            return runtime;
        }
        let result = (|| -> io::Result<Value> {
            crate::runner::reject_link(data)?;
            let folder = tempfile::Builder::new()
                .prefix("d9-analysis-policy-")
                .tempdir_in(data)?;
            let args = vec![
                "-NoLogo".into(),
                "-NoProfile".into(),
                "-NonInteractive".into(),
                "-ExecutionPolicy".into(),
                "Bypass".into(),
                "-File".into(),
                bundle.join(POLICY_SCRIPT).to_string_lossy().into_owned(),
                "-CodexPath".into(),
                codex.to_string_lossy().into_owned(),
                "-ProbeRoot".into(),
                folder.path().to_string_lossy().into_owned(),
            ];
            let mut worker = Worker::spawn(powershell, &args, folder.path())?;
            let stdout = capture(
                worker
                    .stdout
                    .take()
                    .ok_or_else(|| io::Error::other("Missing policy stdout"))?,
            );
            let stderr = capture(
                worker
                    .stderr
                    .take()
                    .ok_or_else(|| io::Error::other("Missing policy stderr"))?,
            );
            let deadline = Instant::now() + PROBE_TIMEOUT;
            let status = loop {
                match worker.try_wait() {
                    Ok(Some(code)) => break Ok(code),
                    Ok(None) if Instant::now() < deadline => thread::sleep(POLL),
                    Ok(None) => {
                        break Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "The model-free read-only policy probe timed out",
                        ));
                    }
                    Err(error) => break Err(error),
                }
            };
            let cleanup = worker.terminate();
            drop(worker);
            let output = stdout.join();
            let private_errors = stderr.join();
            let output = output.map_err(|_| io::Error::other("Policy output capture failed"))??;
            let _private_errors = private_errors
                .map_err(|_| io::Error::other("Policy diagnostic capture failed"))??;
            cleanup?;
            if status? != 0 {
                return Err(io::Error::other(
                    "The model-free read-only policy probe failed. Check the configured CLI and managed policy.",
                ));
            }
            serde_json::from_slice(&output).map_err(io::Error::other)
        })();
        match result {
            Ok(report) => {
                runtime.cli_version = report["cliVersion"]
                    .as_str()
                    .unwrap_or_default()
                    .chars()
                    .take(64)
                    .collect();
                runtime.auth_status = match report["authStatus"].as_str() {
                    Some("configured") => "configured",
                    Some("unavailable") => "unavailable",
                    _ => "unknown",
                }
                .into();
                runtime.reason = report["reason"]
                    .as_str()
                    .unwrap_or("The read-only policy probe did not provide a result.")
                    .chars()
                    .take(2000)
                    .collect();
                if report["ready"] != true
                    || runtime.cli_version != CLI_VERSION
                    || runtime.auth_status != "configured"
                {
                    return runtime;
                }
                let Some(arguments) = report["isolationArguments"].as_array().and_then(|values| {
                    values
                        .iter()
                        .map(|value| value.as_str().map(str::to_owned))
                        .collect::<Option<Vec<_>>>()
                }) else {
                    runtime.reason =
                        "The policy probe returned an invalid isolation contract.".into();
                    return runtime;
                };
                if !valid_isolation_arguments(&arguments) {
                    runtime.reason="The policy probe did not establish the approved configuration-isolation contract.".into();
                    return runtime;
                }
                runtime.isolation_arguments = arguments;
                let inputs = [
                    codex.to_owned(),
                    powershell.to_owned(),
                    bundle.join("bundle-manifest.json"),
                    bundle.join(POLICY_SCRIPT),
                    bundle.join("scripts/Start-AgentsTeam.ps1"),
                    bundle.join("scripts/CodexEnvironment.ps1"),
                ];
                match inputs.iter().map(|input| Fingerprint::capture(input)).collect::<io::Result<Vec<_>>>() {
                    Ok(fingerprints) => { runtime.fingerprints=fingerprints; runtime.codex=Some(codex.to_owned()); runtime.reason="Read-only analysis is available. Authentication is configured; provider/model access remains unverified until an explicit analysis request.".into(); },
                    Err(_) => runtime.reason="The read-only policy inputs could not be identified. Restart after repairing the configured paths.".into(),
                }
            }
            Err(error) => runtime.reason = format!("Read-only analysis is unavailable: {error}"),
        }
        runtime
    }
    /**
     * Enables only an explicitly guarded fake native CLI through a trusted Rust test constructor.
     */
    pub fn fixture(codex: PathBuf, timeout: Duration) -> Self {
        let marker = codex.parent().map(|parent| parent.join(FIXTURE_MARKER));
        if !codex.is_file()
            || marker.is_none_or(|marker| !marker.is_file())
            || timeout.is_zero()
            || timeout > MAX_TIMEOUT
        {
            return Self::unavailable(
                "The trusted analysis fixture requires a marked fake native CLI and a bounded deadline.",
            );
        }
        Self {
            configured: true,
            reason:
                "Trusted deterministic native analysis fixture; no provider request is configured."
                    .into(),
            cli_version: CLI_VERSION.into(),
            auth_status: "configured".into(),
            codex: Some(codex),
            isolation_arguments: vec![
                "-c".into(),
                "project_root_markers=[]".into(),
                "-c".into(),
                "features.multi_agent=false".into(),
            ],
            timeout,
            fixture: true,
            fingerprints: Vec::new(),
        }
    }
    /**
     * Uses cached proof only while its executable and policy inputs still match.
     */
    pub fn available(&self) -> bool {
        self.codex.is_some() && self.fingerprints.iter().all(Fingerprint::unchanged)
    }
    /**
     * Explains why a prior successful proof is no longer usable without starting another probe on polling.
     */
    pub fn current_reason(&self) -> String {
        if self.codex.is_some() && !self.available() {
            "The configured CLI or read-only policy inputs changed. Restart d9 Flow to establish readiness again.".into()
        } else {
            self.reason.clone()
        }
    }
    /**
     * Materializes sanitized proof metadata for the fixed inner runner, never credentials or personal config.
     */
    pub fn manifest(&self) -> Value {
        json!({"ready":self.available(),"cliVersion":self.cli_version,"authStatus":self.auth_status,"codexPath":self.codex,"isolationArguments":self.isolation_arguments,"fixture":self.fixture})
    }
}

/**
 * Allows only fixed configuration controls; no sandbox/approval/executable override can pass through.
 */
fn valid_isolation_arguments(arguments: &[String]) -> bool {
    !arguments.is_empty()
        && arguments.len().is_multiple_of(2)
        && arguments
            .as_chunks::<2>()
            .0
            .iter()
            .all(|pair| pair[0] == "-c" && APPROVED_OVERRIDES.contains(&pair[1].as_str()))
        && arguments
            .iter()
            .any(|value| value == "project_root_markers=[]")
        && arguments
            .iter()
            .any(|value| value == "features.multi_agent=false")
}

/**
 * Drains both probe streams concurrently while retaining only bounded metadata in memory.
 */
fn capture(mut stream: Box<dyn Read + Send>) -> thread::JoinHandle<io::Result<Vec<u8>>> {
    thread::spawn(move || {
        let mut retained = Vec::new();
        let mut buffer = [0u8; 8192];
        let mut overflow = false;
        loop {
            let count = stream.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            let length = count.min(MAX_PROBE_BYTES.saturating_sub(retained.len()));
            retained.extend_from_slice(&buffer[..length]);
            overflow |= length < count;
        }
        if overflow {
            Err(io::Error::other(
                "Policy probe output exceeded its metadata limit",
            ))
        } else {
            Ok(retained)
        }
    })
}

/**
 * Requires supplied text and keeps the owned process cwd outside the selected source checkout.
 */
pub(crate) fn eligibility(run: &RunRecord, data: &Path) -> Result<(), String> {
    if run.ticket_text.trim().is_empty() && run.custom_prompt.trim().is_empty() {
        return Err("Add Ticket details or a Custom prompt before analyzing. A Jira URL alone does not fetch issue contents.".into());
    }
    let project = fs::canonicalize(&run.project_root).map_err(
        |_| "The selected project folder is unavailable. Update this run before analyzing.",
    )?;
    let data =
        fs::canonicalize(data).map_err(|_| "The independent run-data folder is unavailable.")?;
    if data.starts_with(project) {
        return Err("Choose an independent D9_DATA_DIR outside the selected project before real analysis.".into());
    }
    // The native launcher has a Codex-only isolation proof. A saved preference is
    // not authority to forward a run or its captured data to another provider.
    validate_agent_providers(&run.agent_snapshot)?;
    for id in ["orchestrator", "ba-analyst"] {
        let configuration = run
            .agent_snapshot
            .iter()
            .find(|configuration| configuration.agent.id == id)
            .ok_or_else(|| {
                "A required captured analysis agent is missing. Recreate this run.".to_owned()
            })?;
        if !configuration.reasoning_effort.is_empty() && configuration.model.is_empty() {
            return Err("A captured reasoning override requires an explicit model.".into());
        }
    }
    Ok(())
}

fn validate_agent_providers(agents: &[crate::agents::AgentConfiguration]) -> Result<(), String> {
    if agents.iter().any(|agent| agent.provider != crate::agents::AgentProvider::Codex || agent.connection_id.is_some()) {
        return Err("This run captures an agent with a provider that does not yet have a verified isolated runner. No provider request was sent.".into());
    }
    Ok(())
}

#[cfg(test)]
mod provider_gate_tests {
    use super::*;
    #[test]
    fn non_codex_captured_provider_is_rejected_before_dispatch() {
        let mut agent = crate::agents::AgentConfiguration::default();
        assert!(validate_agent_providers(&[agent.clone()]).is_ok());
        agent.provider = crate::agents::AgentProvider::AnthropicApi;
        assert!(validate_agent_providers(&[agent]).unwrap_err().contains("No provider request was sent"));
        let mut connection_bound = crate::agents::AgentConfiguration::default();
        connection_bound.connection_id = Some("0123456789abcdef0123456789abcdef".into());
        assert!(validate_agent_providers(&[connection_bound]).is_err());
    }
}

/**
 * Opens only a regular, unlinked owned output and enforces its bound before parsing JSON.
 */
fn result_bytes(folder: &Path, relative: &str, limit: u64) -> io::Result<Vec<u8>> {
    let mut current = folder.to_owned();
    crate::runner::reject_link(&current)?;
    for part in relative.split('/') {
        current.push(part);
        crate::runner::reject_link(&current)?;
    }
    if !current.is_file() || fs::metadata(&current)?.len() > limit {
        return Err(io::Error::other(
            "Analysis output is missing or exceeds its limit",
        ));
    }
    let mut bytes = Vec::new();
    File::open(current)?
        .take(limit + 1)
        .read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > limit {
        return Err(io::Error::other(
            "Analysis output is empty or exceeds its limit",
        ));
    }
    Ok(bytes)
}

/**
 * Distinguishes validated analysis outcomes from successful process exit or simulated artifacts.
 */
pub(crate) fn outcome(folder: &Path, key: &str) -> io::Result<(String, String)> {
    let state: Value =
        serde_json::from_slice(&result_bytes(folder, "state.json", MAX_RESULT_BYTES)?)?;
    let workflow: Value =
        serde_json::from_slice(&result_bytes(folder, "workflow.json", MAX_RESULT_BYTES)?)?;
    if state["ticketKey"] != key || state["mode"] != "AnalyzeOnly" || workflow["dryRun"] != false {
        return Err(io::Error::other(
            "Analysis output identity or execution mode is invalid",
        ));
    }
    let status = workflow["status"].as_str().unwrap_or_default();
    let outcome = match status {
        "analysis-ready" => "ready",
        "waiting-for-input" => "needs-user-input",
        "blocked" | "environment-blocked" => "blocked",
        "no-action-needed" => "no-action-needed",
        "failed" => "failed",
        _ => {
            return Err(io::Error::other(
                "Analysis did not produce a validated terminal outcome",
            ));
        }
    };
    let mut accepted = 0;
    for relative in [
        "analysis/orchestrator-intake.json",
        "analysis/ba-analysis.json",
        "assignments/orchestrator-decision.json",
    ] {
        if folder.join(relative).is_file() {
            let artifact: Value =
                serde_json::from_slice(&result_bytes(folder, relative, MAX_RESULT_BYTES)?)?;
            if artifact["ticketKey"] != key {
                return Err(io::Error::other(
                    "An analysis stage returned a different ticket identity",
                ));
            }
            accepted += 1;
        }
    }
    if accepted == 0 {
        return Err(io::Error::other(
            "Analysis returned no validated stage artifact",
        ));
    }
    if outcome == "ready" {
        if accepted != 3 {
            return Err(io::Error::other(
                "Ready analysis is missing a required stage artifact",
            ));
        }
        for relative in [
            "analysis/requirements.md",
            "analysis/requirement-summary.md",
            "analysis/scope-map.md",
            "analysis/implementation-plan.md",
            "analysis/checklist.md",
            "analysis/open-questions.md",
            "analysis/specification.md",
        ] {
            let _ = result_bytes(folder, relative, MAX_DOCUMENT_BYTES)?;
        }
    }
    let message = match outcome {
        "ready" => {
            "Analysis artifacts are ready for review. No source edits or implementation ran."
        }
        "needs-user-input" => {
            "Analysis needs your input. Review its saved questions and provide context before starting a new attempt."
        }
        "no-action-needed" => {
            "Analysis proposes no implementation work. Review its evidence; this is not automatic acceptance."
        }
        "blocked" => {
            "Analysis was blocked. Inspect its saved analysis artifacts and bounded diagnostics."
        }
        _ => "Analysis reported a failure. Inspect its saved diagnostics.",
    };
    Ok((outcome.into(), message.into()))
}
