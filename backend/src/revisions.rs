//! Versioned, bounded review snapshots and artifact-only approval; never execution authority.

use crate::analysis_contract::{schema_supported, schema_valid};
use crate::{domain::valid_id, run_files::RunFile, runs::RunRecord, storage::StoreError};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write as FmtWrite;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Component, Path, PathBuf},
};

pub const MAX_REVISIONS: usize = 20;
const HASH_VERSION: u8 = 1;
const CONTEXT_VERSION: &str = "d9-review-v1";
// Older immutable snapshots retain their original format and bytes.
const PREVIOUS_CONTEXT_VERSION: &str = "phoenix-review-v1";
const SCOPE: &str = "artifacts-only";
const ROOT: &str = "reviews";
const CONTEXT: &str = "review-context.json";
const MANIFEST: &str = "manifest.json";
const MAX_MARKDOWN: u64 = 1024 * 1024;
const MAX_JSON: u64 = 8 * 1024 * 1024;
const MAX_CONTEXT: u64 = 16 * 1024;
const MAX_MANIFEST: u64 = 32 * 1024;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_RUN_BYTES: u64 = 256 * 1024 * 1024;
const MAX_GLOBAL_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_STORAGE_ENTRIES: usize = 50_000;
const MAX_STORAGE_DEPTH: usize = 5;
const MAX_REQUEST_ID: usize = 128;
const HASH_LENGTH: usize = 64;
const MAX_REVIEW_VERSION: u64 = 9_007_199_254_740_991;
const STALE: &str = "The reviewed run, attempt or revision changed. Refresh the run and review its current artifacts.";
const UNSAFE: &str = "The review bundle is missing, changed, unsafe or exceeds its bounds. Generate a fresh analysis before reviewing.";
const FILES: [&str; 24] = [
    "source/ticket.md",
    "source/ticket-input.md",
    "source/custom-prompt.md",
    "source/revision-request.md",
    "source/jira-ticket.md",
    "source/ticket-fetch.json",
    "analysis/requirements.md",
    "analysis/specification.md",
    "analysis/requirement-summary.md",
    "analysis/scope-map.md",
    "analysis/implementation-plan.md",
    "analysis/checklist.md",
    "analysis/open-questions.md",
    "analysis/ba-analysis.json",
    "analysis/orchestrator-intake.json",
    "assignments/orchestrator-decision.json",
    "assignments/db.md",
    "assignments/be-db.md",
    "assignments/fe.md",
    "run-options.json",
    "agent-definitions.json",
    "agent-models.json",
    "agent-profiles.json",
    CONTEXT,
];
const DOCUMENTS: [&str; 7] = [
    "analysis/requirements.md",
    "analysis/specification.md",
    "analysis/requirement-summary.md",
    "analysis/scope-map.md",
    "analysis/implementation-plan.md",
    "analysis/checklist.md",
    "analysis/open-questions.md",
];
const STAGES: [&str; 3] = [
    "analysis/orchestrator-intake.json",
    "analysis/ba-analysis.json",
    "assignments/orchestrator-decision.json",
];
const REQUIRED: [&str; 7] = [
    "source/ticket.md",
    "source/ticket-input.md",
    "source/custom-prompt.md",
    "run-options.json",
    "agent-definitions.json",
    "agent-models.json",
    "agent-profiles.json",
];
const ROLES: [(&str, &str, &str); 3] = [
    ("db", "dbRequired", "assignments/db.md"),
    ("be-db", "beDbRequired", "assignments/be-db.md"),
    ("fe", "feRequired", "assignments/fe.md"),
];
const SETTINGS: [&str; 3] = [
    "agent-definitions.json",
    "agent-models.json",
    "agent-profiles.json",
];

/**
 * Pins an explicit capture to the intake, attempt and review state observed by the user.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CaptureRequest {
    /**
     * Exact latest execution displayed by the client.
     */
    pub expected_execution_id: String,
    /**
     * Last intake mutation displayed by the client.
     */
    pub expected_updated_at: String,
    /**
     * Independent review mutation version displayed by the client.
     */
    pub expected_review_version: u64,
    /**
     * Stable retry identity for this exact action and payload.
     */
    pub request_id: String,
}
/**
 * Approves only the exact immutable artifact bytes already displayed for review.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ApprovalRequest {
    /**
     * Exact latest execution displayed by the client.
     */
    pub expected_execution_id: String,
    /**
     * Last intake mutation displayed by the client.
     */
    pub expected_updated_at: String,
    /**
     * Independent review mutation version displayed by the client.
     */
    pub expected_review_version: u64,
    /**
     * Stable retry identity for this exact action and payload.
     */
    pub request_id: String,
    /**
     * Server-created immutable review identity.
     */
    pub revision_id: String,
    /**
     * Lowercase digest of the complete reviewed manifest.
     */
    pub content_hash: String,
}
/**
 * Persists an artifact review acknowledgement independently of execution permissions.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Approval {
    /**
     * Fixed artifact-only scope; never an implementation grant.
     */
    pub scope: String,
    /**
     * Actual successful approval time.
     */
    pub approved_at: String,
    /**
     * Digest explicitly approved by the user.
     */
    pub content_hash: String,
    /**
     * Exact payload retained for safe retries.
     */
    pub request: ApprovalRequest,
    /**
     * Review version at which this acknowledgement became current.
     */
    pub approved_review_version: u64,
}
/**
 * Catalog publication authority for one immutable review directory.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewRevision {
    /**
     * Opaque server identity, independent of worker-local revision numbers.
     */
    pub revision_id: String,
    /**
     * Execution whose captured outputs were copied.
     */
    pub execution_id: String,
    /**
     * Recognized analysis or simulation kind.
     */
    pub kind: String,
    /**
     * Preserves sample intent independently of any artifact status.
     */
    pub dry_run: bool,
    /**
     * Validated analysis outcome, absent for samples.
     */
    pub outcome: Option<String>,
    /**
     * Actual capture publication time.
     */
    pub captured_at: String,
    /**
     * Immutable intake version used by the execution.
     */
    pub intake_updated_at: String,
    /**
     * Explicit manifest algorithm version.
     */
    pub hash_version: u8,
    /**
     * Digest of the ordered fixed-path manifest.
     */
    pub content_hash: String,
    /**
     * Sum of captured file bytes, excluding manifest metadata.
     */
    pub byte_length: u64,
    /**
     * Exact capture payload retained for idempotency.
     */
    pub capture_request: CaptureRequest,
    /**
     * Historical acknowledgement retained after later invalidation.
     */
    pub approval: Option<Approval>,
}
/**
 * Binds copied inputs and settings without mutable review state or credentials.
 */
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Context {
    /**
     * Format domain separating this digest from legacy worker revisions.
     */
    format: String,
    /**
     * Captured run identity.
     */
    ticket_key: String,
    /**
     * Captured execution identity.
     */
    execution_id: String,
    /**
     * Recognized execution kind.
     */
    kind: String,
    /**
     * Sample marker independent of model-produced JSON.
     */
    dry_run: bool,
    /**
     * Persisted validated outcome for this completed execution.
     */
    outcome: Option<String>,
    /**
     * Intake version used by the execution.
     */
    intake_updated_at: String,
    /**
     * Saved flow, before the worker was constrained to AnalyzeOnly.
     */
    saved_mode: String,
    /**
     * Captured custom workflow identity, empty for supported runs.
     */
    workflow_id: String,
    /**
     * Independent digest of all three captured settings representations.
     */
    agent_settings_hash: String,
    /**
     * Digest of authoritative saved intake and captured settings, retained after intake changes.
     */
    saved_intake_hash: String,
}
/**
 * Stores the fixed manifest without mutable approval or lifecycle files.
 */
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Manifest {
    /**
     * Supported hash algorithm version.
     */
    hash_version: u8,
    /**
     * Complete bundle digest.
     */
    content_hash: String,
    /**
     * Exactly ordered fixed entries, including optional missing markers.
     */
    files: Vec<Entry>,
}
/**
 * Describes one fixed file or explicit optional absence.
 */
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    /**
     * Compile-time allowed relative path.
     */
    path: String,
    /**
     * Exact byte length, zero for absence.
     */
    length: u64,
    /**
     * Exact digest, absent only for an optional missing file.
     */
    sha256: Option<String>,
}
/**
 * Keeps bounded captured bytes together so validation and preview use identical data.
 */
