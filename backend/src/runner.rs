//! Opt-in native execution supervision, durable attempt identities, and isolated legacy runner input.

use crate::{
    runner_process::Worker,
    runs::RunRecord,
    storage::{Store, StoreError},
    workflow_simulation,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

pub const MAX_ATTEMPTS: usize = 1000;
pub const BUNDLE_VERSION: &str = "phase4b-1";
const MAX_LOG_BYTES: usize = 1024 * 1024;
const MAX_MANIFEST_BYTES: u64 = 16 * 1024;
const BUNDLE_MANIFEST: &str = "bundle-manifest.json";
const POLL_INTERVAL: Duration = Duration::from_millis(50);
const SHUTDOWN_POLLS: usize = 100;
const BUNDLE_FILES: &[&str] = &[
    "scripts/Start-AgentsTeam.ps1",
    "scripts/CodexOutputSchema.ps1",
    "scripts/RunApproval.ps1",
    "scripts/CodexEnvironment.ps1",
    "scripts/RunChecks.ps1",
    "scripts/Reject-Codex.ps1",
    "scripts/Test-ReadOnlyAnalysisPolicy.ps1",
    "prompts/00-shared-contract.md",
    "prompts/ticket-fetcher.md",
    "prompts/orchestrator.md",
    "prompts/ba-analyst.md",
    "schemas/ticket-fetch.schema.json",
    "schemas/orchestrator-decision.schema.json",
    "schemas/ba-analysis.schema.json",
];

/**
 * Accepts only explicit analysis/simulation intent; unknown execution parameters are rejected.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StartRequest {
    pub action: String,
    pub dry_run: bool,
    pub confirm_code_changes: bool,
    pub expected_updated_at: String,
    pub request_id: String,
}

/**
 * Requires the opaque execution identity returned by this server for cancellation.
 */
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CancelRequest {
    pub execution_id: String,
}

/**
 * Describes owned process lifecycle and independently validated analysis outcomes.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Execution {
    pub execution_id: String,
    /**
     * New attempts declare their intent; older missing-kind simulation records remain readable.
     */
    #[serde(default)]
    pub kind: Option<String>,
    pub dry_run: bool,
    /**
     * Missing values identify legacy native attempts; new broker attempts declare their executor.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub executor: Option<String>,
    /**
     * Retains active ownership until exact Docker daemon cleanup is acknowledged.
     */
    #[serde(default)]
    pub cleanup_pending: bool,
    /**
     * Validated business result, separate from the worker process lifecycle.
     */
    #[serde(default)]
    pub analysis_outcome: Option<String>,
    #[serde(default)]
    pub analysis_message: String,
    pub state: String,
    pub started_at: String,
    pub ended_at: Option<String>,
    pub exit_code: Option<i32>,
    pub diagnostic: String,
}
impl Execution {
    /**
     * Recognizes legacy simulation intent while rejecting inconsistent or unknown persisted kinds.
     */
    pub fn recognized_kind(&self) -> Option<&str> {
        match (self.kind.as_deref(), self.dry_run) {
            (Some("simulation"), true) | (None, true) => Some("simulation"),
            (Some("analysis"), false) => Some("analysis"),
            _ => None,
        }
    }
    /**
     * Identifies the local model-free executor without treating unknown persisted intents as owned.
     */
    pub(crate) fn is_workflow_simulation(&self) -> bool {
        self.executor.as_deref() == Some(workflow_simulation::EXECUTOR)
            && self.recognized_kind() == Some("simulation")
    }

    /**
     * Keeps active or unrecognized ownership reserved until reconciled.
     */
    pub fn active(&self) -> bool {
        self.cleanup_pending
            || self
                .executor
                .as_deref()
                .is_some_and(|kind| !matches!(kind, "native" | "docker-broker") && !self.is_workflow_simulation())
            || matches!(self.state.as_str(), "starting" | "running" | "cancelling")
    }
}

/**
 * Retains original idempotency inputs beside an attempt's durable lifecycle summary.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExecutionAttempt {
    pub execution: Execution,
    pub request: StartRequest,
    /**
     * Private additive fixed-worker ownership, never part of the public execution DTO.
     */
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub broker: Option<crate::broker::BrokerAttempt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) workflow_report: Option<workflow_simulation::Report>,
}

impl ExecutionAttempt {
    /**
     * Keeps unknown external ownership and unproved terminal Docker cleanup locked without guessing.
     */
    pub fn ownership_active(&self) -> bool {
        if self.execution.active() {
            return true;
        }
        match self.execution.executor.as_deref() {
            None | Some("native") => self.broker.is_some(),
            Some(workflow_simulation::EXECUTOR) => self.broker.is_some() || !self.execution.is_workflow_simulation(),
            Some("docker-broker") => {
                let Some(m) = self.broker.as_ref().filter(|m| m.recognized()) else {
                    return true;
                };
                if !self.execution.dry_run
                    || self.execution.recognized_kind() != Some("simulation")
                    || !matches!(
                        self.execution.state.as_str(),
                        "completed" | "failed" | "cancelled" | "interrupted"
                    )
                {
                    return true;
                }
                if m.lease_id.is_none() {
                    return self.execution.state == "completed";
                }
                m.cleanup_hash.as_ref().is_none_or(|v| {
                    v.len() != 64
                        || !v
                            .bytes()
                            .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
                }) || m
                    .cleanup_request_id
                    .as_ref()
                    .is_none_or(|v| !crate::domain::valid_id(v))
                    || m.cleanup_reason.as_deref().is_none_or(|v| {
                        !matches!(v, "completed" | "failed" | "cancelled" | "interrupted")
                    })
                    || self.execution.ended_at.is_none()
            }
            _ => true,
        }
    }
}

/**
 * Reads opt-in native worker paths and deadlines without consulting personal credentials or config.
 */
