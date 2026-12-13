//! Bounded previews for saved intake and run-owned output files.

use crate::{
    runs::{INTAKE, NOT_STARTED, RUNNER_MESSAGE, RunRecord},
    storage::StoreError,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

const RUN_DIRECTORY: &str = "runs";
const MAX_FILES: usize = 500;
const MAX_DEPTH: usize = 8;
const MAX_SCANNED_ENTRIES: usize = 2000;
const MAX_PREVIEW_BYTES: usize = 1024 * 1024;
const MAX_SCREENSHOT_BYTES: usize = 4 * MAX_PREVIEW_BYTES;
const SCREENSHOT_ROOT: &str = "verification/evidence/";
const SCREENSHOT_LIMIT_MESSAGE: &str = "Screenshot exceeds the 4 MiB preview limit.";
const ROOT_FILES: [&str; 7] = [
    "run-options.json",
    "custom-workflow.json",
    "agent-profiles.json",
    "state.json",
    "agent-definitions.json",
    "agent-models.json",
    "dashboard-start.json",
];
const ALLOWED_ROOTS: [&str; 8] = [
    "source",
    "analysis",
    "assignments",
    "implementation",
    "review",
    "verification",
    "requests",
    "logs",
];
const TEXT_EXTENSIONS: [&str; 26] = [
    "bat", "cmd", "config", "cs", "csproj", "css", "html", "json", "jsonl", "log", "md", "props",
    "ps1", "sql", "targets", "txt", "ts", "tsx", "xml", "yaml", "yml", "csv", "js", "jsx", "rs",
    "toml",
];
const BLOCKED_NAMES: [&str; 12] = [
    ".git",
    ".codex",
    ".aws",
    ".azure",
    ".ssh",
    ".npmrc",
    "node_modules",
    "target",
    "id_rsa",
    "id_ed25519",
    "credentials",
    "secrets",
];
const BLOCKED_EXTENSIONS: [&str; 9] = [
    "pem", "pfx", "p12", "key", "crt", "cer", "kdbx", "jks", "keystore",
];
const RESERVED_NAMES: [&str; 7] = ["con", "prn", "aux", "nul", "conin$", "conout$", "clock$"];
const ACTIVITY_LOG: &str = "logs/dashboard.log";

/**
 * Describes a saved input or bounded output entry without returning its contents.
 */
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunFile {
    /**
     * Safe run-relative artifact or log identifier.
     */
    pub relative_path: String,
    /**
     * Content length in bytes before preview truncation.
     */
    pub length: u64,
    /**
     * Last committed or observed file modification timestamp.
     */
    pub last_write_utc: String,
}

/**
 * Retains the literal text-preview response and optionally carries a screenshot.
 */
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileContent {
    /**
     * Immutable server-generated identity, independent of untrusted ticket text.
     */
    pub ticket_key: String,
    /**
     * Captured output attempt identity, empty when this run has no execution.
     */
    pub execution_id: String,
    /**
     * Safe run-relative artifact or log identifier.
     */
    pub relative_path: String,
    /**
     * Content length in bytes before preview truncation.
     */
    pub length: u64,
    /**
     * Last committed or observed file modification timestamp.
     */
    pub last_write_utc: String,
    /**
     * Whether a literal text preview is available.
     */
    pub readable: bool,
    /**
     * Whether the content exceeds the preview bound.
     */
    pub truncated: bool,
    /**
     * Literal bounded text; clients must not execute or render it as HTML.
     */
    pub content: String,
    /**
     * Optional bounded raster image encoded as an inline data URL.
     */
    #[serde(skip_serializing_if = "Option::is_none")]
    pub image_data_url: Option<String>,
    /**
     * Preview availability or truncation explanation.
     */
    pub message: String,
}

/**
 * Exposes normalized execution options without asserting a checkout identity or a running worker.
 */
pub fn options(run: &RunRecord) -> Value {
    let mut options = json!({"source":run.source,"ticketId":run.source_ticket_id,"ticketUrl":run.ticket_url,
        "repositoryId":run.repository_id,"ticketKey":run.ticket_key,"projectHint":run.project_hint,
        "projectRoot":run.project_root,"maxConcurrentWorkers":run.max_concurrent_workers,
        "mode":run.mode,"standardMode":run.standard_mode,"stopBeforeCode":run.stop_before_code,
        "workflowId":run.workflow_id,"workflowName":run.workflow_name,"checkOptions":run.check_options});
    if let Some(limit) = run.max_fix_rounds {
        options["maxFixRounds"] = json!(limit);
    }
    if !run.repository_targets.is_empty() {
        options["repositoryTargets"] = json!(run.repository_targets);
    }
    if !run.repository_plan.is_empty() {
        options["repositoryPlan"] = json!(run.repository_plan);
    }
    options
}

/**
 * Derives input previews and intake activity directly from the committed run record.
 */
fn inputs(run: &RunRecord) -> BTreeMap<String, String> {
    let ticket = if run.ticket_text.is_empty() && run.source == "Jira" {
        format!(
            "# Jira {}\n\n{}\n\nTicket retrieval has not started.\n",
            run.source_ticket_id, run.ticket_url
        )
    } else {
        run.ticket_text.clone()
    };
    let mut files = BTreeMap::from([
        ("source/ticket.md".into(), ticket),
        ("source/ticket-input.md".into(), run.ticket_text.clone()),
        ("source/custom-prompt.md".into(), run.custom_prompt.clone()),
        (
            "run-options.json".into(),
            serde_json::to_string_pretty(&options(run)).expect("serializable run options"),
        ),
        (
            "agent-profiles.json".into(),
            serde_json::to_string_pretty(&run.agent_snapshot).expect("serializable agent snapshot"),
        ),
        (
            ACTIVITY_LOG.into(),
            run.events
                .iter()
                .map(|event| format!("{} {}\n", event.timestamp, event.message))
                .collect(),
        ),
    ]);
    if let Some(workflow) = &run.workflow_snapshot {
        files.insert(
            "custom-workflow.json".into(),
            serde_json::to_string_pretty(workflow).expect("serializable workflow snapshot"),
        );
    }
    files
}

/**
 * Materializes the same validated input shape used by existing phase-three literal previews.
 */
pub fn materialized_inputs(run: &RunRecord) -> BTreeMap<String, String> {
    inputs(run)
}

/**
 * Keeps attempt output tied to its immutable inputs even when inactive intake is later edited.
 */
fn displayed_inputs(run: &RunRecord) -> BTreeMap<String, String> {
    if run.executions.is_empty() {
        inputs(run)
    } else {
        let mut files: BTreeMap<_, _> = inputs(run)
            .into_iter()
            .filter(|(relative, _)| relative == ACTIVITY_LOG)
            .collect();
        if let Some(report) = checkpoint(run) {
            files.extend(report.artifacts());
        }
        files
    }
}

/**
 * Resolves the simulation report committed with the latest owned attempt.
 */
fn checkpoint(run: &RunRecord) -> Option<&crate::workflow_simulation::Report> {
    let attempt = run.executions.last()?;
    attempt.workflow_report.as_ref().filter(|report| attempt.execution.is_workflow_simulation()
        && report.execution_id == attempt.execution.execution_id
        && !attempt.ownership_active())
}

/**
 * Rejects traversal, hidden credentials, absolute paths, and alternate data streams.
 */
fn allowed(relative: &str) -> bool {
    if relative.is_empty()
        || relative.contains(['\\', ':'])
        || relative.chars().any(char::is_control)
    {
        return false;
    }
    let parts: Vec<_> = relative.split('/').collect();
    if parts.iter().any(|part| {
        let part = part.to_ascii_lowercase();
        let stem = part.split('.').next().unwrap_or_default();
        part.is_empty()
            || part.ends_with(['.', ' '])
            || RESERVED_NAMES.contains(&stem)
            || stem
                .strip_prefix("com")
                .or_else(|| stem.strip_prefix("lpt"))
                .is_some_and(|number| {
                    number.len() == 1 && matches!(number.as_bytes()[0], b'1'..=b'9')
                })
            || part.starts_with("id_rsa")
            || part.starts_with("id_ed25519")
            || part.contains("private-key")
            || matches!(part.as_str(), "." | "..")
            || part.starts_with(".env")
            || part.contains("credential")
            || part.contains("secret")
            || BLOCKED_NAMES.contains(&part.as_str())
            || BLOCKED_EXTENSIONS.contains(&part.rsplit('.').next().unwrap_or_default())
    }) {
        return false;
    }
    (parts.len() > 1 && ALLOWED_ROOTS.contains(&parts[0]))
        || (parts.len() == 1 && ROOT_FILES.contains(&relative))
}

/**
 * Treats Unix symbolic links and Windows directory junctions as linked filesystem entries.
 */
fn linked(metadata: &fs::Metadata) -> bool {
    if metadata.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        if metadata.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/**
 * Resolves only an existing, unlinked output root inside the independent data directory.
 */
pub(crate) fn output_root(data: &Path, run: &RunRecord) -> Option<PathBuf> {
    let latest = run.executions.last();
    if latest.is_some_and(|attempt| attempt.workflow_report.is_some()) {
        return None;
    }
    let interrupted_workflow = latest.is_some_and(|attempt| {
        attempt.execution.is_workflow_simulation()
            && matches!(attempt.execution.state.as_str(), "failed" | "cancelled")
    });
    if let Some(attempt) = latest
        && (attempt
            .execution
            .executor
            .as_deref()
            .is_some_and(|kind| kind != "native")
            || attempt.broker.is_some())
        && (attempt.ownership_active()
            || (attempt.execution.state != "completed" && !interrupted_workflow))
    {
        return None;
    }
    if !crate::domain::valid_id(&run.ticket_key) {
        return None;
    }
    let candidate = crate::runner::attempt_run_folder(data, run)
        .unwrap_or_else(|| data.join(RUN_DIRECTORY).join(&run.ticket_key));
    let relative = candidate.strip_prefix(data).ok()?;
    let mut current = data.to_owned();
    if linked(&fs::symlink_metadata(&current).ok()?) {
        return None;
    }
    for component in relative.components() {
        if !matches!(component, std::path::Component::Normal(_)) {
            return None;
        }
        current.push(component);
        let metadata = fs::symlink_metadata(&current).ok()?;
        if linked(&metadata) || !metadata.is_dir() {
            return None;
        }
    }
    let root = fs::canonicalize(data).ok()?;
    let canonical = fs::canonicalize(current).ok()?;
    canonical.strip_prefix(&root).ok()?;
    if interrupted_workflow {
        let marker = canonical.join(crate::workflow_simulation::INTERRUPTED_REPORT_MARKER);
        let metadata = match fs::symlink_metadata(marker) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => fs::symlink_metadata(
                canonical.join(crate::workflow_simulation::PREVIOUS_INTERRUPTED_REPORT_MARKER),
            )
            .ok()?,
            Err(_) => return None,
        };
        if linked(&metadata) || !metadata.is_file() {
            return None;
        }
    }
    Some(canonical)
}

/**
 * Checks every ancestor before opening a file and rechecks the canonical run boundary.
 */
fn output_file(data: &Path, run: &RunRecord, relative: &str) -> Option<PathBuf> {
    if !allowed(relative) {
        return None;
    }
    let root = output_root(data, run)?;
    let mut candidate = root.clone();
    for part in relative.split('/') {
        candidate.push(part);
        if linked(&fs::symlink_metadata(&candidate).ok()?) {
            return None;
        }
    }
    let canonical = fs::canonicalize(candidate).ok()?;
    let relative = canonical
        .strip_prefix(&root)
        .ok()?
        .to_string_lossy()
        .replace('\\', "/");
    (canonical.is_file() && allowed(&relative)).then_some(canonical)
}

/**
 * Walks only known output categories, with explicit depth and entry bounds.
 */
fn collect(
    root: &Path,
    folder: &Path,
    depth: usize,
    files: &mut BTreeMap<String, RunFile>,
    remaining: &mut usize,
) {
    if depth > MAX_DEPTH || files.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if files.len() >= MAX_FILES || *remaining == 0 {
            break;
        }
        *remaining -= 1;
        let path = entry.path();
        let Ok(relative) = path.strip_prefix(root) else {
            continue;
        };
        let relative = relative.to_string_lossy().replace('\\', "/");
        if !allowed(&relative) && !(depth == 0 && ALLOWED_ROOTS.contains(&relative.as_str())) {
            continue;
        }
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            continue;
        };
        if linked(&metadata) {
            continue;
        }
        if metadata.is_dir() {
            collect(root, &path, depth + 1, files, remaining);
        } else if metadata.is_file() && allowed(&relative) {
            let timestamp = metadata
                .modified()
                .ok()
                .map(chrono::DateTime::<chrono::Utc>::from)
                .map(|value| value.to_rfc3339())
                .unwrap_or_default();
            files.entry(relative.clone()).or_insert(RunFile {
                relative_path: relative,
                length: metadata.len(),
                last_write_utc: timestamp,
            });
        }
    }
}