struct Bundle {
    /**
     * Fixed paths with present owned bytes.
     */
    bytes: BTreeMap<String, Vec<u8>>,
    /**
     * Exact ordered manifest entries.
     */
    entries: Vec<Entry>,
    /**
     * Complete bundle digest.
     */
    hash: String,
    /**
     * Total captured bytes.
     */
    length: u64,
}

/**
 * Produces a sanitized conflict without disclosing arbitrary filesystem locations.
 */
fn conflict(message: &str) -> StoreError {
    StoreError::Conflict(message.into())
}
/**
 * Advances optimistic review state without wrapping or losing JavaScript integer precision.
 */
pub(crate) fn next_version(version: u64) -> Result<u64, StoreError> {
    version
        .checked_add(1)
        .filter(|value| *value <= MAX_REVIEW_VERSION)
        .ok_or_else(|| conflict("The review version limit was reached. Create a new run."))
}
/**
 * Rejects malformed retry identities before any filesystem or catalog mutation.
 */
pub(crate) fn validate_request(request: &CaptureRequest) -> Result<(), StoreError> {
    if !valid_id(&request.expected_execution_id)
        || request.request_id.is_empty()
        || request.request_id.len() > MAX_REQUEST_ID
        || request.request_id.chars().any(char::is_control)
    {
        return Err(StoreError::Invalid(
            "Supply a valid execution identity and a nonempty requestId of at most 128 characters."
                .into(),
        ));
    }
    Ok(())
}
/**
 * Checks all observed tokens against one catalog record while its caller holds the store lock.
 */
pub(crate) fn guards(run: &RunRecord, request: &CaptureRequest) -> Result<(), StoreError> {
    validate_request(request)?;
    if run.review_version != request.expected_review_version
        || run.updated_at != request.expected_updated_at
        || run
            .executions
            .last()
            .is_none_or(|attempt| attempt.execution.execution_id != request.expected_execution_id)
    {
        return Err(conflict(STALE));
    }
    capture_state(run)
}
/**
 * Keeps capture restricted to fresh, completed and recognized standard analysis attempts.
 */
fn capture_state(run: &RunRecord) -> Result<(), StoreError> {
    let attempt = run.executions.last().ok_or_else(|| {
        conflict("Complete an analysis or simulation before creating a review revision.")
    })?;
    let execution = &attempt.execution;
    if run
        .executions
        .iter()
        .any(|attempt| attempt.ownership_active())
        || !run.workflow_id.is_empty()
        || !matches!(run.mode.as_str(), "AnalyzeOnly" | "FullFlow")
        || !valid_id(&execution.execution_id)
        || execution.state != "completed"
        || attempt.request.expected_updated_at != run.updated_at
        || !matches!(execution.recognized_kind(), Some("analysis" | "simulation"))
        || (!execution.dry_run && execution.analysis_outcome.as_deref() != Some("ready"))
    {
        return Err(conflict(
            "Only a fresh completed standard analysis with ready outcome, or a complete simulation sample, can be captured.",
        ));
    }
    Ok(())
}
/**
 * Uses the existing safe-ID and link boundary before resolving a review-owned path.
 */
fn safe_path(root: &Path, relative: &str) -> Result<PathBuf, StoreError> {
    crate::runner::reject_link(root).map_err(|_| conflict(UNSAFE))?;
    let mut path = root.to_owned();
    for part in Path::new(relative).components() {
        let Component::Normal(part) = part else {
            return Err(conflict(UNSAFE));
        };
        if part.to_string_lossy().contains([':', '\\']) {
            return Err(conflict(UNSAFE));
        }
        path.push(part);
        exact_case(&path)?;
        match fs::symlink_metadata(&path) {
            Ok(_) => crate::runner::reject_link(&path).map_err(|_| conflict(UNSAFE))?,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => return Err(conflict(UNSAFE)),
        }
    }
    Ok(path)
}
/**
 * Rejects case-colliding or case-mismatched ancestors without unbounded directory enumeration.
 */
fn exact_case(path: &Path) -> Result<(), StoreError> {
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
        return Err(conflict(UNSAFE));
    };
    if !parent.is_dir() {
        return Ok(());
    }
    let mut found = false;
    for (index, entry) in fs::read_dir(parent)
        .map_err(|_| conflict(UNSAFE))?
        .enumerate()
    {
        if index >= MAX_STORAGE_ENTRIES {
            return Err(conflict(UNSAFE));
        }
        let entry = entry.map_err(|_| conflict(UNSAFE))?;
        if entry
            .file_name()
            .to_string_lossy()
            .eq_ignore_ascii_case(&name.to_string_lossy())
        {
            if found || entry.file_name() != name {
                return Err(conflict(UNSAFE));
            }
            found = true;
        }
    }
    Ok(())
}