#[derive(Clone, Debug)]
pub struct RunnerSettings {
    pub enabled: bool,
    /**
     * Opts into the in-process model-free custom workflow simulator.
     */
    pub workflow_simulation_enabled: bool,
    pub powershell_path: Option<PathBuf>,
    pub bundle_root: Option<PathBuf>,
    pub analysis_enabled: bool,
    pub codex_path: Option<PathBuf>,
    pub analysis_timeout: Duration,
    /**
     * Generated private broker pairing file, never an executable or personal credential.
     */
    pub broker_key_file: Option<PathBuf>,
}
impl Default for RunnerSettings {
    /**
     * Keeps both worker kinds opt-in and bounds real analysis to ten minutes.
     */
    fn default() -> Self {
        Self {
            enabled: false,
            workflow_simulation_enabled: false,
            powershell_path: None,
            bundle_root: None,
            analysis_enabled: false,
            codex_path: None,
            analysis_timeout: crate::analysis::DEFAULT_TIMEOUT,
            broker_key_file: None,
        }
    }
}
impl RunnerSettings {
    /**
     * Loads opt-in process configuration once at native server startup.
     */
    pub fn from_env() -> Self {
        Self {
            broker_key_file: std::env::var_os("D9_WORKER_BROKER_KEY_FILE")
                .filter(|v| !v.is_empty())
                .map(PathBuf::from),
            analysis_enabled: std::env::var("D9_ANALYSIS_ENABLED")
                .is_ok_and(|value| value.eq_ignore_ascii_case("true") || value == "1"),
            codex_path: std::env::var_os("D9_CODEX_PATH")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            analysis_timeout: std::env::var("D9_ANALYSIS_TIMEOUT_SECONDS")
                .ok()
                .map(|value| {
                    value
                        .parse::<u64>()
                        .map(Duration::from_secs)
                        .unwrap_or(Duration::ZERO)
                })
                .unwrap_or(crate::analysis::DEFAULT_TIMEOUT),
            workflow_simulation_enabled: std::env::var("D9_WORKFLOW_SIMULATION_ENABLED")
                .is_ok_and(|value| value.eq_ignore_ascii_case("true") || value == "1"),
            enabled: std::env::var("D9_SIMULATION_ENABLED")
                .is_ok_and(|value| value.eq_ignore_ascii_case("true") || value == "1"),
            powershell_path: std::env::var_os("D9_POWERSHELL_PATH")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
            bundle_root: std::env::var_os("D9_RUNNER_BUNDLE_ROOT")
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        }
    }
}

/**
 * Keeps trusted fixture construction outside every environment variable and HTTP request boundary.
 */
enum Launch {
    Disabled,
    Native {
        executable: PathBuf,
        bundle: PathBuf,
    },
    Fixture {
        executable: PathBuf,
        args: Vec<String>,
    },
}

/**
 * An in-memory cancellation token is proof of current process ownership, never a persisted PID.
 */
struct Active {
    key: String,
    id: String,
    cancel: Arc<AtomicBool>,
}

/**
 * Owns one worker globally; monitor threads do not retain this object, so dropping it requests cleanup.
 */
pub struct RunnerSupervisor {
    /**
     * Optional authenticated Docker SAMPLE ownership coordinator.
     */
    broker: Option<Arc<crate::broker::Coordinator>>,
    store: Arc<Store>,
    launch: Launch,
    reason: String,
    simulation_enabled: bool,
    workflow_simulation_enabled: bool,
    analysis: crate::analysis::Runtime,
    active: Arc<Mutex<Option<Active>>>,
    fault: Arc<Mutex<Option<String>>>,
    stopping: AtomicBool,
}
impl RunnerSupervisor {
    /**
     * Creates a disabled supervisor while reconciling incomplete attempts from a prior server.
     */
    pub fn disabled(store: Arc<Store>) -> Arc<Self> {
        Self::new(store, RunnerSettings::default())
    }

    /**
     * Enables native Windows modes only with explicit PowerShell and allowlisted bundle inputs.
     */
    pub fn new(store: Arc<Store>, settings: RunnerSettings) -> Arc<Self> {
        if let Some(path) = settings.broker_key_file.clone() {
            let broker = crate::broker::Coordinator::new(
                store.clone(),
                Some(path),
                settings.enabled || settings.analysis_enabled,
            );
            return Self::build_broker(store, broker, settings.workflow_simulation_enabled);
        }
        let (launch, reason) = if !settings.enabled && !settings.analysis_enabled {
            (
                Launch::Disabled,
                "Native execution is disabled. Start with -Simulation or -Analysis to opt in."
                    .into(),
            )
        } else if !cfg!(windows) {
            (Launch::Disabled, "Execution currently requires native Windows. Docker/Linux execution is unavailable.".into())
        } else {
            match settings.powershell_path.clone().zip(settings.bundle_root.clone()) {
                Some((executable,bundle)) if executable.is_absolute() && executable.is_file() && validate_bundle(&bundle).is_ok() => (Launch::Native { executable,bundle }, "Native simulation is available; analysis uses its separate read-only policy gate.".into()),
                _ => (Launch::Disabled,"Set D9_POWERSHELL_PATH and D9_RUNNER_BUNDLE_ROOT to complete existing native runtime paths, then restart.".into()),
            }
        };
        let analysis = if !settings.analysis_enabled {
            crate::analysis::Runtime::unavailable(
                "Real analysis is disabled. Start the native app with -Analysis to opt in.",
            )
        } else if let (Launch::Native { executable, bundle }, Some(codex)) =
            (&launch, settings.codex_path.as_ref())
        {
            crate::analysis::Runtime::probe(
                store.data_directory(),
                executable,
                bundle,
                codex,
                settings.analysis_timeout,
            )
        } else {
            crate::analysis::Runtime::unavailable(
                "Real analysis requires native Windows, a complete runner bundle, and D9_CODEX_PATH pointing to the compatible native codex.exe.",
            )
        };
        Self::build(store, launch, reason, settings.enabled, settings.workflow_simulation_enabled, analysis)
    }

    /**
     * Constructs an explicitly trusted simulation fixture, never selected by environment or HTTP.
     */
    pub fn fixture(store: Arc<Store>, executable: PathBuf, args: Vec<String>) -> Arc<Self> {
        Self::build(
            store,
            Launch::Fixture { executable, args },
            "Trusted deterministic simulation fixture; no live agent is configured.".into(),
            true,
            false,
            crate::analysis::Runtime::unavailable(
                "This simulation fixture does not enable real analysis.",
            ),
        )
    }

    /**
     * Exercises the production PowerShell/inner-CLI path with an explicitly marked fake native CLI.
     * This trusted Rust-only factory is never reachable from production environment or request JSON.
     */
    pub fn analysis_fixture(
        store: Arc<Store>,
        powershell: PathBuf,
        bundle: PathBuf,
        fake_codex: PathBuf,
        deadline: Duration,
    ) -> Arc<Self> {
        let analysis = crate::analysis::Runtime::fixture(fake_codex, deadline);
        let launch = if cfg!(windows)
            && powershell.is_absolute()
            && powershell.is_file()
            && validate_bundle(&bundle).is_ok()
        {
            Launch::Native {
                executable: powershell,
                bundle,
            }
        } else {
            Launch::Disabled
        };
        Self::build(
            store,
            launch,
            "Trusted deterministic native worker fixture.".into(),
            true,
            false,
            analysis,
        )
    }