/**
 * Combines real output metadata with reserved saved-input previews, preferring committed inputs.
 */
pub fn list(data: &Path, run: &RunRecord) -> Vec<RunFile> {
    let checkpoint = checkpoint(run);
    let mut files: BTreeMap<_, _> = displayed_inputs(run)
        .into_iter()
        .map(|(path, content)| {
            let last_write = checkpoint.filter(|_| path != ACTIVITY_LOG)
                .map_or(&run.updated_at, |report| &report.updated_at);
            (
                path.clone(),
                RunFile {
                    relative_path: path,
                    length: content.len() as u64,
                    last_write_utc: last_write.clone(),
                },
            )
        })
        .collect();
    let mut remaining = MAX_SCANNED_ENTRIES;
    if let Some(root) = output_root(data, run) {
        collect(&root, &root, 0, &mut files, &mut remaining);
    }
    files.into_values().collect()
}

/**
 * Restricts raster previews to the QA evidence subtree and known extensions.
 */
fn screenshot_media_type(relative: &str, extension: &str) -> Option<&'static str> {
    if !relative.starts_with(SCREENSHOT_ROOT) {
        return None;
    }
    match extension {
        "png" => Some("image/png"),
        "jpg" | "jpeg" => Some("image/jpeg"),
        "webp" => Some("image/webp"),
        _ => None,
    }
}