/**
 * Opens only bounded regular files after rejecting linked ancestors.
 */
fn read_file(root: &Path, relative: &str, maximum: u64) -> Result<Option<Vec<u8>>, StoreError> {
    let path = safe_path(root, relative)?;
    let metadata = match fs::symlink_metadata(&path) {
        Ok(value) => value,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(conflict(UNSAFE)),
    };
    if !metadata.is_file() || metadata.len() > maximum {
        return Err(conflict(UNSAFE));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(conflict(UNSAFE));
        }
    }
    let mut bytes = Vec::new();
    File::open(path)
        .map_err(|_| conflict(UNSAFE))?
        .take(maximum + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| conflict(UNSAFE))?;
    if bytes.len() as u64 > maximum {
        return Err(conflict(UNSAFE));
    }
    Ok(Some(bytes))
}
/**
 * Uses the established per-document bounds rather than unrestricted artifact reads.
 */
fn maximum(path: &str) -> u64 {
    if path == CONTEXT {
        MAX_CONTEXT
    } else if path.ends_with(".md") {
        MAX_MARKDOWN
    } else {
        MAX_JSON
    }
}
/**
 * Computes lowercase SHA-256 with the approved portable RustCrypto implementation.
 */
pub(crate) fn digest(bytes: &[u8]) -> String {
    let mut encoded = String::with_capacity(HASH_LENGTH);
    for byte in Sha256::digest(bytes) {
        write!(encoded, "{byte:02x}").expect("Writing a digest to String cannot fail");
    }
    encoded
}
/**
 * Applies the original path:hash/newline manifest algorithm to the fixed file order.
 */
fn manifest_hash(entries: &[Entry]) -> String {
    let mut text = String::new();
    for entry in entries {
        text.push_str(&entry.path);
        text.push(':');
        text.push_str(entry.sha256.as_deref().unwrap_or("missing"));
        text.push('\n');
    }
    digest(text.as_bytes())
}
/**
 * Converts fixed captured bytes into a complete deterministic manifest.
 */
fn bundle(bytes: BTreeMap<String, Vec<u8>>) -> Result<Bundle, StoreError> {
    let length = bytes
        .values()
        .try_fold(0u64, |total, bytes| total.checked_add(bytes.len() as u64))
        .filter(|total| *total <= MAX_BYTES)
        .ok_or_else(|| conflict(UNSAFE))?;
    let entries: Vec<_> = FILES
        .iter()
        .map(|path| Entry {
            path: (*path).into(),
            length: bytes.get(*path).map_or(0, |value| value.len() as u64),
            sha256: bytes.get(*path).map(|value| digest(value)),
        })
        .collect();
    let hash = manifest_hash(&entries);
    Ok(Bundle {
        bytes,
        entries,
        hash,
        length,
    })
}
/**
 * Reads strict JSON only from an already bounded captured byte buffer.
 */
fn json_file(bundle: &Bundle, path: &str) -> Result<Value, StoreError> {
    serde_json::from_slice(bundle.bytes.get(path).ok_or_else(|| conflict(UNSAFE))?)
        .map_err(|_| conflict("A required structured analysis artifact is malformed."))
}
/**
 * Verifies the captured flat definitions/model map/profile snapshot agree without reading the live agent catalog.
 */
fn settings_hash(bytes: &BTreeMap<String, Vec<u8>>) -> Result<String, StoreError> {
    let parse = |path: &str| -> Result<Value, StoreError> {
        serde_json::from_slice(bytes.get(path).ok_or_else(|| conflict(UNSAFE))?)
            .map_err(|_| conflict(UNSAFE))
    };
    let profiles = parse(SETTINGS[2])?;
    let definitions = parse(SETTINGS[0])?;
    let models = parse(SETTINGS[1])?;
    let profiles = profiles.as_array().ok_or_else(|| conflict(UNSAFE))?;
    let definitions = definitions.as_array().ok_or_else(|| conflict(UNSAFE))?;
    let models = models.as_object().ok_or_else(|| conflict(UNSAFE))?;
    if profiles.len() != definitions.len()
        || profiles.len() != models.len()
        || profiles.len() > crate::agents::MAX_AGENTS
    {
        return Err(conflict(UNSAFE));
    }
    let mut ids = BTreeSet::new();
    for profile in profiles {
        let configuration: crate::agents::AgentConfiguration =
            serde_json::from_value(profile.clone()).map_err(|_| conflict(UNSAFE))?;
        let id = profile["agent"]["id"]
            .as_str()
            .filter(|id| valid_id(id))
            .ok_or_else(|| conflict(UNSAFE))?;
        if !ids.insert(id)
            || definitions
                .iter()
                .filter(|definition| definition["id"] == id)
                .count()
                != 1
            || !definitions
                .iter()
                .any(|definition| definition == &profile["agent"])
            || models.get(id) != Some(&crate::agents::model_choice(&configuration))
        {
            return Err(conflict(
                "Captured agent definitions, models and profiles do not match.",
            ));
        }
    }
    if !ids.contains("orchestrator") || !ids.contains("ba-analyst") {
        return Err(conflict(UNSAFE));
    }
    let mut manifest = String::new();
    for path in SETTINGS {
        manifest.push_str(path);
        manifest.push(':');
        manifest.push_str(&digest(bytes.get(path).ok_or_else(|| conflict(UNSAFE))?));
        manifest.push('\n');
    }
    Ok(digest(manifest.as_bytes()))
}
/**
 * Builds the original ordered input bundle plus a typed, non-self-referential review binding.
 */