    /**
     * Reconciles durable ownership before advertising execution availability.
     */
    fn build(
        store: Arc<Store>,
        launch: Launch,
        reason: String,
        simulation_enabled: bool,
        workflow_simulation_enabled: bool,
        analysis: crate::analysis::Runtime,
    ) -> Arc<Self> {
        let fault=store.recover_executions().err().map(|_| "Interrupted execution recovery could not be saved. Repair storage and restart before executing.".into());
        Arc::new(Self {
            broker: None,
            store,
            launch,
            reason,
            simulation_enabled,
            workflow_simulation_enabled,
            analysis,
            active: Arc::new(Mutex::new(None)),
            fault: Arc::new(Mutex::new(fault)),
            stopping: AtomicBool::new(false),
        })
    }

    /**
     * Installs fixed Docker simulation coordination without enabling native or real execution.
     */
    fn build_broker(store: Arc<Store>, broker: Arc<crate::broker::Coordinator>, workflow_simulation_enabled: bool) -> Arc<Self> {
        let fault = store
            .recover_executions()
            .err()
            .map(|_| "Docker ownership recovery could not be persisted.".into());
        store.set_broker_configured(broker.configured());
        Arc::new(Self {
            store,
            broker: Some(broker),
            launch: Launch::Disabled,
            reason: "Docker SAMPLE only.".into(),
            simulation_enabled: false,
            workflow_simulation_enabled,
            analysis: crate::analysis::Runtime::unavailable(
                "Real analysis remains disabled for Docker SAMPLE workers.",
            ),
            active: Arc::new(Mutex::new(None)),
            fault: Arc::new(Mutex::new(fault)),
            stopping: AtomicBool::new(false),
        })
    }
    /**
     * Supplies a generated fixed policy to trusted Rust boundary fixtures only.
     */
    pub fn broker_fixture(store: Arc<Store>, capability: &str, image: &str) -> Arc<Self> {
        let broker = crate::broker::Coordinator::fixture(store.clone(), capability, image);
        Self::build_broker(store, broker, false)
    }
    /**
     * Selects a fixed v2 pipeline only for deterministic Rust tests with no environment override.
     */
    pub fn analysis_broker_fixture(
        store: Arc<Store>,
        capability: &str,
        image: &str,
        scenario: crate::analysis_worker::Scenario,
    ) -> Arc<Self> {
        let broker = crate::broker::Coordinator::analysis_fixture(
            store.clone(),
            capability,
            image,
            scenario,
        );
        Self::build_broker(store, broker, false)
    }
    /**
     * Returns the private control plane only to authenticated route adapters.
     */
    pub fn broker(&self) -> Option<&Arc<crate::broker::Coordinator>> {
        self.broker.as_ref()
    }

    /**
     * Reports capability honestly, including platform, configuration, and persistence failures.
     */
    pub(crate) fn workflow_simulation_configured(&self) -> bool {
        self.workflow_simulation_enabled
    }

    /**
     * Reports independent availability for standard execution and offline workflow simulation.
     */
    pub fn runtime(&self) -> Value {
        let fault = self.fault.lock().ok().and_then(|value| value.clone());
        let workflow_ready = self.workflow_simulation_enabled && fault.is_none() && !self.stopping.load(Ordering::Acquire);
        if let Some(broker) = &self.broker {
            let status = broker.runtime();
            let ready = status["ready"] == true
                && fault.is_none()
                && !self.stopping.load(Ordering::Acquire);
            return json!({"platform":std::env::consts::OS,"configured":broker.configured(),"executor":"docker-broker","broker":status,"dryRunAvailable":ready,"workflowSimulationAvailable":workflow_ready,"analysisAvailable":false,"analysisReason":"Real analysis remains disabled for Docker SAMPLE workers.","implementationAvailable":false,"liveExecutionAvailable":false,"supportsCancellation":true,"maxConcurrentRuns":1,"effectiveWorkerLimit":1,"bundleVersion":BUNDLE_VERSION,"reason":fault.unwrap_or_else(||status["reason"].as_str().unwrap_or_default().into())});
        }

        let native = !matches!(self.launch, Launch::Disabled)
            && fault.is_none()
            && !self.stopping.load(Ordering::Acquire);
        let analysis_available = native && self.analysis.available();
        json!({"platform":std::env::consts::OS,"executor":"native","configured":!matches!(self.launch,Launch::Disabled),"dryRunAvailable":native && self.simulation_enabled,"workflowSimulationAvailable":workflow_ready,
            "analysisAvailable":analysis_available,"analysisReason":fault.clone().unwrap_or_else(|| self.analysis.current_reason()),"analysisConfigured":self.analysis.configured,
            "analysisAuthStatus":self.analysis.auth_status,"analysisCliVersion":self.analysis.cli_version,
            "implementationAvailable":false,"liveExecutionAvailable":analysis_available,"supportsCancellation":native,"maxConcurrentRuns":1,"effectiveWorkerLimit":1,
            "bundleVersion":BUNDLE_VERSION,"reason":fault.unwrap_or_else(|| if self.simulation_enabled {self.reason.clone()} else {"Simulation is disabled. Start the native app with -Simulation to opt in.".into()})})
    }

