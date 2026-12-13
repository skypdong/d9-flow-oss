//! Fixed model-free SAMPLE producer and its closed, bounded worker protocol.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeSet,
    io::{Read, Write},
    time::Duration,
};

pub const PROTOCOL_VERSION: u32 = 1;
pub const PROFILE_VERSION: u32 = 1;
pub const MAX_INPUT_BYTES: usize = 4096;
pub const MAX_FRAME_BYTES: usize = 60 * 1024;
pub const MAX_STDOUT_BYTES: usize = 64 * 1024;
pub const MAX_DOCUMENT_BYTES: usize = 64 * 1024;
pub const MAX_ARTIFACT_BYTES: usize = 1024 * 1024;
pub const STAGE_DELAY: Duration = Duration::from_secs(2);
const NONCE_LENGTH: usize = 32;
const HASH_LENGTH: usize = 64;
#[cfg(target_os = "linux")]
const PROFILE_READ_LIMIT: usize = 64 * 1024;
const SAMPLE: &str = "SAMPLE: No requirements analysis, model call, repository inspection, or code change occurred. These fixed documents exercise simulation transport and artifact review only.";
const DOCUMENTS: [(&str, &str); 7] = [
    ("analysis/requirements.md", "Requirements"),
    ("analysis/specification.md", "Specification"),
    ("analysis/requirement-summary.md", "Requirement Summary"),
    ("analysis/scope-map.md", "Scope Map"),
    ("analysis/implementation-plan.md", "Implementation Plan"),
    ("analysis/checklist.md", "Checklist"),
    ("analysis/open-questions.md", "Open Questions"),
];
const STAGES: [(&str, &str); 3] = [
    ("analysis/orchestrator-intake.json", "intake"),
    ("analysis/ba-analysis.json", "analysis"),
    ("assignments/orchestrator-decision.json", "assignment"),
];
const PROGRESS: [&str; 3] = ["starting", "sample-generation", "complete"];
const INVALID_INPUT: &str = "The simulation identity contract is invalid or unavailable.";
const INVALID_RESULT: &str =
    "The simulation result does not match the fixed identity and SAMPLE bundle.";
const OUTPUT_FAILED: &str = "The bounded simulation output could not be written.";
const PROFILE_FAILED: &str = "The actual Linux worker profile could not be measured.";

/**
 * Carries only opaque server-issued identities; no source, prompt, settings or executable is accepted.
 */
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct JobInput {
    pub protocol_version: u32,
    pub job_id: String,
    pub execution_id: String,
    pub run_id: String,
    pub nonce: String,
    pub fence: u64,
    pub profile_hash: String,
}

/**
 * Represents a logical artifact, never an extraction path or a worker-selected host destination.
 */
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Artifact {
    pub path: String,
    pub content: String,
}

/**
 * Repeats the exact lease identity alongside the only output shape accepted by the app.
 */
#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WorkerResult {
    #[serde(rename = "type")]
    pub frame_type: String,
    pub protocol_version: u32,
    pub job_id: String,
    pub execution_id: String,
    pub run_id: String,
    pub nonce: String,
    pub fence: u64,
    pub profile_hash: String,
    pub artifacts: Vec<Artifact>,
}

/**
 * Serializes safe progress with the same seven immutable identity fields as the final result.
 */
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    #[serde(rename = "type")]
    frame_type: &'static str,
    #[serde(flatten)]
    input: &'a JobInput,
    stage: &'static str,
}

/**
 * Rejects malformed opaque identity data before generating or returning any SAMPLE output.
 * Parameters: input is the complete strict protocol object supplied through bounded stdin.
 * Returns: success only for the supported protocol, safe IDs, positive fence and lowercase nonces.
 */
pub fn validate_input(input: &JobInput) -> Result<(), String> {
    if input.protocol_version != PROTOCOL_VERSION
        || !crate::domain::valid_id(&input.job_id)
        || !crate::domain::valid_id(&input.execution_id)
        || !crate::domain::valid_id(&input.run_id)
        || input.fence == 0
        || !lower_hex(&input.nonce, NONCE_LENGTH)
        || !lower_hex(&input.profile_hash, HASH_LENGTH)
    {
        return Err(INVALID_INPUT.into());
    }
    Ok(())
}