fn live_bundle(data: &Path, run: &RunRecord) -> Result<Bundle, StoreError> {
    let root = crate::runner::attempt_run_folder(data, run).ok_or_else(|| conflict(UNSAFE))?;
    let relative = root.strip_prefix(data).map_err(|_| conflict(UNSAFE))?;
    safe_path(data, relative.to_str().ok_or_else(|| conflict(UNSAFE))?)?;
    let mut bytes = BTreeMap::new();
    let mut remaining = MAX_BYTES;
    for path in FILES.iter().filter(|path| **path != CONTEXT) {
        if let Some(value) = read_file(&root, path, maximum(path).min(remaining))? {
            remaining = remaining
                .checked_sub(value.len() as u64)
                .ok_or_else(|| conflict(UNSAFE))?;
            bytes.insert((*path).into(), value);
        }
    }
    if REQUIRED.iter().any(|path| !bytes.contains_key(*path)) {
        return Err(conflict(UNSAFE));
    }
    let settings = settings_hash(&bytes)?;
    let options: Value = serde_json::from_slice(
        bytes
            .get("run-options.json")
            .ok_or_else(|| conflict(UNSAFE))?,
    )
    .map_err(|_| conflict(UNSAFE))?;
    let intake_hash = materialization_binding(run, &bytes, &options)?;
    let attempt = run.executions.last().ok_or_else(|| conflict(UNSAFE))?;
    let context = Context {
        format: CONTEXT_VERSION.into(),
        ticket_key: run.ticket_key.clone(),
        execution_id: attempt.execution.execution_id.clone(),
        kind: attempt
            .execution
            .recognized_kind()
            .ok_or_else(|| conflict(UNSAFE))?
            .into(),
        dry_run: attempt.execution.dry_run,
        outcome: attempt.execution.analysis_outcome.clone(),
        intake_updated_at: attempt.request.expected_updated_at.clone(),
        saved_mode: run.standard_mode.clone(),
        workflow_id: run.workflow_id.clone(),
        agent_settings_hash: settings,
        saved_intake_hash: intake_hash,
    };
    let context = serde_json::to_vec(&context).map_err(|_| StoreError::Unavailable)?;
    if context.len() as u64 > MAX_CONTEXT || context.len() as u64 > remaining {
        return Err(conflict(UNSAFE));
    }
    bytes.insert(CONTEXT.into(), context);
    bundle(bytes)
}

/**
 * Binds physical worker inputs to authoritative saved intake, independently of the current agent catalog.
 */
fn materialization_binding(
    run: &RunRecord,
    bytes: &BTreeMap<String, Vec<u8>>,
    options: &Value,
) -> Result<String, StoreError> {
    let mut expected_options = crate::run_files::options(run);
    expected_options["mode"] = json!("AnalyzeOnly");
    expected_options["stopBeforeCode"] = json!(true);
    expected_options["maxConcurrentWorkers"] = json!(1);
    if options != &expected_options {
        return Err(conflict(
            "Captured run options no longer match the saved intake.",
        ));
    }
    let expected_inputs = crate::run_files::materialized_inputs(run);
    for path in ["source/ticket-input.md", "source/custom-prompt.md"] {
        if bytes.get(path).map(Vec::as_slice)
            != expected_inputs.get(path).map(|value| value.as_bytes())
        {
            return Err(conflict(
                "Captured task inputs no longer match the saved intake.",
            ));
        }
    }
    let profiles =
        serde_json::to_value(&run.agent_snapshot).map_err(|_| StoreError::Unavailable)?;
    let definitions: Vec<_> = run
        .agent_snapshot
        .iter()
        .map(|configuration| &configuration.agent)
        .collect();
    let definitions = serde_json::to_value(definitions).map_err(|_| StoreError::Unavailable)?;
    let models: BTreeMap<_, _> = run.agent_snapshot.iter().map(|configuration| (&configuration.agent.id, crate::agents::model_choice(configuration))).collect();
    for (path, expected) in [
        (SETTINGS[0], definitions),
        (SETTINGS[1], json!(models)),
        (SETTINGS[2], profiles.clone()),
    ] {
        let actual: Value =
            serde_json::from_slice(bytes.get(path).ok_or_else(|| conflict(UNSAFE))?)
                .map_err(|_| conflict(UNSAFE))?;
        if actual != expected {
            return Err(conflict(
                "Captured agent settings no longer match the run's frozen agent snapshot.",
            ));
        }
    }
    let provided: Vec<_> = [run.ticket_text.as_str(), run.custom_prompt.as_str()]
        .into_iter()
        .filter(|text| !text.trim().is_empty())
        .collect();
    let dry_run = run
        .executions
        .last()
        .is_none_or(|attempt| attempt.execution.dry_run);
    let ticket = if !dry_run {
        provided.join("\r\n\r\n")
    } else if run.source == "Jira" {
        let fetched: Value = serde_json::from_slice(
            bytes
                .get("source/ticket-fetch.json")
                .ok_or_else(|| conflict(UNSAFE))?,
        )
        .map_err(|_| conflict(UNSAFE))?;
        let text = fetched["ticketText"]
            .as_str()
            .filter(|text| !text.trim().is_empty())
            .ok_or_else(|| conflict(UNSAFE))?;
        if fetched["ticketKey"] != run.ticket_key
            || fetched["ticketId"] != run.source_ticket_id
            || fetched["ticketUrl"] != run.ticket_url
            || bytes.get("source/jira-ticket.md").map(Vec::as_slice) != Some(text.as_bytes())
        {
            return Err(conflict(UNSAFE));
        }
        format!("{text}\n\nUser context:\n{}", provided.join("\n\n"))
    } else {
        expected_inputs
            .get("source/ticket.md")
            .cloned()
            .ok_or_else(|| conflict(UNSAFE))?
    };
    if bytes.get("source/ticket.md").map(Vec::as_slice) != Some(ticket.as_bytes()) {
        return Err(conflict(
            "The analyzed task text no longer matches the captured task inputs.",
        ));
    }
    let canonical = json!({"options":crate::run_files::options(run),"autoTicket":run.auto_ticket,"ticketText":run.ticket_text,"customPrompt":run.custom_prompt,"agentSnapshot":profiles,"workflowSnapshot":run.workflow_snapshot});
    Ok(digest(
        &serde_json::to_vec(&canonical).map_err(|_| StoreError::Unavailable)?,
    ))
}

/**
 * Reuses the canonical runner's role/phase document ownership and exact returned-content checks.
 */