    /**
     * Adds runtime and current ownership gates to an existing compatible run list/detail object.
     */
    pub fn decorate(&self, mut run: Value) -> Value {
        let active = run["isActive"].as_bool().unwrap_or(false);
        let custom = run["workflowId"].as_str().is_some_and(|id| !id.is_empty());
        let supported = !custom && (self.broker.is_none() || run["source"] == "Manual")
            && matches!(run["mode"].as_str(), Some("AnalyzeOnly" | "FullFlow"));
        let record = run["ticketKey"]
            .as_str()
            .ok_or_else(|| "Run identity is missing.".to_owned())
            .and_then(|key| {
                self.store
                    .run_record(key)
                    .map_err(|_| "The run is unavailable.".to_owned())
            });
        let known = record.as_ref().is_ok_and(known_execution_history);
        let repository_plan = record.as_ref().is_ok_and(|run| !run.repository_targets.is_empty());
        let runtime = self.runtime();
        let full_plan = runtime["workflowSimulationAvailable"] == true
            && record.as_ref().is_ok_and(crate::full_workflow_plan::selected);
        let available = if custom || full_plan { runtime["workflowSimulationAvailable"] == true } else { runtime["dryRunAvailable"] == true };
        let busy = self.active.lock().map_or(true, |slot| slot.is_some())
            || self.store.broker_records().map_or(true, |runs| {
                runs.iter()
                    .any(|run| run.executions.iter().any(|a| a.ownership_active()))
            });
        let reason = if !known {
            "This execution record has an unknown intent. Recreate the run before executing.".into()
        } else if active {
            "An execution is active. Cancel it before editing or deleting this run.".to_owned()
        } else if repository_plan && !custom {
            crate::runs::REPOSITORY_PLAN_ONLY.into()
        } else if custom && !available {
            workflow_simulation::DISABLED.into()
        } else if !custom && !full_plan && !supported {
            "Only standard AnalyzeOnly and FullFlow runs are supported.".into()
        } else if !available {
            runtime["reason"].as_str().unwrap_or_default().into()
        } else if busy {
            "Another execution is active. Wait for it to finish or cancel it.".into()
        } else if run["execution"]["state"] == workflow_simulation::DEPLOYMENT_PENDING && run["outputsStale"] == false {
            "Waiting for manual deployment confirmation.".into()
        } else if custom || full_plan {
            workflow_simulation::READY.into()
        } else {
            self.reason.clone()
        };
        let eligibility = record
            .clone()
            .and_then(|record| crate::analysis::eligibility(&record, self.store.data_directory()));
        let analyze_reason = if repository_plan {
            reason.clone()
        } else if custom {
            workflow_simulation::REAL_UNAVAILABLE.into()
        } else if !known || active || !supported || busy {
            reason.clone()
        } else if let Err(message) = &eligibility {
            message.clone()
        } else {
            runtime["analysisReason"]
                .as_str()
                .unwrap_or_default()
                .into()
        };
        let broker_owns = self.broker.is_some()
            && record.as_ref().is_ok_and(|r| {
                r.executions.last().is_some_and(|a| {
                    a.execution.executor.as_deref() == Some("docker-broker")
                        && a.broker.as_ref().is_some_and(|m| m.recognized())
                })
            });
        let owns = broker_owns
            || self.active.lock().is_ok_and(|slot| {
                slot.as_ref().is_some_and(|owned| {
                    Some(owned.key.as_str()) == run["ticketKey"].as_str()
                        && Some(owned.id.as_str()) == run["execution"]["executionId"].as_str()
                })
            });
        let can_confirm_deployment = known && available && !active && !busy && run["outputsStale"] == false
            && run["execution"]["state"] == workflow_simulation::DEPLOYMENT_PENDING
            && record.as_ref().is_ok_and(|run| run.executions.last().and_then(|attempt| attempt.workflow_report.as_ref())
                .is_some_and(|report| report.handoffs.iter().any(workflow_simulation::Handoff::awaiting_deployment)));
        let can_approve_workflow_review = custom && known && available && !active && !busy && run["outputsStale"] == false
            && record.as_ref().is_ok_and(|run| run.executions.last().and_then(|attempt| attempt.workflow_report.as_ref())
                .is_some_and(workflow_simulation::Report::awaiting_review));
        run["capabilities"] = json!({"canSimulate":known&&(!repository_plan||custom)&&available&&(custom||full_plan||supported)&&!active&&!busy,"canAnalyze":known&&!repository_plan&&runtime["analysisAvailable"]==true&&supported&&!active&&!busy&&eligibility.is_ok(),"canConfirmDeployment":can_confirm_deployment,"canApproveWorkflowReview":can_approve_workflow_review,"analyzeReason":analyze_reason,"canStart":false,"canCancel":active&&owns,"canEdit":!active,"canDelete":!active,"reason":reason});
        run["executionAvailable"] =
            json!(known && (!repository_plan || custom) && ((custom || full_plan) && available || supported && (available || runtime["analysisAvailable"] == true)));
        run["executionMessage"] = json!(reason);
        run
    }

