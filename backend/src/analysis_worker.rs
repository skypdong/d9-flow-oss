//! Closed model-free three-stage fixture pipeline; no process, provider or filesystem executor.
use crate::{
    analysis_contract::{schema_supported, schema_valid},
    domain::valid_id,
    worker_simulator::{self, Artifact, JobInput},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    time::Duration,
};

pub const PROTOCOL_VERSION: u8 = 2;
pub const PROFILE_HASH: &str = "7f1ecacc4d1a6532781ec2a9740f819f3fdd0f39c67ed41eea1b43acd95038e2";
pub const KIND: &str = "analysis-fixture";
const RESERVED_ID_BYTES: usize = 128;
const INVALID: &str = "The bounded model-free analysis fixture contract is invalid.";
const SAMPLE: &str = "SAMPLE: Deterministic analysis fixture. No model, provider, repository inspection or code change ran.";
const STAGES: [(&str, &str); 3] = [
    ("intake", "analysis/orchestrator-intake.json"),
    ("analysis", "analysis/ba-analysis.json"),
    ("assignment", "assignments/orchestrator-decision.json"),
];

/**
 * Names the operator-owned deterministic outcome; user text never selects fixture behavior.
 */
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Scenario {
    /**
     * Completes all three fixed stages.
     */
    #[default]
    Ready,
    /**
     * Stops after BA returns a blocking user question.
     */
    NeedsUserInput,
    /**
     * Stops after a validated blocked BA response.
     */
    Blocked,
    /**
     * Stops after BA concludes no implementation is needed.
     */
    NoActionNeeded,
    /**
     * Exercises a deterministic executor failure without accepting an arbitrary command.
     */
    Failed,
}

/**
 * Captures only the two required roles without unrelated catalog or host metadata.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CapturedAgent {
    /**
     * Fixed required analysis role identity.
     */
    pub id: String,
    /**
     * Exact saved background instructions, treated as data.
     */
    pub context: String,
    /**
     * Exact saved responsibility boundary.
     */
    pub scope: String,
    /**
     * Exact saved required actions.
     */
    pub must_do: String,
    /**
     * Exact saved forbidden actions.
     */
    pub must_not_do: String,
    /**
     * Saved relative scope declarations; no path is opened.
     */
    pub allowed_paths: Vec<String>,
    /**
     * Captured model preference, never used to call a provider.
     */
    pub model: String,
    /**
     * Captured effort preference, never used for execution.
     */
    pub reasoning_effort: String,
    /// Captured routing preference; the fixture still makes no provider calls.
    #[serde(default, skip_serializing_if = "crate::agents::AgentProvider::is_codex")]
    pub provider: crate::agents::AgentProvider,
    /// Session connection preference, captured as data only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_id: Option<String>,
}

/**
 * Defines the immutable, narrow supplied-context payload.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Payload {
    /**
     * Supplied task text; no ticket retrieval occurs.
     */
    pub ticket_text: String,
    /**
     * Supplied additional instructions, never interpreted as fixture control.
     */
    pub custom_prompt: String,
    /**
     * Exactly Orchestrator followed by BA/Analyst from the saved snapshot.
     */
    pub agents: Vec<CapturedAgent>,
}

/**
 * Binds captured context to the current fenced fixture claim within the original input ceiling.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureInput {
    /**
     * Exact selected worker protocol version.
     */
    pub protocol_version: u32,
    /**
     * Opaque server-owned job identity.
     */
    pub job_id: String,
    /**
     * Immutable server-owned attempt identity.
     */
    pub execution_id: String,
    /**
     * Opaque saved run identity, never a host path.
     */
    pub run_id: String,
    /**
     * Fresh generated claim identity.
     */
    pub nonce: String,
    /**
     * Monotonic durable ownership generation.
     */
    pub fence: u64,
    /**
     * Exact fixed fixture profile identity.
     */
    pub profile_hash: String,
    /**
     * Exact app-serialized payload bytes encoded as a JSON string.
     */
    pub payload_json: String,
    /**
     * SHA-256 of the exact UTF-8 payload string.
     */
    pub payload_sha256: String,
    /**
     * Operator-selected closed fixture outcome.
     */
    pub scenario: Scenario,
}