/**
 * Recognizes the fixed lowercase encoding without interpreting opaque identity contents.
 * Parameters: value is an opaque encoding and length is its required byte count.
 * Returns: whether every byte is an allowed lowercase hexadecimal digit.
 */
fn lower_hex(value: &str, length: usize) -> bool {
    value.len() == length
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

/**
 * Bounds allocation before deserializing, rejecting unknown/duplicate fields and trailing payloads.
 * Parameters: reader is the worker's input pipe or an in-memory test stream.
 * Returns: a validated identity contract; diagnostics never echo submitted data.
 */
pub fn read_input(reader: impl Read) -> Result<JobInput, String> {
    let mut bytes = Vec::new();
    reader
        .take((MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID_INPUT)?;
    if bytes.is_empty() || bytes.len() > MAX_INPUT_BYTES {
        return Err(INVALID_INPUT.into());
    }
    let input: JobInput = serde_json::from_slice(&bytes).map_err(|_| INVALID_INPUT)?;
    validate_input(&input)?;
    Ok(input)
}

/**
 * Builds canonical stage metadata without reading a repository or claiming a requirements assessment.
 * Parameters: run_id is an opaque saved-run identity and phase selects a fixed orchestration stage.
 * Returns: a canonical schema-shaped SAMPLE orchestration object.
 */
fn orchestration(run_id: &str, phase: &str) -> Value {
    let mut value = json!({"ticketKey":run_id,"runFolder":"simulation-only","status":"ready","currentPhase":phase,
        "nextAgent":"none","decision":SAMPLE,"reason":SAMPLE,"parallelAllowed":false,
        "actions":[{"type":"stop","targetAgent":"none","description":SAMPLE}],"repoLocks":[],"blockers":[],"updatedArtifacts":[]});
    value["agentPlan"] = if phase == "assignment" {
        json!([{"agentId":"db","required":false,"reason":SAMPLE},{"agentId":"be-db","required":false,"reason":SAMPLE},{"agentId":"fe","required":false,"reason":SAMPLE}])
    } else {
        json!([])
    };
    value
}

/**
 * Produces the seven Markdown and three structured documents accepted by artifact review.
 * Parameters: run_id is used solely as the canonical stage ticketKey identity.
 * Returns: a fixed, small logical artifact map containing explicit SAMPLE disclaimers.
 */
pub fn sample_artifacts(run_id: &str) -> Result<Vec<Artifact>, String> {
    if !crate::domain::valid_id(run_id) {
        return Err(INVALID_INPUT.into());
    }
    let mut artifacts: Vec<_> = DOCUMENTS.iter().map(|(path, title)| Artifact {
        path: (*path).into(), content: format!("# {title}\n\n{SAMPLE}\n\nNo implementation is requested or authorized by this sample.\n"),
    }).collect();
    for (path, phase) in STAGES {
        let value = if phase == "analysis" {
            json!({"ticketKey":run_id,"status":"ready","requirementSummary":SAMPLE,"acceptanceCriteria":[],
                "assumptions":[SAMPLE],"openQuestions":[],"scopeMap":[],
                "workstreams":{"beDbRequired":false,"dbRequired":false,"feRequired":false,"reviewRequired":false,"verificationRequired":false,"notes":SAMPLE},
                "implementationPlan":[],"checklist":[],"risks":[SAMPLE],"reviewerFocusAreas":[SAMPLE],"verificationFocusAreas":[SAMPLE],
                "artifactsWritten":DOCUMENTS.iter().filter(|(path,_)| *path != "analysis/specification.md").map(|(path,_)| *path).collect::<Vec<_>>()})
        } else {
            orchestration(run_id, phase)
        };
        artifacts.push(Artifact {
            path: path.into(),
            content: serde_json::to_string(&value).map_err(|_| INVALID_RESULT)?,
        });
    }
    Ok(artifacts)
}

/**
 * Constructs a final frame from server identities and deterministic SAMPLE bytes alone.
 * Parameters: input is the already bounded identity contract.
 * Returns: a strict final frame that remains comfortably below the host's retained-output limit.
 */
pub fn sample_result(input: &JobInput) -> Result<WorkerResult, String> {
    validate_input(input)?;
    Ok(WorkerResult {
        frame_type: "result".into(),
        protocol_version: input.protocol_version,
        job_id: input.job_id.clone(),
        execution_id: input.execution_id.clone(),
        run_id: input.run_id.clone(),
        nonce: input.nonce.clone(),
        fence: input.fence,
        profile_hash: input.profile_hash.clone(),
        artifacts: sample_artifacts(&input.run_id)?,
    })
}

/**
 * Validates identity, unique allowlisted paths, resource bounds and exact canonical SAMPLE content.
 * Parameters: input is the app-owned claim and result is an untrusted worker/broker result frame.
 * Returns: success only when the producer cannot replace source/settings or claim real analysis.
 */
pub fn validate_result(input: &JobInput, result: &WorkerResult) -> Result<(), String> {
    validate_input(input)?;
    let expected = sample_result(input)?;
    if result.frame_type != expected.frame_type
        || result.protocol_version != input.protocol_version
        || result.job_id != input.job_id
        || result.execution_id != input.execution_id
        || result.run_id != input.run_id
        || result.nonce != input.nonce
        || result.fence != input.fence
        || result.profile_hash != input.profile_hash
        || result.artifacts.len() != expected.artifacts.len()
    {
        return Err(INVALID_RESULT.into());
    }
    let mut paths = BTreeSet::new();
    let mut total = 0usize;
    for artifact in &result.artifacts {
        total = total
            .checked_add(artifact.content.len())
            .ok_or(INVALID_RESULT)?;
        if !paths.insert(artifact.path.as_str())
            || artifact.content.len() > MAX_DOCUMENT_BYTES
            || total > MAX_ARTIFACT_BYTES
            || !expected
                .artifacts
                .iter()
                .any(|canonical| canonical == artifact)
        {
            return Err(INVALID_RESULT.into());
        }
    }
    if serde_json::to_vec(result)
        .map_err(|_| INVALID_RESULT)?
        .len()
        > MAX_FRAME_BYTES
    {
        return Err(INVALID_RESULT.into());
    }
    Ok(())
}

/**
 * Serializes a complete newline frame before writing, preventing partial oversize frame publication.
 * Parameters: frame is trusted serialized data.
 * Returns: one bounded newline-terminated UTF-8 frame.
 */
fn frame_bytes(frame: &impl Serialize) -> Result<Vec<u8>, String> {
    let mut bytes = serde_json::to_vec(frame).map_err(|_| OUTPUT_FAILED)?;
    if bytes.len() > MAX_FRAME_BYTES {
        return Err(OUTPUT_FAILED.into());
    }
    bytes.push(b'\n');
    Ok(bytes)
}

/**
 * Emits three fixed progress stages and one result, bounding the entire stream before any write.
 * Parameters: input is the opaque claim, output is its pipe, and delay is a trusted bounded test seam.
 * Returns: success after all data is flushed; the executable always supplies the fixed two-second delay.
 */
pub fn emit_simulation(
    input: &JobInput,
    mut output: impl Write,
    delay: Duration,
) -> Result<(), String> {
    if delay > STAGE_DELAY {
        return Err(INVALID_INPUT.into());
    }
    let result = sample_result(input)?;
    validate_result(input, &result)?;
    let mut frames = Vec::new();
    for stage in PROGRESS {
        frames.push(frame_bytes(&Progress {
            frame_type: "progress",
            input,
            stage,
        })?);
    }
    frames.push(frame_bytes(&result)?);
    if frames.iter().map(Vec::len).sum::<usize>() > MAX_STDOUT_BYTES {
        return Err(OUTPUT_FAILED.into());
    }
    for (index, frame) in frames.iter().enumerate() {
        output
            .write_all(frame)
            .and_then(|_| output.flush())
            .map_err(|_| OUTPUT_FAILED)?;
        if index < PROGRESS.len() {
            std::thread::sleep(delay);
        }
    }
    Ok(())
}

/**
 * Reports safe kernel measurements for the exact worker image before the broker registers readiness.
 */
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkerProfile {
    #[serde(rename = "type")]
    pub frame_type: &'static str,
    pub protocol_version: u32,
    pub profile_version: u32,
    pub memory_max: String,
    pub memory_swap_max: String,
    pub cpu_max: String,
    pub pids_max: String,
    pub nofile: u64,
    pub uid: u32,
    pub cap_eff: String,
    pub no_new_privs: u32,
    pub interfaces: Vec<String>,
    pub tmp_bytes: u64,
    pub output_bytes: u64,
    pub profile_matches: bool,
}

/**
 * Reads only a fixed safe kernel metadata file with a bound before UTF-8 decoding.
 * Parameters: path is selected exclusively by the compiled profile canary.
 * Returns: bounded kernel metadata, never environment or application configuration.
 */
#[cfg(target_os = "linux")]
fn profile_text(path: &str) -> Result<String, String> {
    let file = std::fs::File::open(path).map_err(|_| PROFILE_FAILED)?;
    let mut bytes = Vec::new();
    file.take((PROFILE_READ_LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| PROFILE_FAILED)?;
    if bytes.len() > PROFILE_READ_LIMIT {
        return Err(PROFILE_FAILED.into());
    }
    String::from_utf8(bytes)
        .map(|text| text.trim().into())
        .map_err(|_| PROFILE_FAILED.into())
}

/**
 * Extracts a fixed proc status field without returning unrelated process metadata.
 * Parameters: status is bounded kernel text and key is a compile-time status name.
 * Returns: the selected raw value or a fail-closed measurement error.
 */
#[cfg(target_os = "linux")]
fn status_field<'a>(status: &'a str, key: &str) -> Result<&'a str, String> {
    status
        .lines()
        .find_map(|line| line.strip_prefix(key))
        .map(str::trim)
        .ok_or_else(|| PROFILE_FAILED.into())
}

/**
 * Reads the actual kernel tmpfs size and mount flags without executing external tools.
 * Parameters: mounts is bounded mountinfo text and point is the fixed scratch mount point.
 * Returns: kernel-reported capacity only for a noexec/nosuid/nodev tmpfs mount.
 */
#[cfg(target_os = "linux")]
fn tmpfs_bytes(mounts: &str, point: &str) -> Result<u64, String> {
    for line in mounts.lines() {
        let Some((left, right)) = line.split_once(" - ") else {
            continue;
        };
        let fields: Vec<_> = left.split_whitespace().collect();
        if fields.get(4) != Some(&point) {
            continue;
        }
        let right: Vec<_> = right.split_whitespace().collect();
        let options: BTreeSet<_> = fields.get(5).ok_or(PROFILE_FAILED)?.split(',').collect();
        if right.first() != Some(&"tmpfs")
            || ["nosuid", "nodev", "noexec"]
                .iter()
                .any(|flag| !options.contains(flag))
        {
            return Err(PROFILE_FAILED.into());
        }
        let size = right
            .get(2)
            .and_then(|value| {
                value
                    .split(',')
                    .find_map(|option| option.strip_prefix("size="))
            })
            .ok_or(PROFILE_FAILED)?;
        let (digits, multiplier) = if let Some(digits) = size.strip_suffix('k') {
            (digits, 1024)
        } else if let Some(digits) = size.strip_suffix('m') {
            (digits, 1024 * 1024)
        } else {
            (size, 1)
        };
        return digits
            .parse::<u64>()
            .ok()
            .and_then(|value| value.checked_mul(multiplier))
            .ok_or_else(|| PROFILE_FAILED.into());
    }
    Err(PROFILE_FAILED.into())
}

/**
 * Measures effective cgroup/proc/mount controls on Linux; the host separately verifies daemon ownership.
 * Returns: raw safe measurements and an advisory match flag, not an execution authorization.
 */
#[cfg(target_os = "linux")]
pub fn measure_profile() -> Result<WorkerProfile, String> {
    const MEMORY_BYTES: &str = "134217728";
    const SWAP_BYTES: &str = "0";
    const CPU_MAX: &str = "50000 100000";
    const PID_LIMIT: &str = "64";
    const NOFILE_LIMIT: u64 = 128;
    const WORKER_UID: u32 = 65532;
    const EMPTY_CAPABILITIES: &str = "0000000000000000";
    const TMP_BYTES: u64 = 16 * 1024 * 1024;
    const OUTPUT_BYTES: u64 = 8 * 1024 * 1024;
    let status = profile_text("/proc/self/status")?;
    let limits = profile_text("/proc/self/limits")?;
    let mountinfo = profile_text("/proc/self/mountinfo")?;
    let mut interfaces: Vec<_> = std::fs::read_dir("/sys/class/net")
        .map_err(|_| PROFILE_FAILED)?
        .map(|entry| {
            entry
                .map_err(|_| PROFILE_FAILED.to_owned())
                .and_then(|entry| {
                    entry
                        .file_name()
                        .into_string()
                        .map_err(|_| PROFILE_FAILED.to_owned())
                })
        })
        .collect::<Result<_, _>>()?;
    interfaces.sort();
    let nofile = limits
        .lines()
        .find_map(|line| line.strip_prefix("Max open files"))
        .and_then(|value| value.split_whitespace().next())
        .and_then(|value| value.parse().ok())
        .ok_or(PROFILE_FAILED)?;
    let uid = status_field(&status, "Uid:")?
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .ok_or(PROFILE_FAILED)?;
    let mut profile = WorkerProfile {
        frame_type: "profile",
        protocol_version: PROTOCOL_VERSION,
        profile_version: PROFILE_VERSION,
        memory_max: profile_text("/sys/fs/cgroup/memory.max")?,
        memory_swap_max: profile_text("/sys/fs/cgroup/memory.swap.max")?,
        cpu_max: profile_text("/sys/fs/cgroup/cpu.max")?,
        pids_max: profile_text("/sys/fs/cgroup/pids.max")?,
        nofile,
        uid,
        cap_eff: status_field(&status, "CapEff:")?.into(),
        no_new_privs: status_field(&status, "NoNewPrivs:")?
            .parse()
            .map_err(|_| PROFILE_FAILED)?,
        interfaces,
        tmp_bytes: tmpfs_bytes(&mountinfo, "/tmp")?,
        output_bytes: tmpfs_bytes(&mountinfo, "/output")?,
        profile_matches: false,
    };
    profile.profile_matches = profile.memory_max == MEMORY_BYTES
        && profile.memory_swap_max == SWAP_BYTES
        && profile.cpu_max == CPU_MAX
        && profile.pids_max == PID_LIMIT
        && profile.nofile == NOFILE_LIMIT
        && profile.uid == WORKER_UID
        && profile.cap_eff == EMPTY_CAPABILITIES
        && profile.no_new_privs == 1
        && profile.interfaces == ["lo"]
        && profile.tmp_bytes == TMP_BYTES
        && profile.output_bytes == OUTPUT_BYTES;
    Ok(profile)
}

/**
 * Keeps profile probing unavailable on platforms whose kernel controls are not implemented here.
 * Returns: a fail-closed diagnostic instead of invented Linux measurements.
 */
#[cfg(not(target_os = "linux"))]
pub fn measure_profile() -> Result<WorkerProfile, String> {
    Err(PROFILE_FAILED.into())
}

/**
 * Emits one bounded profile frame without accepting a job or examining personal configuration.
 * Parameters: output is the canary's bounded host-captured output pipe.
 * Returns: success only after actual measurements are serialized and flushed.
 */
pub fn emit_profile(mut output: impl Write) -> Result<(), String> {
    let bytes = frame_bytes(&measure_profile()?)?;
    output
        .write_all(&bytes)
        .and_then(|_| output.flush())
        .map_err(|_| OUTPUT_FAILED.into())
}