    /**
     * Publishes one durable reservation before materializing and starting the contained worker.
     */
    pub fn start(&self, key: &str, request: StartRequest) -> Result<Value, StoreError> {
        let generated_sample = crate::full_workflow_plan::is_generated_sample(&request.action);
        if (request.action != "analyze" && !generated_sample)
            || request.confirm_code_changes
            || (generated_sample && !request.dry_run)
        {
            return Err(StoreError::Invalid("Only explicit analysis or generated offline simulations with confirmCodeChanges=false are supported.".into()));
        }
        if request.request_id.is_empty()
            || request.request_id.len() > 128
            || request.request_id.chars().any(char::is_control)
        {
            return Err(StoreError::Invalid(
                "Supply a nonempty requestId of at most 128 characters.".into(),
            ));
        }
        let mut slot = self.active.lock().map_err(|_| StoreError::Unavailable)?;
        if self.stopping.load(Ordering::Acquire) {
            return Err(StoreError::Conflict(
                "The server is stopping. Retry after restarting it.".into(),
            ));
        }
        let previous = self.store.run_record(key)?;
        if let Some(attempt) = previous
            .executions
            .iter()
            .find(|attempt| attempt.request.request_id == request.request_id)
        {
            if attempt.request != request || attempt.execution.recognized_kind().is_none() {
                return Err(StoreError::Conflict(
                    "This request ID was already used for a different execution intent or payload."
                        .into(),
                ));
            }
            let execution = attempt.execution.clone();
            drop(slot);
            return Ok(
                json!({"executionId":execution.execution_id,"ticketKey":key,"state":execution.state,"dryRun":execution.dry_run,"kind":execution.recognized_kind(),"run":self.decorate(self.store.run(key)?)}),
            );
        }
        if !known_execution_history(&previous) {
            return Err(StoreError::Conflict(
                "This run contains an unknown execution intent. Recreate it before executing."
                    .into(),
            ));
        }
        if !previous.repository_targets.is_empty() && (previous.workflow_id.is_empty() || generated_sample) {
            return Err(StoreError::Unsupported(crate::runs::REPOSITORY_PLAN_ONLY.into()));
        }
        let full_plan = request.dry_run && self.runtime()["workflowSimulationAvailable"] == true
            && crate::full_workflow_plan::selected(&previous);
        if generated_sample
            && !(full_plan && previous.source == "Manual" && previous.project_root.is_empty() && previous.repository_id.is_empty())
        {
            return Err(StoreError::Unsupported("Generated B3 samples require an offline Full workflow with Manual intake and no repository.".into()));
        }
        if !previous.workflow_id.is_empty() || full_plan {
            if !request.dry_run {
                return Err(StoreError::Invalid(workflow_simulation::REAL_UNAVAILABLE.into()));
            }
            if self.runtime()["workflowSimulationAvailable"] != true {
                return Err(StoreError::Unsupported(workflow_simulation::DISABLED.into()));
            }
            let id = self.simulate_workflow(key, &request, |_| workflow_simulation::Status::Complete)?;
            drop(slot);
            let detail = self.decorate(self.store.run(key)?);
            return Ok(json!({"executionId":id,"ticketKey":key,"state":detail["execution"]["state"],"dryRun":true,"kind":"simulation","run":detail}));
        }
        if let Some(broker) = &self.broker {
            broker.start(key, &request)?;
            drop(slot);
            let detail = self.decorate(self.store.run(key)?);
            return Ok(
                json!({"executionId":detail["execution"]["executionId"],"ticketKey":key,"state":detail["execution"]["state"],"dryRun":true,"kind":"simulation","run":detail}),
            );
        }
        let runtime = self.runtime();
        let (availability, reason) = if request.dry_run {
            ("dryRunAvailable", "reason")
        } else {
            ("analysisAvailable", "analysisReason")
        };
        if runtime[availability] != true {
            return Err(StoreError::Unsupported(
                runtime[reason].as_str().unwrap_or_default().into(),
            ));
        }
        if !request.dry_run {
            crate::analysis::eligibility(&previous, self.store.data_directory())
                .map_err(StoreError::Invalid)?;
        }
        let started = Instant::now();
        let (run, fresh) = self.store.begin_execution(key, &request)?;
        let execution = run
            .executions
            .iter()
            .find(|attempt| attempt.request.request_id == request.request_id)
            .ok_or(StoreError::Unavailable)?
            .execution
            .clone();
        let id = execution.execution_id.clone();
        if !fresh {
            drop(slot);
            return Ok(
                json!({"executionId":id,"ticketKey":key,"state":execution.state,"dryRun":execution.dry_run,"kind":execution.recognized_kind(),"run":self.decorate(self.store.run(key)?)}),
            );
        }
        let result = self.prepare_and_spawn(&run, &id);
        match result {
            Ok((mut worker, folder)) => {
                let cancel = Arc::new(AtomicBool::new(false));
                *slot = Some(Active {
                    key: key.into(),
                    id: id.clone(),
                    cancel: cancel.clone(),
                });
                let running_message = if request.dry_run {
                    "Simulating standard analysis in an isolated folder. No live agent is running."
                } else {
                    "Running real read-only analysis with one worker. Provider requests may incur charges; source implementation is disabled."
                };
                if self
                    .store
                    .execution_state(key, &id, "running", None, running_message)
                    .is_err()
                {
                    let _ = worker.terminate();
                    *self.fault.lock().map_err(|_| StoreError::Unavailable)? = Some("The execution started but its lifecycle could not be saved. Its process tree was stopped; repair storage and restart.".into());
                    return Err(StoreError::Unavailable);
                }
                let store = self.store.clone();
                let active = self.active.clone();
                let fault = self.fault.clone();
                let key = key.to_owned();
                let monitor_id = id.clone();
                let real_analysis = !request.dry_run;
                let deadline = if request.dry_run {
                    None
                } else {
                    Some(started + self.analysis.timeout)
                };
                thread::spawn(move || {
                    monitor(
                        MonitorContext {
                            store,
                            active,
                            fault,
                            key,
                            id: monitor_id,
                            folder,
                            cancel,
                            real_analysis,
                            deadline,
                        },
                        worker,
                    )
                });
            }
            Err(error) => {
                if self
                    .store
                    .execution_state(
                        key,
                        &id,
                        "failed",
                        None,
                        &format!("Execution could not start: {error}"),
                    )
                    .is_err()
                {
                    *self.fault.lock().map_err(|_| StoreError::Unavailable)? = Some("Execution could not start and its failure state could not be saved. Repair storage and restart to reconcile the retained attempt.".into());
                    return Err(StoreError::Unavailable);
                }
            }
        }
        drop(slot);
        let detail = self.decorate(self.store.run(key)?);
        Ok(
            json!({"executionId":id,"ticketKey":key,"state":detail["execution"]["state"],"dryRun":execution.dry_run,"kind":execution.recognized_kind(),"run":detail}),
        )
    }

    /**
     * Records one manual result and advances only the current offline attempt.
     */
    pub(crate) fn confirm_deployment(
        &self,
        key: &str,
        request: workflow_simulation::DeploymentConfirmation,
    ) -> Result<Value, StoreError> {
        let slot = self.active.lock().map_err(|_| StoreError::Unavailable)?;
        if self.runtime()["workflowSimulationAvailable"] != true {
            return Err(StoreError::Unsupported(workflow_simulation::DISABLED.into()));
        }
        let detail = self.store.confirm_workflow_deployment(key, request)?;
        drop(slot);
        Ok(self.decorate(detail))
    }

    pub(crate) fn approve_workflow_review(&self, key: &str, request: workflow_simulation::ReviewRequest) -> Result<Value, StoreError> {
        let slot = self.active.lock().map_err(|_| StoreError::Unavailable)?;
        if self.runtime()["workflowSimulationAvailable"] != true {
            return Err(StoreError::Unsupported(workflow_simulation::DISABLED.into()));
        }
        let detail = self.store.approve_workflow_review(key, request)?;
        drop(slot);
        Ok(self.decorate(detail))
    }