/**
 * Checks that evidence bytes have the format signature selected by the file extension.
 */
fn screenshot_matches(media_type: &str, bytes: &[u8]) -> bool {
    match media_type {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
        "image/webp" => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"),
        _ => false,
    }
}

/**
 * Encodes bounded raster bytes with the standard padded Base64 alphabet for inline display.
 */
fn screenshot_data_url(media_type: &str, bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut output = format!("data:{media_type};base64,");
    output.reserve(bytes.len().div_ceil(3) * 4);
    for group in bytes.chunks(3) {
        let value = (u32::from(group[0]) << 16)
            | (u32::from(group.get(1).copied().unwrap_or_default()) << 8)
            | u32::from(group.get(2).copied().unwrap_or_default());
        for (index, shift) in [18, 12, 6, 0].into_iter().enumerate() {
            let character = if index <= group.len() {
                ALPHABET[((value >> shift) & 63) as usize]
            } else {
                b'='
            };
            output.push(char::from(character));
        }
    }
    output
}

/**
 * Reads bounded literal text or a supported QA screenshot without loading other binary types.
 */
pub fn read(data: &Path, run: &RunRecord, relative: &str) -> Result<FileContent, StoreError> {
    let relative = relative.replace('\\', "/");
    if !allowed(&relative) {
        return Err(StoreError::NotFound);
    }
    let mut result = FileContent {
        ticket_key: run.ticket_key.clone(),
        execution_id: run
            .executions
            .last()
            .map(|attempt| attempt.execution.execution_id.clone())
            .unwrap_or_default(),
        relative_path: relative.clone(),
        length: 0,
        last_write_utc: run.updated_at.clone(),
        readable: true,
        truncated: false,
        content: String::new(),
        image_data_url: None,
        message: String::new(),
    };
    let bytes = if let Some(content) = displayed_inputs(run).remove(&relative) {
        if let Some(report) = checkpoint(run).filter(|_| relative != ACTIVITY_LOG) {
            result.last_write_utc.clone_from(&report.updated_at);
        }
        result.length = content.len() as u64;
        content.into_bytes()
    } else {
        let path = output_file(data, run, &relative).ok_or(StoreError::NotFound)?;
        let metadata = fs::metadata(&path).map_err(|_| StoreError::Unavailable)?;
        result.length = metadata.len();
        result.last_write_utc = metadata
            .modified()
            .ok()
            .map(chrono::DateTime::<chrono::Utc>::from)
            .map(|value| value.to_rfc3339())
            .unwrap_or_default();
        let extension = path
            .extension()
            .and_then(|value| value.to_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let screenshot = screenshot_media_type(&relative, &extension);
        if screenshot.is_none() && !TEXT_EXTENSIONS.contains(&extension.as_str()) {
            result.readable = false;
            result.message = "This artifact type is not previewable.".into();
            return Ok(result);
        }
        let limit = if screenshot.is_some() {
            result.readable = false;
            if result.length > MAX_SCREENSHOT_BYTES as u64 {
                result.message = SCREENSHOT_LIMIT_MESSAGE.into();
                return Ok(result);
            }
            MAX_SCREENSHOT_BYTES
        } else {
            MAX_PREVIEW_BYTES
        };
        let mut bytes = Vec::new();
        File::open(path)
            .map_err(|_| StoreError::Unavailable)?
            .take((limit + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| StoreError::Unavailable)?;
        if let Some(media_type) = screenshot {
            if bytes.len() > limit {
                result.message = SCREENSHOT_LIMIT_MESSAGE.into();
            } else if screenshot_matches(media_type, &bytes) {
                result.image_data_url = Some(screenshot_data_url(media_type, &bytes));
            } else {
                result.message = "Screenshot contents do not match the expected image format.".into();
            }
            return Ok(result);
        }
        bytes
    };
    result.truncated = bytes.len() > MAX_PREVIEW_BYTES || result.length > MAX_PREVIEW_BYTES as u64;
    result.content =
        String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_PREVIEW_BYTES)]).into_owned();
    if result.truncated {
        result.message = "Preview truncated to 1 MiB.".into();
    }
    Ok(result)
}