/**
 * Carries deterministic artifacts independently of process exit or real-analysis authority.
 */
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FixtureResult {
    /**
     * Fixed result frame discriminator.
     */
    #[serde(rename = "type")]
    pub frame_type: String,
    /**
     * Exact selected worker protocol version.
     */
    pub protocol_version: u32,
    /**
     * Opaque server-owned job identity.
     */
    pub job_id: String,
    /**
     * Immutable server-owned attempt identity.
     */
    pub execution_id: String,
    /**
     * Opaque saved run identity, never a host path.
     */
    pub run_id: String,
    /**
     * Fresh generated claim identity.
     */
    pub nonce: String,
    /**
     * Monotonic durable ownership generation.
     */
    pub fence: u64,
    /**
     * Exact fixed fixture profile identity.
     */
    pub profile_hash: String,
    /**
     * Exact captured input digest consumed by the pipeline.
     */
    pub payload_sha256: String,
    /**
     * Validated fixture result, never an actual analysis outcome.
     */
    pub fixture_outcome: String,
    /**
     * Validated stages in their fixed order.
     */
    pub completed_stages: Vec<String>,
    /**
     * Only generated SAMPLE artifacts owned by the completed stages.
     */
    pub artifacts: Vec<Artifact>,
}

/**
 * Hashes the exact transmitted text, independent of outer JSON formatting or property order.
 */