    /**
     * Finishes a bounded in-process workflow attempt under the existing start lock.
     * The store reserves the same global slot used by external workers before any files are written.
     */
    pub(crate) fn simulate_workflow(
        &self,
        key: &str,
        request: &StartRequest,
        evaluate: impl FnMut(&crate::domain::Step) -> workflow_simulation::Status,
    ) -> Result<String, StoreError> {
        let (run, fresh) = self.store.begin_workflow_simulation(key, request)?;
        let id = run.executions.iter().find(|attempt| attempt.request == *request)
            .ok_or(StoreError::Unavailable)?.execution.execution_id.clone();
        if fresh {
            let (state, message) = if crate::full_workflow_plan::selected(&run) {
                match crate::full_workflow_plan::run(self.store.data_directory(), &run, &id) {
                    Ok(message) => ("completed", message),
                    Err(_) => ("failed", "Full workflow simulation could not save its planning outputs."),
                }
            } else {
                match workflow_simulation::checkpoint(&run, &id, evaluate) {
                    Ok(report) => {
                        if self.store.finish_workflow_checkpoint(key, report).is_err() {
                            *self.fault.lock().map_err(|_| StoreError::Unavailable)? =
                                Some("Workflow simulation state could not be saved. Repair storage and restart.".into());
                            return Err(StoreError::Unavailable);
                        }
                        return Ok(id);
                    }
                    Err(_) => ("failed", "The repository handoff simulation could not prepare its results."),
                }
            };
            if self.store.execution_state(key, &id, state, None, message).is_err() {
                *self.fault.lock().map_err(|_| StoreError::Unavailable)? =
                    Some("Workflow simulation state could not be saved. Repair storage and restart.".into());
                return Err(StoreError::Unavailable);
            }
        }
        Ok(id)
    }

    /**
     * Signals only the currently owned attempt; repeating cancellation remains safe after completion.
     */
    pub fn cancel(&self, key: &str, request: CancelRequest) -> Result<Value, StoreError> {
        let slot = self.active.lock().map_err(|_| StoreError::Unavailable)?;
        let run = self.store.run_record(key)?;
        let execution = &run
            .executions
            .last()
            .ok_or_else(|| StoreError::Conflict("This run has no execution to cancel.".into()))?
            .execution;
        if execution.execution_id != request.execution_id {
            return Err(StoreError::Conflict(
                "This execution is obsolete. Reload the run before cancelling.".into(),
            ));
        }
        if execution.executor.as_deref() == Some("docker-broker") {
            let broker = self.broker.as_ref().ok_or_else(|| {
                StoreError::Conflict(
                    "The paired broker is required to reconcile this execution.".into(),
                )
            })?;
            broker.cancel(key, &request.execution_id)?;
            drop(slot);
            return self.store.run(key).map(|run| self.decorate(run));
        }
        if execution.active() {
            let owned = slot
                .as_ref()
                .filter(|owned| owned.key == key && owned.id == request.execution_id)
                .ok_or_else(|| {
                    StoreError::Conflict(
                        "This server does not own this active execution. Restart to reconcile it."
                            .into(),
                    )
                })?;
            self.store.execution_state(
                key,
                &request.execution_id,
                "cancelling",
                None,
                "Stopping the owned execution process tree.",
            )?;
            owned.cancel.store(true, Ordering::Release);
        }
        drop(slot);
        self.store.run(key).map(|run| self.decorate(run))
    }

    /**
     * Stops the owned tree during normal native server shutdown and waits a bounded time for persistence.
     */
    pub async fn shutdown(&self) {
        self.stopping.store(true, Ordering::Release);
        if let Some(broker) = &self.broker {
            broker.shutdown();
        }
        if let Ok(slot) = self.active.lock()
            && let Some(active) = slot.as_ref()
        {
            active.cancel.store(true, Ordering::Release);
        }
        for _ in 0..SHUTDOWN_POLLS {
            if self.active.lock().is_ok_and(|slot| slot.is_none()) {
                break;
            }
            tokio::time::sleep(POLL_INTERVAL).await;
        }
    }