fn returned_documents(
    bundle: &Bundle,
    artifact: &Value,
    stage: usize,
) -> Result<Option<BTreeSet<String>>, StoreError> {
    let Some(documents) = artifact.get("artifactContents") else {
        return Ok(None);
    };
    let documents = documents.as_array().ok_or_else(|| conflict(UNSAFE))?;
    let mut seen = BTreeSet::new();
    for document in documents {
        let path = document["path"].as_str().ok_or_else(|| conflict(UNSAFE))?;
        let content = document["content"]
            .as_str()
            .filter(|value| !value.trim().is_empty())
            .ok_or_else(|| conflict(UNSAFE))?;
        let allowed = if stage == 1 {
            DOCUMENTS.contains(&path) && path != DOCUMENTS[1]
        } else if stage == 2 {
            path == DOCUMENTS[1] || ROLES.iter().any(|role| role.2 == path)
        } else {
            false
        };
        if !allowed
            || !seen.insert(path.to_owned())
            || content.len() as u64 > MAX_MARKDOWN
            || bundle.bytes.get(path).map(Vec::as_slice) != Some(content.as_bytes())
        {
            return Err(conflict(
                "Returned document paths or bytes conflict with the captured role output.",
            ));
        }
    }
    if stage == 1
        && DOCUMENTS
            .iter()
            .filter(|path| **path != DOCUMENTS[1])
            .any(|path| !seen.contains(*path))
    {
        return Err(conflict(UNSAFE));
    }
    if stage == 2 && !seen.contains(DOCUMENTS[1]) {
        return Err(conflict(UNSAFE));
    }
    Ok(Some(seen))
}

/**
 * Revalidates full structured role contracts and all readiness/agent-plan barriers before approval.
 */
fn validate_bundle(
    bundle: &Bundle,
    run: &RunRecord,
    revision: Option<&ReviewRevision>,
) -> Result<Value, StoreError> {
    let context_value = json_file(bundle, CONTEXT)?;
    let context: Context = serde_json::from_value(context_value).map_err(|_| conflict(UNSAFE))?;
    if !matches!(context.format.as_str(), CONTEXT_VERSION | PREVIOUS_CONTEXT_VERSION)
        || context.ticket_key != run.ticket_key
        || !valid_id(&context.execution_id)
        || !context.workflow_id.is_empty()
        || context.agent_settings_hash != settings_hash(&bundle.bytes)?
        || !matches!(
            (context.kind.as_str(), context.dry_run),
            ("analysis", false) | ("simulation", true)
        )
    {
        return Err(conflict(UNSAFE));
    }
    if let Some(revision) = revision
        && (revision.execution_id != context.execution_id
            || revision.kind != context.kind
            || revision.dry_run != context.dry_run
            || revision.intake_updated_at != context.intake_updated_at
            || revision.outcome != context.outcome)
    {
        return Err(conflict(UNSAFE));
    }
    let ba_schema: Value =
        serde_json::from_str(include_str!("../../runner/schemas/ba-analysis.schema.json"))
            .map_err(|_| StoreError::Unavailable)?;
    let orchestration_schema: Value = serde_json::from_str(include_str!(
        "../../runner/schemas/orchestrator-decision.schema.json"
    ))
    .map_err(|_| StoreError::Unavailable)?;
    if !schema_supported(&ba_schema) || !schema_supported(&orchestration_schema) {
        return Err(StoreError::Unavailable);
    }
    for (index, path) in STAGES.iter().enumerate() {
        let artifact = json_file(bundle, path)?;
        if !schema_valid(
            if index == 1 {
                &ba_schema
            } else {
                &orchestration_schema
            },
            &artifact,
        ) || artifact["ticketKey"] != run.ticket_key
            || !matches!(artifact["status"].as_str(), Some("ready" | "complete"))
            || (index != 1
                && artifact["currentPhase"] != if index == 0 { "intake" } else { "assignment" })
            || artifact["blockers"]
                .as_array()
                .is_some_and(|blockers| !blockers.is_empty())
        {
            return Err(conflict(
                "The structured analysis bundle is incomplete, malformed or contains blockers.",
            ));
        }
        returned_documents(bundle, &artifact, index)?;
    }
    for path in DOCUMENTS {
        let bytes = bundle.bytes.get(path).ok_or_else(|| conflict(UNSAFE))?;
        if std::str::from_utf8(bytes)
            .ok()
            .is_none_or(|text| text.trim().is_empty())
        {
            return Err(conflict(UNSAFE));
        }
    }
    let ba = json_file(bundle, STAGES[1])?;
    if ba["status"] != "ready"
        || ba["openQuestions"].as_array().is_none_or(|questions| {
            questions
                .iter()
                .any(|question| question["blocking"] == true)
        })
    {
        return Err(conflict(
            "Resolve all blocking questions before artifact approval.",
        ));
    }
    let decision = json_file(bundle, STAGES[2])?;
    let returned_assignments = returned_documents(bundle, &decision, 2)?;
    let explicit = decision.get("agentPlan");
    if explicit.is_some_and(|plan| plan.as_array().is_none_or(|plan| plan.len() != ROLES.len())) {
        return Err(conflict(
            "The implementation agent plan is incomplete or contradictory.",
        ));
    }
    let mut plan = Vec::new();
    for (id, flag, path) in ROLES {
        let entries: Vec<_> = explicit
            .and_then(Value::as_array)
            .map(|entries| {
                entries
                    .iter()
                    .filter(|entry| entry["agentId"] == id)
                    .collect()
            })
            .unwrap_or_default();
        let present = bundle.bytes.contains_key(path);
        let ba_required = ba["workstreams"][flag].as_bool().unwrap_or(false);
        let required = if explicit.is_some() {
            if entries.len() != 1 {
                return Err(conflict(UNSAFE));
            }
            entries[0]["required"]
                .as_bool()
                .ok_or_else(|| conflict(UNSAFE))?
        } else {
            ba_required || present
        };
        if required
            && returned_assignments
                .as_ref()
                .is_some_and(|paths| !paths.contains(path))
        {
            return Err(conflict(UNSAFE));
        }
        if (ba_required && !required)
            || (required && !present)
            || (explicit.is_some() && !required && present)
        {
            return Err(conflict(
                "The implementation agent plan conflicts with required work or assignment documents.",
            ));
        }
        if required
            && std::str::from_utf8(bundle.bytes.get(path).ok_or_else(|| conflict(UNSAFE))?)
                .ok()
                .is_none_or(|text| text.trim().is_empty())
        {
            return Err(conflict(UNSAFE));
        }
        let reason = if explicit.is_some() {
            entries[0]["reason"]
                .as_str()
                .filter(|value| !value.trim().is_empty())
                .ok_or_else(|| conflict(UNSAFE))?
        } else if required {
            "Selected by captured BA scope or assignment."
        } else {
            "No workstream or assignment selected."
        };
        plan.push(json!({"agentId":id,"required":required,"reason":reason,"assignmentPath":path}));
    }
    Ok(json!(plan))
}
/**
 * Scans only owned review storage with entry/depth bounds and no link following.
 */