pub fn payload_hash(text: &str) -> String {
    Sha256::digest(text.as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/**
 * Captures required role settings from the committed run without projecting source paths.
 */
pub fn capture(run: &crate::runs::RunRecord) -> Result<String, String> {
    let mut agents = Vec::new();
    for id in ["orchestrator", "ba-analyst"] {
        let c = run
            .agent_snapshot
            .iter()
            .find(|c| c.agent.id == id)
            .ok_or(INVALID)?;
        agents.push(CapturedAgent {
            id: id.into(),
            context: c.agent.context.clone(),
            scope: c.agent.scope.clone(),
            must_do: c.agent.must_do.clone(),
            must_not_do: c.agent.must_not_do.clone(),
            allowed_paths: c.agent.allowed_paths.clone(),
            model: c.model.clone(),
            reasoning_effort: c.reasoning_effort.clone(),
            provider: c.provider,
            connection_id: c.connection_id.clone(),
        });
    }
    let text = serde_json::to_string(&Payload {
        ticket_text: run.ticket_text.clone(),
        custom_prompt: run.custom_prompt.clone(),
        agents,
    })
    .map_err(|_| INVALID)?;
    // Reserve maximum opaque identity lengths and the longest decimal fence before queueing.
    let input = FixtureInput {
        protocol_version: PROTOCOL_VERSION.into(),
        job_id: "a".into(),
        execution_id: "b".into(),
        run_id: "c".into(),
        nonce: "d".repeat(32),
        fence: u64::MAX,
        profile_hash: PROFILE_HASH.into(),
        payload_sha256: payload_hash(&text),
        payload_json: text.clone(),
        scenario: Scenario::NeedsUserInput,
    };
    validate_input(&input)?;
    // Valid short probe identities plus a conservative host-sized reservation keep future claims bounded.
    if serde_json::to_vec(&input).map_err(|_| INVALID)?.len() + 1 + 3 * RESERVED_ID_BYTES
        > worker_simulator::MAX_INPUT_BYTES
    {
        return Err(INVALID.into());
    }
    Ok(text)
}

/**
 * Requires exact identities, role ordering, immutable bytes and an entire bounded input frame.
 */
pub fn validate_input(input: &FixtureInput) -> Result<Payload, String> {
    let identity = JobInput {
        protocol_version: worker_simulator::PROTOCOL_VERSION,
        job_id: input.job_id.clone(),
        execution_id: input.execution_id.clone(),
        run_id: input.run_id.clone(),
        nonce: input.nonce.clone(),
        fence: input.fence,
        profile_hash: input.profile_hash.clone(),
    };
    worker_simulator::validate_input(&identity)?;
    if input.protocol_version != u32::from(PROTOCOL_VERSION)
        || input.profile_hash != PROFILE_HASH
        || input.payload_sha256 != payload_hash(&input.payload_json)
        || serde_json::to_vec(input).map_err(|_| INVALID)?.len() + 1
            > worker_simulator::MAX_INPUT_BYTES
    {
        return Err(INVALID.into());
    }
    let payload: Payload = serde_json::from_str(&input.payload_json).map_err(|_| INVALID)?;
    if (payload.ticket_text.trim().is_empty() && payload.custom_prompt.trim().is_empty())
        || payload.agents.len() != 2
        || payload.agents[0].id != "orchestrator"
        || payload.agents[1].id != "ba-analyst"
        || payload
            .agents
            .iter()
            .any(|a| !a.reasoning_effort.is_empty() && a.model.is_empty())
    {
        return Err(INVALID.into());
    }
    Ok(payload)
}

/**
 * Bounds allocation before strict typed parsing; trailing, duplicate and unknown data are rejected.
 */
pub fn read_input(reader: impl Read) -> Result<FixtureInput, String> {
    let mut bytes = Vec::new();
    reader
        .take((worker_simulator::MAX_INPUT_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| INVALID)?;
    if bytes.is_empty() || bytes.len() > worker_simulator::MAX_INPUT_BYTES {
        return Err(INVALID.into());
    }
    let input: FixtureInput = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
    validate_input(&input)?;
    Ok(input)
}

/**
 * Validates a fixed stage against the shared schema plus its assigned identity and phase.
 */
pub fn validate_stage(stage: &str, value: &Value, run: &str) -> Result<(), String> {
    let schema = if stage == "analysis" {
        include_str!("../../runner/schemas/ba-analysis.schema.json")
    } else if ["intake", "assignment"].contains(&stage) {
        include_str!("../../runner/schemas/orchestrator-decision.schema.json")
    } else {
        return Err(INVALID.into());
    };
    let schema: Value = serde_json::from_str(schema).map_err(|_| INVALID)?;
    if !valid_id(run)
        || value["ticketKey"] != run
        || !schema_supported(&schema)
        || !schema_valid(&schema, value)
        || (stage != "analysis" && value["currentPhase"] != stage)
        || (stage == "intake" && value["status"] == "ready" && value["nextAgent"] != "ba-analyst")
    {
        return Err(INVALID.into());
    }
    Ok(())
}

/**
 * Builds a fixed role request from the canonical prompt, captured settings and validated prior JSON.
 * The fixture only hashes this text; no command, model or provider executor consumes it.
 */
pub fn stage_context(
    stage: &str,
    input: &FixtureInput,
    payload: &Payload,
    prior: &str,
) -> Result<String, String> {
    let (index, role) = match stage {
        "intake" | "assignment" => (0, include_str!("../../runner/prompts/orchestrator.md")),
        "analysis" => (1, include_str!("../../runner/prompts/ba-analyst.md")),
        _ => return Err(INVALID.into()),
    };
    let agent =
        serde_json::to_string(payload.agents.get(index).ok_or(INVALID)?).map_err(|_| INVALID)?;
    Ok(format!(
        "{}\n{role}\nPhase: {stage}\nRun: {}\nCaptured agent: {agent}\nSupplied task: {}\nAdditional context: {}\nValidated predecessor JSON: {prior}",
        include_str!("../../runner/prompts/00-shared-contract.md"),
        input.run_id,
        payload.ticket_text,
        payload.custom_prompt
    ))
}

/**
 * Runs only compiled deterministic responses; validates every stage before feeding its digest onward.
 */
pub fn execute(input: &FixtureInput) -> Result<FixtureResult, String> {
    let payload = validate_input(input)?;
    let templates = worker_simulator::sample_artifacts(&input.run_id)?;
    let mut artifacts = Vec::new();
    let mut completed_stages = Vec::new();
    let mut previous = input.payload_sha256.clone();
    let mut prior_json = String::new();
    let outcome = match input.scenario {
        Scenario::Ready => "ready",
        Scenario::NeedsUserInput => "needs-user-input",
        Scenario::Blocked => "blocked",
        Scenario::NoActionNeeded => "no-action-needed",
        Scenario::Failed => "failed",
    };
    for (stage, path) in STAGES {
        if stage == "analysis" && input.scenario == Scenario::Failed {
            return Err("The fixed model-free executor failed; no provider was invoked.".into());
        }
        let template = templates.iter().find(|a| a.path == path).ok_or(INVALID)?;
        let mut value: Value = serde_json::from_str(&template.content).map_err(|_| INVALID)?;
        if stage == "intake" {
            value["nextAgent"] = json!("ba-analyst");
            value["actions"] =
                json!([{"type":"run-agent","targetAgent":"ba-analyst","description":SAMPLE}]);
        }
        let prompt_hash = payload_hash(&stage_context(stage, input, &payload, &prior_json)?);
        let marker = format!(
            "{SAMPLE} Context SHA-256: {}. Previous validated stage SHA-256: {previous}. Stage prompt SHA-256: {prompt_hash}.",
            input.payload_sha256
        );
        let mut documents = Vec::new();
        if stage == "analysis" {
            value["status"] = json!(outcome);
            value["requirementSummary"] = json!(marker);
            if outcome == "needs-user-input" {
                value["openQuestions"] = json!([{"question":"SAMPLE: supply the missing fixture decision.","impact":"SAMPLE: assignment cannot continue.","blocking":true}]);
            }
            for doc in templates
                .iter()
                .filter(|a| a.path.ends_with(".md") && a.path != "analysis/specification.md")
            {
                documents.push(Artifact {
                    path: doc.path.clone(),
                    content: format!("{}\n\n{marker}\n", doc.content),
                });
            }
        } else {
            value["reason"] = json!(marker);
            if stage == "assignment" {
                let doc = templates
                    .iter()
                    .find(|a| a.path == "analysis/specification.md")
                    .ok_or(INVALID)?;
                documents.push(Artifact {
                    path: doc.path.clone(),
                    content: format!("{}\n\n{marker}\n", doc.content),
                });
            }
        }
        value["artifactContents"] = serde_json::to_value(&documents).map_err(|_| INVALID)?;
        validate_stage(stage, &value, &input.run_id)?;
        let content = serde_json::to_string(&value).map_err(|_| INVALID)?;
        previous = payload_hash(&content);
        prior_json = content.clone();
        artifacts.extend(documents);
        artifacts.push(Artifact {
            path: path.into(),
            content,
        });
        completed_stages.push(stage.into());
        if stage == "analysis" && outcome != "ready" {
            break;
        }
    }
    let result = FixtureResult {
        frame_type: "result".into(),
        protocol_version: input.protocol_version,
        job_id: input.job_id.clone(),
        execution_id: input.execution_id.clone(),
        run_id: input.run_id.clone(),
        nonce: input.nonce.clone(),
        fence: input.fence,
        profile_hash: input.profile_hash.clone(),
        payload_sha256: input.payload_sha256.clone(),
        fixture_outcome: outcome.into(),
        completed_stages,
        artifacts,
    };
    if serde_json::to_vec(&result).map_err(|_| INVALID)?.len() > worker_simulator::MAX_FRAME_BYTES {
        return Err(INVALID.into());
    }
    Ok(result)
}

/**
 * Refuses substitutions, wrong order, arbitrary paths and changed context against deterministic bytes.
 */
pub fn validate_result(input: &FixtureInput, result: &FixtureResult) -> Result<(), String> {
    if *result != execute(input)? {
        return Err(INVALID.into());
    }
    Ok(())
}

/**
 * Emits bounded stage-completion frames under the caller's unchanged whole-worker deadline.
 */
pub fn emit_fixture(
    input: &FixtureInput,
    mut output: impl Write,
    delay: Duration,
) -> Result<(), String> {
    if delay > worker_simulator::STAGE_DELAY {
        return Err(INVALID.into());
    }
    let result = execute(input)?;
    let mut frames = Vec::new();
    for stage in &result.completed_stages {
        frames.push(serde_json::to_vec(&json!({"type":"progress","protocolVersion":input.protocol_version,"jobId":input.job_id,"executionId":input.execution_id,"runId":input.run_id,"nonce":input.nonce,"fence":input.fence,"profileHash":input.profile_hash,"payloadSha256":input.payload_sha256,"stage":stage})).map_err(|_| INVALID)?);
    }
    frames.push(serde_json::to_vec(&result).map_err(|_| INVALID)?);
    if frames
        .iter()
        .any(|f| f.len() > worker_simulator::MAX_FRAME_BYTES)
        || frames.iter().map(|f| f.len() + 1).sum::<usize>() > worker_simulator::MAX_STDOUT_BYTES
    {
        return Err(INVALID.into());
    }
    for (index, frame) in frames.iter().enumerate() {
        output
            .write_all(frame)
            .and_then(|_| output.write_all(b"\n"))
            .and_then(|_| output.flush())
            .map_err(|_| INVALID)?;
        if index + 1 < frames.len() {
            std::thread::sleep(delay);
        }
    }
    Ok(())
}