    /**
     * Creates immutable attempt inputs and selects only the fixed simulation or constrained analysis mode.
     */
    fn prepare_and_spawn(&self, run: &RunRecord, id: &str) -> io::Result<(Worker, PathBuf)> {
        let data = self.store.data_directory();
        let attempt = create_attempt(data, &run.ticket_key, id)?;
        let squad = attempt.join("squad");
        fs::create_dir(&squad)?;
        let folder = squad.join("runs").join(&run.ticket_key);
        fs::create_dir(squad.join("runs"))?;
        fs::create_dir(&folder)?;
        for category in [
            "source",
            "analysis",
            "assignments",
            "implementation",
            "requests",
            "review",
            "verification",
            "logs",
        ] {
            fs::create_dir(folder.join(category))?;
        }
        let dry_run = run
            .executions
            .last()
            .is_none_or(|attempt| attempt.execution.dry_run);
        fs::write(
            folder.join(if dry_run {
                ".d9-simulation"
            } else {
                ".d9-analysis"
            }),
            format!("{BUNDLE_VERSION}\n{id}\n"),
        )?;
        fs::write(attempt.join("intake.json"), serde_json::to_vec_pretty(run)?)?;
        for (relative, content) in crate::run_files::materialized_inputs(run) {
            fs::write(folder.join(relative), content)?;
        }
        let mut options = crate::run_files::options(run);
        options["mode"] = json!("AnalyzeOnly");
        options["stopBeforeCode"] = json!(true);
        options["maxConcurrentWorkers"] = json!(1);
        fs::write(
            folder.join("run-options.json"),
            serde_json::to_vec_pretty(&options)?,
        )?;
        fs::write(
            folder.join("dashboard-start.json"),
            serde_json::to_vec_pretty(
                &json!({"executionId":id,"dryRun":dry_run,"effectiveMode":"AnalyzeOnly","effectiveWorkerLimit":1,"intakeUpdatedAt":run.updated_at}),
            )?,
        )?;
        fs::write(
            folder.join("state.json"),
            serde_json::to_vec_pretty(
                &json!({"ticketKey":run.ticket_key,"source":run.source,"sourceTicketId":run.source_ticket_id,
            "ticketUrl":run.ticket_url,"projectRoot":run.project_root,"projectHint":run.project_hint,"mode":"AnalyzeOnly","phase":"intake","status":"not-started",
            "createdAt":run.created_at,"updatedAt":run.updated_at,"agents":{},"artifacts":[],"openRequests":[],"repoLocks":[]}),
            )?,
        )?;
        let profiles: Vec<_> = run
            .agent_snapshot
            .iter()
            .map(|configuration| &configuration.agent)
            .collect();
        fs::write(
            folder.join("agent-definitions.json"),
            serde_json::to_vec_pretty(&profiles)?,
        )?;
        let models: BTreeMap<_,_> = run.agent_snapshot.iter().map(|configuration| (&configuration.agent.id, crate::agents::model_choice(configuration))).collect();
        let models_path = folder.join("agent-models.json");
        fs::write(&models_path, serde_json::to_vec_pretty(&models)?)?;
        if !dry_run {
            fs::write(
                folder.join("analysis-policy.json"),
                serde_json::to_vec_pretty(&self.analysis.manifest())?,
            )?;
        }
        let (executable, mut args) = match &self.launch {
            Launch::Native { executable, bundle } => {
                validate_bundle(bundle)?;
                for category in ["scripts", "prompts", "schemas"] {
                    fs::create_dir(squad.join(category))?;
                }
                for relative in BUNDLE_FILES {
                    fs::copy(bundle.join(relative), squad.join(relative))?;
                }
                fs::copy(bundle.join(BUNDLE_MANIFEST), squad.join(BUNDLE_MANIFEST))?;
                // Simulation always receives the fail-on-invocation stub; analysis replaces it only after readiness checks.
                (
                    executable.clone(),
                    vec![
                        "-NoLogo".into(),
                        "-NoProfile".into(),
                        "-NonInteractive".into(),
                        "-ExecutionPolicy".into(),
                        "Bypass".into(),
                        "-File".into(),
                        squad
                            .join("scripts/Start-AgentsTeam.ps1")
                            .to_string_lossy()
                            .into_owned(),
                        "-TicketKey".into(),
                        run.ticket_key.clone(),
                        "-SquadRoot".into(),
                        squad.to_string_lossy().into_owned(),
                        "-ProjectRoot".into(),
                        run.project_root.clone(),
                        "-Mode".into(),
                        "AnalyzeOnly".into(),
                        "-MaxConcurrentWorkers".into(),
                        "1".into(),
                        "-MaxFixCycles".into(),
                        "0".into(),
                        "-AgentModelsPath".into(),
                        models_path.to_string_lossy().into_owned(),
                        "-CodexCommand".into(),
                        squad
                            .join("scripts/Reject-Codex.ps1")
                            .to_string_lossy()
                            .into_owned(),
                        "-DryRun".into(),
                    ],
                )
            }
            Launch::Fixture { executable, args } => (executable.clone(), args.clone()),
            Launch::Disabled => return Err(io::Error::other("Simulation is disabled")),
        };
        if !dry_run {
            if !matches!(self.launch, Launch::Native { .. }) || !self.analysis.available() {
                return Err(io::Error::other("Real analysis readiness is unavailable"));
            }
            let index = args
                .iter()
                .position(|value| value == "-CodexCommand")
                .ok_or_else(|| io::Error::other("Missing fixed Codex argument"))?;
            args[index + 1] = self
                .analysis
                .codex
                .as_ref()
                .ok_or_else(|| io::Error::other("Missing configured native CLI"))?
                .to_string_lossy()
                .into_owned();
            if args.pop().as_deref() != Some("-DryRun") {
                return Err(io::Error::other("Unexpected simulation argument layout"));
            }
            args.extend([
                "-ReadOnlyAnalysis".into(),
                "-AnalysisPolicyPath".into(),
                folder
                    .join("analysis-policy.json")
                    .to_string_lossy()
                    .into_owned(),
            ]);
        }
        let worker = Worker::spawn(&executable, &args, &folder)?;
        Ok((worker, folder))
    }
}
impl Drop for RunnerSupervisor {
    fn drop(&mut self) {
        if let Ok(slot) = self.active.lock()
            && let Some(active) = slot.as_ref()
        {
            active.cancel.store(true, Ordering::Release);
        }
    }
}

/**
 * Applies the same fail-closed intent history gate to advertised capabilities and new executions.
 */
fn known_execution_history(run: &RunRecord) -> bool {
    run.executions.iter().all(|attempt| {
        attempt.execution.recognized_kind().is_some()
            && match attempt.execution.executor.as_deref() {
                None | Some("native") => {
                    attempt.broker.is_none() && !attempt.execution.cleanup_pending
                }
                Some(workflow_simulation::EXECUTOR) => attempt.execution.is_workflow_simulation()
                    && attempt.broker.is_none() && !attempt.execution.cleanup_pending,
                Some("docker-broker") => {
                    attempt.execution.dry_run
                        && attempt.broker.as_ref().is_some_and(|m| m.recognized())
                }
                _ => false,
            }
    })
}

/**
 * Rejects linked or missing configured assets and copies only the compile-time allowlist.
 */