fn storage_bytes(root: &Path, remaining: &mut usize, depth: usize) -> Result<u64, StoreError> {
    if depth > MAX_STORAGE_DEPTH {
        return Err(conflict(UNSAFE));
    }
    crate::runner::reject_link(root).map_err(|_| conflict(UNSAFE))?;
    let mut total = 0u64;
    for entry in fs::read_dir(root).map_err(|_| StoreError::Unavailable)? {
        *remaining = remaining
            .checked_sub(1)
            .ok_or_else(|| conflict("Owned review storage has reached its entry limit."))?;
        let entry = entry.map_err(|_| StoreError::Unavailable)?;
        let path = entry.path();
        crate::runner::reject_link(&path).map_err(|_| conflict(UNSAFE))?;
        let metadata = fs::symlink_metadata(&path).map_err(|_| StoreError::Unavailable)?;
        let length = if metadata.is_dir() {
            storage_bytes(&path, remaining, depth + 1)?
        } else if metadata.is_file() {
            metadata.len()
        } else {
            return Err(conflict(UNSAFE));
        };
        total = total.checked_add(length).ok_or_else(|| conflict(UNSAFE))?;
    }
    Ok(total)
}
/**
 * Counts all owned bytes, including unreferenced staging/orphans, before allocating a new snapshot.
 */
fn quota(
    root: &Path,
    parent: &Path,
    addition: u64,
    global_limit: u64,
    run_limit: u64,
) -> Result<(), StoreError> {
    let mut global_remaining = MAX_STORAGE_ENTRIES;
    let mut run_remaining = MAX_STORAGE_ENTRIES;
    if storage_bytes(root, &mut global_remaining, 0)?
        .checked_add(addition)
        .is_none_or(|value| value > global_limit)
        || storage_bytes(parent, &mut run_remaining, 0)?
            .checked_add(addition)
            .is_none_or(|value| value > run_limit)
    {
        return Err(conflict(
            "Owned review storage quota reached. Published history and orphans are retained; request a separately reviewed cleanup.",
        ));
    }
    Ok(())
}

/**
 * Creates only validated review-owned parents, preserving every published directory.
 */
fn review_parent(data: &Path, key: &str) -> Result<PathBuf, StoreError> {
    if !valid_id(key) {
        return Err(conflict(UNSAFE));
    }
    let mut root = fs::canonicalize(data).map_err(|_| StoreError::Unavailable)?;
    crate::runner::reject_link(data).map_err(|_| conflict(UNSAFE))?;
    for part in [ROOT, key] {
        root.push(part);
        match fs::create_dir(&root) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
            Err(_) => return Err(StoreError::Unavailable),
        };
        crate::runner::reject_link(&root).map_err(|_| conflict(UNSAFE))?;
        if !root.is_dir() {
            return Err(conflict(UNSAFE));
        }
    }
    Ok(root)
}
/**
 * Writes fresh staging files with synchronization before directory publication.
 */
fn write_file(root: &Path, relative: &str, bytes: &[u8]) -> Result<(), StoreError> {
    let path = root.join(relative);
    fs::create_dir_all(path.parent().ok_or(StoreError::Unavailable)?)
        .map_err(|_| StoreError::Unavailable)?;
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(path)
        .map_err(|_| StoreError::Unavailable)?;
    file.write_all(bytes)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all())
        .map_err(|_| StoreError::Unavailable)
}
/**
 * Atomically renames a complete snapshot before the caller publishes its catalog descriptor.
 */