/**
 * Returns the compatible list/detail fields while explicitly reporting execution as unavailable.
 */
pub fn view(data: &Path, run: &RunRecord, detail: bool) -> Value {
    let files = list(data, run);
    let (logs, artifacts): (Vec<_>, Vec<_>) = files
        .into_iter()
        .partition(|file| file.relative_path.starts_with("logs/"));
    let mut value = json!({"ticketKey":run.ticket_key,"source":run.source,"sourceTicketId":run.source_ticket_id,
        "ticketUrl":run.ticket_url,"autoTicket":run.auto_ticket,"repositoryId":run.repository_id,
        "projectHint":run.project_hint,"projectRoot":run.project_root,"projectBranch":"","projectRevision":"",
        "repositoryTargets":run.repository_targets,
        "maxConcurrentWorkers":run.max_concurrent_workers,"mode":run.mode,"standardMode":run.standard_mode,
        "workflowId":run.workflow_id,"workflowName":run.workflow_name,"status":NOT_STARTED,"phase":INTAKE,
        "isActive":false,"executionAvailable":false,"executionMessage":RUNNER_MESSAGE,
        "stopBeforeCode":run.stop_before_code,"checkOptions":run.check_options,
        "createdAt":run.created_at,"updatedAt":run.updated_at,"artifactCount":artifacts.len(),"requestCount":0});
    if let Some(limit) = run.max_fix_rounds {
        value["maxFixRounds"] = json!(limit);
    }
    if let Some(attempt) = run.executions.last() {
        value["execution"] = json!(attempt.execution);
        let kind = attempt.execution.recognized_kind();
        value["execution"]["kind"] = json!(kind);
        value["status"] = json!(format!(
            "{}-{}",
            kind.unwrap_or("unknown-execution"),
            attempt.execution.state
        ));
        value["phase"] = json!(kind.unwrap_or("execution"));
        value["isActive"] = json!(
            run.executions
                .iter()
                .any(|attempt| attempt.ownership_active())
        );
        value["outputIntakeUpdatedAt"] = json!(attempt.request.expected_updated_at);
        value["outputsStale"] = json!(attempt.request.expected_updated_at != run.updated_at);
        value["executionMessage"] = json!(attempt.execution.diagnostic);
    } else {
        value["execution"] = Value::Null;
    }
    value["capabilities"] = json!({"canSimulate":false,"canAnalyze":false,"analyzeReason":"Analysis readiness is supplied by the current native server.","canStart":false,"canCancel":false,"canEdit":!value["isActive"].as_bool().unwrap_or(false),"canDelete":!value["isActive"].as_bool().unwrap_or(false),"reason":RUNNER_MESSAGE});
    let plan = crate::full_workflow_plan::projection(data, run);
    let simulation = checkpoint(run).map(|report| json!(report)).or_else(|| {
        let attempt = run.executions.last().filter(|attempt| attempt.execution.is_workflow_simulation())?;
        let file = read(data, run, crate::workflow_simulation::REPORT_PATH).ok()?;
        if file.truncated { return None; }
        let report: crate::workflow_simulation::Report = serde_json::from_str(&file.content).ok()?;
        (report.execution_id == attempt.execution.execution_id).then(|| json!(report))
    });
    if detail {
        value["ticketText"] = json!(run.ticket_text);
        value["customPrompt"] = json!(run.custom_prompt);
        value["workflowSnapshot"] = json!(run.workflow_snapshot);
        if !run.repository_plan.is_empty() {
            value["repositoryPlan"] = json!(run.repository_plan);
        }
        if !run.repository_targets.is_empty() {
            value["repositoryPlanIssues"] = json!(run.repository_plan.execution_plan_issues(&run.repository_targets, run.workflow_snapshot.as_ref()));
        }
        if let Some(plan) = &plan { value["fullWorkflowPlan"] = plan.clone(); }
        if let Some(report) = &simulation { value["workflowSimulation"] = report.clone(); }
        value["agentSnapshot"] = json!(run.agent_snapshot);
        value["artifacts"] = json!(artifacts);
        value["logs"] = json!(logs);
        value["requests"] = json!([]);
    }
    if let Some(fields) = crate::revisions::projection(data, run).as_object() {
        for (key, field) in fields {
            value[key] = field.clone();
        }
    }
    if value["outputsStale"] == false && value["isActive"] == false {
        let kind = value["execution"]["kind"].as_str();
        let outcome = value["execution"]["analysisOutcome"].as_str();
        let state = value["execution"]["state"].as_str();
        let attention = if kind == Some("simulation") && simulation.as_ref().is_some_and(|s| s["status"] == "waiting-review") {
            Some("simulation-review")
        } else if kind == Some("simulation") && simulation.as_ref().is_some_and(|s| s["status"] == "waiting-deployment") {
            Some("simulation-deployment")
        } else if kind == Some("simulation") && plan.as_ref().is_some_and(|p| p["status"] == "awaiting-approval") {
            Some("simulation-plan")
        } else if kind == Some("simulation") && plan.as_ref().is_some_and(|p| p["canReview"] == true && p["preReview"]["status"] == "ready-for-review") {
            Some("simulation-human-review")
        } else if kind == Some("analysis") && state == Some("completed") && outcome == Some("needs-user-input") {
            Some("analysis-input")
        } else if kind == Some("analysis") && state == Some("completed") && outcome == Some("ready") && run.mode == "FullFlow" && run.workflow_id.is_empty()
            && !value["reviewRevisions"].as_array().is_some_and(|items| items.iter().any(|item| item["revisionId"] == value["currentReviewRevisionId"] && item["current"] == true && item["approved"] == true)) {
            Some("analysis-review")
        } else { None };
        if let Some(attention) = attention {
            value["actionNeeded"] = json!(attention);
            let identity = if attention.starts_with("simulation-") {
                simulation.as_ref().and_then(|s| s["updatedAt"].as_str())
                    .or_else(|| plan.as_ref().and_then(|p| p["contentHash"].as_str()))
            } else { None };
            if let Some(identity) = identity { value["actionNeededId"] = json!(identity); }
        }
    }
    value
}