fn validate_bundle(root: &Path) -> io::Result<()> {
    if !root.is_absolute() {
        return Err(io::Error::other("Runner bundle root must be absolute"));
    }
    let manifest_path = root.join(BUNDLE_MANIFEST);
    reject_link(root)?;
    reject_link(&manifest_path)?;
    let mut bytes = Vec::new();
    File::open(&manifest_path)?
        .take(MAX_MANIFEST_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_MANIFEST_BYTES {
        return Err(io::Error::other("Runner bundle manifest is too large"));
    }
    let manifest: Value = serde_json::from_slice(&bytes)?;
    if manifest["version"] != BUNDLE_VERSION {
        return Err(io::Error::other(
            "Runner bundle version does not match this server",
        ));
    }
    let mut actual = manifest["files"]
        .as_array()
        .ok_or_else(|| io::Error::other("Runner bundle manifest requires a file list"))?
        .iter()
        .map(|value| {
            value
                .as_str()
                .ok_or_else(|| io::Error::other("Runner bundle manifest contains an invalid path"))
        })
        .collect::<io::Result<Vec<_>>>()?;
    let mut expected = BUNDLE_FILES.to_vec();
    actual.sort_unstable();
    expected.sort_unstable();
    if actual != expected {
        return Err(io::Error::other(
            "Runner bundle file list does not match the approved allowlist",
        ));
    }
    for relative in BUNDLE_FILES {
        let mut current = root.to_owned();
        reject_link(&current)?;
        for part in relative.split('/') {
            current.push(part);
            reject_link(&current)?;
        }
        if !current.is_file() {
            return Err(io::Error::other("Runner bundle is incomplete"));
        }
    }
    Ok(())
}

/**
 * Treats Windows junctions as links, matching the existing run preview boundary.
 */
pub(crate) fn reject_link(path: &Path) -> io::Result<()> {
    let metadata = fs::symlink_metadata(path)?;
    if metadata.file_type().is_symlink() {
        return Err(io::Error::other("Linked simulation paths are not allowed"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if metadata.file_attributes() & 0x400 != 0 {
            return Err(io::Error::other(
                "Reparse points are not allowed in simulation paths",
            ));
        }
    }
    Ok(())
}

/**
 * Allocates each owned ancestor explicitly and never reuses an existing execution directory.
 */
pub(crate) fn create_attempt(data: &Path, key: &str, id: &str) -> io::Result<PathBuf> {
    if !crate::domain::valid_id(key) || !crate::domain::valid_id(id) {
        return Err(io::Error::other("Invalid simulation identity"));
    }
    reject_link(data)?;
    let mut current = fs::canonicalize(data)?;
    for component in ["executions", key] {
        current.push(component);
        match fs::create_dir(&current) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
        reject_link(&current)?;
        if !current.is_dir() {
            return Err(io::Error::other("Simulation parent is not a directory"));
        }
    }
    current.push(id);
    fs::create_dir(&current)?;
    Ok(current)
}

/**
 * Drains continuously after reaching the storage bound so a verbose worker cannot block on a full pipe.
 */
fn drain(mut stream: Box<dyn Read + Send>, path: PathBuf) -> thread::JoinHandle<io::Result<bool>> {
    thread::spawn(move || {
        let mut output = OpenOptions::new().write(true).create_new(true).open(path)?;
        let mut written = 0;
        let mut truncated = false;
        let mut buffer = [0u8; 8192];
        loop {
            let count = stream.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            let retained = count.min(MAX_LOG_BYTES.saturating_sub(written));
            truncated |= retained < count;
            if retained > 0 {
                output.write_all(&buffer[..retained])?;
                written += retained;
            }
        }
        output.flush()?;
        Ok(truncated)
    })
}

/**
 * Waits for the owned tree, drains bounded logs, and publishes terminal state only after cleanup.
 */
struct MonitorContext {
    store: Arc<Store>,
    active: Arc<Mutex<Option<Active>>>,
    fault: Arc<Mutex<Option<String>>>,
    key: String,
    id: String,
    folder: PathBuf,
    cancel: Arc<AtomicBool>,
    real_analysis: bool,
    deadline: Option<Instant>,
}

/**
 * Drains both streams and releases execution ownership only after complete process-tree cleanup.
 */
fn monitor(context: MonitorContext, mut worker: Worker) {
    let MonitorContext {
        store,
        active,
        fault,
        key,
        id,
        folder,
        cancel,
        real_analysis,
        deadline,
    } = context;
    let stdout = drain(
        worker.stdout.take().expect("owned stdout"),
        folder.join(format!("logs/{id}-stdout.log")),
    );
    let stderr = drain(
        worker.stderr.take().expect("owned stderr"),
        folder.join(format!("logs/{id}-stderr.log")),
    );
    let mut cancelled = false;
    let (status, code, mut diagnostic) = loop {
        if cancel.load(Ordering::Acquire) {
            cancelled = true;
            match worker.terminate() {
                Ok(()) => {
                    break (
                        "cancelled",
                        None,
                        "Execution cancelled; the owned process tree was stopped.".to_owned(),
                    );
                }
                Err(error) => {
                    break (
                        "failed",
                        None,
                        format!("Execution cancellation cleanup failed: {error}"),
                    );
                }
            }
        }
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            break ("failed",None,"The total analysis deadline was exceeded. The owned process tree was stopped; no automatic retry will run.".into());
        }
        match worker.try_wait() {
            Ok(Some(code)) => {
                break (
                    if code == 0 { "completed" } else { "failed" },
                    Some(code),
                    if code == 0 {
                        if real_analysis {
                            "The analysis process completed; validating its artifacts.".into()
                        } else {
                            "Simulation completed. Artifacts are simulated; no live agents or code changes ran.".into()
                        }
                    } else {
                        format!(
                            "Execution worker exited with code {code}. Inspect its stderr and runner logs."
                        )
                    },
                );
            }
            Ok(None) => thread::sleep(POLL_INTERVAL),
            Err(error) => {
                break (
                    "failed",
                    None,
                    format!("Execution process observation failed: {error}"),
                );
            }
        }
    };
    let cleanup = worker.terminate();
    drop(worker);
    let stdout_result = stdout
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("stdout drain panicked")));
    let stderr_result = stderr
        .join()
        .unwrap_or_else(|_| Err(io::Error::other("stderr drain panicked")));
    let streams_ok = stdout_result.is_ok() && stderr_result.is_ok();
    if stdout_result.unwrap_or(false) || stderr_result.unwrap_or(false) {
        diagnostic.push_str(" Output logs were truncated to 1 MiB per stream.");
    }
    let mut status = if cleanup.is_err() {
        // Retain the durable reservation until restart recovery if process cleanup is uncertain.
        "cancelling"
    } else if !streams_ok {
        "failed"
    } else {
        status
    };
    if !streams_ok {
        diagnostic.push_str(" A bounded output log could not be saved.");
    }
    if cleanup.is_err() {
        diagnostic.push_str(" Complete process cleanup could not be confirmed.");
        if let Ok(mut value) = fault.lock() {
            *value = Some("Execution process cleanup could not be confirmed. The owned handles were closed; restart before starting another execution.".into());
        }
    }
    if cancelled && code.is_some() {
        diagnostic.push_str(" Cancellation raced with process completion.");
    }
    let mut analysis_result = None;
    if real_analysis && cleanup.is_ok() {
        if status == "completed" && streams_ok {
            match crate::analysis::outcome(&folder, &key) {
                Ok(result) => {
                    diagnostic = result.1.clone();
                    analysis_result = Some(result);
                }
                Err(error) => {
                    status = "failed";
                    diagnostic = format!("Analysis output validation failed: {error}");
                    analysis_result = Some(("failed".into(), diagnostic.clone()));
                }
            }
        } else if status == "failed" {
            analysis_result = Some(("failed".into(), diagnostic.clone()));
        }
    }
    if store
        .finish_execution(&key, &id, status, code, &diagnostic, analysis_result)
        .is_err()
    {
        if let Ok(mut value) = fault.lock() {
            *value = Some("Execution completed but its terminal state could not be saved. Repair storage and restart to reconcile the retained attempt.".into());
        }
    } else if cleanup.is_ok()
        && let Ok(mut slot) = active.lock()
        && slot
            .as_ref()
            .is_some_and(|value| value.key == key && value.id == id)
    {
        *slot = None;
    }
}

/**
 * Resolves the selected attempt's output root without consulting a persisted process identifier.
 */
pub fn attempt_run_folder(data: &Path, run: &RunRecord) -> Option<PathBuf> {
    let execution = &run.executions.last()?.execution;
    Some(
        data.join("executions")
            .join(&run.ticket_key)
            .join(&execution.execution_id)
            .join("squad/runs")
            .join(&run.ticket_key),
    )
}