pub(crate) fn capture(
    data: &Path,
    run: &RunRecord,
    request: CaptureRequest,
) -> Result<ReviewRevision, StoreError> {
    guards(run, &request)?;
    if run.review_revisions.len() >= MAX_REVISIONS {
        return Err(conflict(
            "This run reached its review revision limit; retained history is never deleted automatically.",
        ));
    }
    let bytes = live_bundle(data, run)?;
    validate_bundle(&bytes, run, None)?;
    let parent = review_parent(data, &run.ticket_key)?;
    let root = parent.parent().ok_or(StoreError::Unavailable)?;
    let addition = bytes
        .length
        .checked_add(MAX_MANIFEST)
        .ok_or_else(|| conflict(UNSAFE))?;
    quota(root, &parent, addition, MAX_GLOBAL_BYTES, MAX_RUN_BYTES)?;
    let temporary = tempfile::Builder::new()
        .prefix(".staging-")
        .tempdir_in(&parent)
        .map_err(|_| StoreError::Unavailable)?;
    for (path, content) in &bytes.bytes {
        write_file(temporary.path(), path, content)?;
    }
    let manifest = serde_json::to_vec_pretty(&Manifest {
        hash_version: HASH_VERSION,
        content_hash: bytes.hash.clone(),
        files: bytes.entries,
    })
    .map_err(|_| StoreError::Unavailable)?;
    if manifest.len() as u64 > MAX_MANIFEST {
        return Err(conflict(UNSAFE));
    }
    write_file(temporary.path(), MANIFEST, &manifest)?;
    let revision = ReviewRevision {
        revision_id: format!(
            "review-{}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        ),
        execution_id: request.expected_execution_id.clone(),
        kind: run
            .executions
            .last()
            .and_then(|attempt| attempt.execution.recognized_kind())
            .ok_or_else(|| conflict(UNSAFE))?
            .into(),
        dry_run: run
            .executions
            .last()
            .is_none_or(|attempt| attempt.execution.dry_run),
        outcome: run
            .executions
            .last()
            .and_then(|attempt| attempt.execution.analysis_outcome.clone()),
        captured_at: Utc::now().to_rfc3339(),
        intake_updated_at: request.expected_updated_at.clone(),
        hash_version: HASH_VERSION,
        content_hash: bytes.hash.clone(),
        byte_length: bytes.length,
        capture_request: request,
        approval: None,
    };
    if live_bundle(data, run)?.hash != revision.content_hash
        || read_snapshot_at(temporary.path(), &revision)?.hash != revision.content_hash
    {
        return Err(conflict(UNSAFE));
    }
    let destination = parent.join(&revision.revision_id);
    if destination.exists() {
        return Err(conflict(
            "The review identity already exists. Retry with a fresh explicit action.",
        ));
    }
    fs::rename(temporary.path(), destination).map_err(|_| StoreError::Unavailable)?;
    Ok(revision)
}
/**
 * Resolves only a catalog-published safe review identity inside owned storage.
 */
fn snapshot_root(
    data: &Path,
    run: &RunRecord,
    revision: &ReviewRevision,
) -> Result<PathBuf, StoreError> {
    if !valid_id(&revision.revision_id)
        || !valid_id(&run.ticket_key)
        || !valid_id(&revision.execution_id)
        || revision.hash_version != HASH_VERSION
    {
        return Err(conflict(UNSAFE));
    }
    safe_path(
        data,
        &format!("{ROOT}/{}/{}", run.ticket_key, revision.revision_id),
    )
}
/**
 * Rehashes exact snapshot bytes and validates the manifest's fixed order/missing-file claims.
 */
fn read_snapshot_at(root: &Path, revision: &ReviewRevision) -> Result<Bundle, StoreError> {
    let manifest: Manifest = serde_json::from_slice(
        &read_file(root, MANIFEST, MAX_MANIFEST)?.ok_or_else(|| conflict(UNSAFE))?,
    )
    .map_err(|_| conflict(UNSAFE))?;
    let mut bytes = BTreeMap::new();
    let mut remaining = MAX_BYTES;
    for path in FILES {
        if let Some(value) = read_file(root, path, maximum(path).min(remaining))? {
            remaining = remaining
                .checked_sub(value.len() as u64)
                .ok_or_else(|| conflict(UNSAFE))?;
            bytes.insert(path.into(), value);
        }
    }
    if REQUIRED
        .into_iter()
        .chain(DOCUMENTS)
        .chain(STAGES)
        .chain([CONTEXT])
        .any(|path| !bytes.contains_key(path))
    {
        return Err(conflict(UNSAFE));
    }
    let bundle = bundle(bytes)?;
    if manifest.hash_version != HASH_VERSION
        || manifest.files != bundle.entries
        || manifest.content_hash != bundle.hash
        || revision.content_hash != bundle.hash
        || revision.byte_length != bundle.length
    {
        return Err(conflict(UNSAFE));
    }
    Ok(bundle)
}
/**
 * Derives currentness from execution and intake identity without changing historical records.
 */
fn current(run: &RunRecord, revision: &ReviewRevision) -> bool {
    run.review_revisions
        .last()
        .is_some_and(|latest| latest.revision_id == revision.revision_id)
        && run.executions.last().is_some_and(|attempt| {
            attempt.execution.execution_id == revision.execution_id
                && attempt.execution.recognized_kind() == Some(revision.kind.as_str())
                && attempt.execution.dry_run == revision.dry_run
                && attempt.execution.state == "completed"
        })
        && run.updated_at == revision.intake_updated_at
}
/**
 * Projects lightweight review history; selected-detail/action requests establish cryptographic integrity.
 */
pub(crate) fn summary(run: &RunRecord, revision: &ReviewRevision) -> Value {
    let current = current(run, revision);
    let approved = current
        && !revision.dry_run
        && revision.kind == "analysis"
        && revision.approval.as_ref().is_some_and(|approval| {
            approval.scope == SCOPE
                && approval.content_hash == revision.content_hash
                && approval.approved_review_version == run.review_version
        });
    json!({"revisionId":revision.revision_id,"executionId":revision.execution_id,"kind":revision.kind,"dryRun":revision.dry_run,"outcome":revision.outcome,"capturedAt":revision.captured_at,"intakeUpdatedAt":revision.intake_updated_at,"hashVersion":revision.hash_version,"contentHash":revision.content_hash,"byteLength":revision.byte_length,"current":current,"stale":!current,"approved":approved,"approvedAt":revision.approval.as_ref().map(|approval| &approval.approved_at),"approvalScope":revision.approval.as_ref().map(|approval| &approval.scope)})
}
/**
 * Advertises bounded snapshot capture without hashing every revision during run polling.
 */
pub(crate) fn projection(data: &Path, run: &RunRecord) -> Value {
    let reason = capture_state(run).and_then(|()| {
        let id = &run
            .executions
            .last()
            .ok_or_else(|| conflict(UNSAFE))?
            .execution
            .execution_id;
        if run
            .review_revisions
            .iter()
            .any(|revision| &revision.execution_id == id)
        {
            return Err(conflict(
                "This attempt already has an immutable review revision.",
            ));
        }
        if run.review_revisions.len() >= MAX_REVISIONS {
            return Err(conflict("This run reached its review revision limit."));
        }
        let root = crate::runner::attempt_run_folder(data, run).ok_or_else(|| conflict(UNSAFE))?;
        for path in REQUIRED.into_iter().chain(DOCUMENTS).chain(STAGES) {
            let file = safe_path(&root, path)?;
            let metadata = fs::metadata(file).map_err(|_| conflict(UNSAFE))?;
            if !metadata.is_file() || metadata.len() > maximum(path) {
                return Err(conflict(UNSAFE));
            }
        }
        Ok(())
    });
    let message = match &reason {
        Ok(()) => "Capture these completed artifacts as an immutable review revision.".to_owned(),
        Err(StoreError::Conflict(message)) => message.clone(),
        Err(_) => "Review capture is unavailable.".into(),
    };
    json!({"reviewVersion":run.review_version,"currentReviewRevisionId":run.review_revisions.last().filter(|revision| current(run, revision)).map(|revision| &revision.revision_id),"reviewRevisions":run.review_revisions.iter().map(|revision| summary(run,revision)).collect::<Vec<_>>(),"reviewCapabilities":{"canCapture":reason.is_ok(),"captureReason":message}})
}
/**
 * Revalidates live and immutable bytes before an explicit real artifact-only approval.
 */
pub(crate) fn approve_ready(
    data: &Path,
    run: &RunRecord,
    revision: &ReviewRevision,
) -> Result<(), StoreError> {
    capture_state(run)?;
    if !current(run, revision)
        || revision.dry_run
        || revision.kind != "analysis"
        || revision.outcome.as_deref() != Some("ready")
        || run.mode != "FullFlow"
        || !run.workflow_id.is_empty()
    {
        return Err(conflict(
            "Only the current fresh real FullFlow analysis may receive artifact approval. Samples and history remain read-only.",
        ));
    }
    let snapshot = read_snapshot_at(&snapshot_root(data, run, revision)?, revision)?;
    validate_bundle(&snapshot, run, Some(revision))?;
    let context: Context =
        serde_json::from_value(json_file(&snapshot, CONTEXT)?).map_err(|_| conflict(UNSAFE))?;
    if context.saved_mode != "FullFlow" || live_bundle(data, run)?.hash != snapshot.hash {
        return Err(conflict(UNSAFE));
    }
    Ok(())
}
/**
 * Returns verified selected-revision metadata without reading unrelated history or starting workers.
 */
pub(crate) fn detail(data: &Path, run: &RunRecord, revision: &ReviewRevision) -> Value {
    let mut value = summary(run, revision);
    let verified =
        snapshot_root(data, run, revision).and_then(|root| read_snapshot_at(&root, revision));
    let (integrity, files, agent_plan, reason) = match &verified {
        Ok(bundle) => {
            let plan = validate_bundle(bundle, run, Some(revision));
            let files: Vec<_> = bundle
                .entries
                .iter()
                .filter(|entry| entry.sha256.is_some())
                .map(|entry| RunFile {
                    relative_path: entry.path.clone(),
                    length: entry.length,
                    last_write_utc: revision.captured_at.clone(),
                })
                .collect();
            let reason = match &plan {
                Ok(_) => "The immutable artifact bundle is intact.",
                Err(_) => "The immutable artifact bundle is not eligible for approval.",
            };
            (
                "valid",
                files,
                plan.unwrap_or_else(|_| json!([])),
                reason.to_owned(),
            )
        }
        Err(_) => ("unavailable", Vec::new(), json!([]), UNSAFE.into()),
    };
    let readiness = verified
        .as_ref()
        .map_err(|_| conflict(UNSAFE))
        .and_then(|_| approve_ready(data, run, revision));
    let reason = if let Err(StoreError::Conflict(message)) = &readiness {
        message.clone()
    } else {
        reason
    };
    if verified.is_err() || readiness.is_err() {
        value["approved"] = json!(false);
    }
    value["ticketKey"] = json!(run.ticket_key);
    value["reviewVersion"] = json!(run.review_version);
    value["integrity"] = json!(integrity);
    value["canApprove"] = json!(readiness.is_ok() && value["approved"] != true);
    value["canImplement"] = json!(false);
    value["reason"] = json!(reason);
    value["files"] = json!(files);
    value["agentPlan"] = agent_plan;
    value
}
/**
 * Serves literal bytes from one verified snapshot and echoes the exact revision/hash binding.
 */
pub(crate) fn file(
    data: &Path,
    run: &RunRecord,
    revision: &ReviewRevision,
    relative: &str,
    expected_hash: &str,
) -> Result<Value, StoreError> {
    if expected_hash != revision.content_hash
        || expected_hash.len() != HASH_LENGTH
        || !expected_hash
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
    {
        return Err(conflict(STALE));
    }
    if !FILES.contains(&relative) {
        return Err(StoreError::NotFound);
    }
    let bundle = read_snapshot_at(&snapshot_root(data, run, revision)?, revision)?;
    let bytes = bundle.bytes.get(relative).ok_or(StoreError::NotFound)?;
    let count = bytes.len().min(MAX_MARKDOWN as usize);
    let truncated = count != bytes.len();
    Ok(
        json!({"ticketKey":run.ticket_key,"executionId":revision.execution_id,"revisionId":revision.revision_id,"contentHash":bundle.hash,"relativePath":relative,"length":bytes.len(),"lastWriteUtc":revision.captured_at,"readable":true,"truncated":truncated,"content":String::from_utf8_lossy(&bytes[..count]),"message":if truncated {"Preview truncated to 1 MiB."} else {""}}),
    )
}
/**
 * Returns the common guard tuple without accepting a second interpretation of approval inputs.
 */
pub(crate) fn approval_guard(request: &ApprovalRequest) -> CaptureRequest {
    CaptureRequest {
        expected_execution_id: request.expected_execution_id.clone(),
        expected_updated_at: request.expected_updated_at.clone(),
        expected_review_version: request.expected_review_version,
        request_id: request.request_id.clone(),
    }
}
/**
 * Records an acknowledgement only after the store has validated every guard and digest.
 */
pub(crate) fn acknowledgement(request: ApprovalRequest, version: u64) -> Approval {
    Approval {
        scope: SCOPE.into(),
        approved_at: Utc::now().to_rfc3339(),
        content_hash: request.content_hash.clone(),
        request,
        approved_review_version: version,
    }
}

/**
 * Applies the existing immutable-review schema and saved-intake binding to fixed broker SAMPLE output.
 */
pub(crate) fn validate_broker_sample(data: &Path, run: &RunRecord) -> Result<(), StoreError> {
    let bundle = live_bundle(data, run)?;
    validate_bundle(&bundle, run, None)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    /**
     * Checks independent Node/OpenSSL oracle vectors for SHA-256 and the original manifest algorithm.
     */
    #[test]
    fn sha256_and_ordered_missing_markers_match_independent_oracles() {
        assert_eq!(
            digest(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            digest(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let entries = vec![
            Entry {
                path: "source/ticket.md".into(),
                length: 3,
                sha256: Some(digest(b"abc")),
            },
            Entry {
                path: "analysis/requirements.md".into(),
                length: 0,
                sha256: None,
            },
        ];
        assert_eq!(
            manifest_hash(&entries),
            "264bf55ed954f88c5ded5f5f6811ae5a68e6248584113dbaf65ef317da42e2e4"
        );
    }
    /**
     * Numeric bounds are enforced and new unsupported schema validation constructs fail closed.
     */
    #[test]
    fn schema_numeric_bounds_and_keyword_audit_are_explicit() {
        let schema = json!({"type":"integer","minimum":1});
        assert!(schema_supported(&schema));
        assert!(!schema_valid(&schema, &json!(0)));
        assert!(!schema_valid(&schema, &json!(-1)));
        assert!(schema_valid(&schema, &json!(1)));
        assert!(!schema_supported(
            &json!({"type":"string","pattern":"trusted"})
        ));
        assert!(!schema_supported(
            &json!({"type":"object","properties":{"nested":{"type":"string","pattern":"trusted"}}})
        ));
    }
    /**
     * Physical orphan/staging bytes consume both quotas and are never adopted or deleted.
     */
    #[test]
    fn orphan_bytes_count_toward_quota_and_versions_cannot_wrap() {
        let data = tempfile::tempdir().unwrap();
        let run = data.path().join("run-a");
        fs::create_dir_all(run.join(".staging-retained")).unwrap();
        fs::write(run.join(".staging-retained/orphan"), b"1234567890").unwrap();
        assert!(quota(data.path(), &run, 5, 15, 15).is_ok());
        assert!(quota(data.path(), &run, 5, 14, 15).is_err());
        assert!(quota(data.path(), &run, 5, 15, 14).is_err());
        assert!(run.join(".staging-retained/orphan").is_file());
        assert!(next_version(MAX_REVIEW_VERSION).is_err());
        assert!(next_version(u64::MAX).is_err());
    }
}
