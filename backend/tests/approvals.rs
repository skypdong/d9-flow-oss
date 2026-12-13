//! Generated local-only revision and approval tests with a deterministic provider rehearsal.
use axum::{
    Router,
    body::Body,
    http::{Request, StatusCode},
};
use http_body_util::BodyExt;
use d9_flow_server::{
    analysis_worker,
    api::{AppState, router},
    config::{Config, DEFAULT_API_PORT, DEFAULT_FRONTEND_PORT},
    revisions::{ApprovalRequest, CaptureRequest},
    run_files,
    runs::{RunInput, RunPatch, RunRecord},
    storage::{Store, StoreError},
    worker_simulator,
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Barrier},
    time::{Duration, Instant},
};
use tower::ServiceExt;

const DOCS: [&str; 7] = [
    "analysis/requirements.md",
    "analysis/specification.md",
    "analysis/requirement-summary.md",
    "analysis/scope-map.md",
    "analysis/implementation-plan.md",
    "analysis/checklist.md",
    "analysis/open-questions.md",
];
const LITERAL: &str = "# Captured review\n<script>window.reviewExecuted=true</script>\n";
/**
 * Owns independent generated source/catalog roots and the real HTTP router.
 */
struct Fixture {
    /**
     * Disposable catalog and review storage.
     */
    data: tempfile::TempDir,
    /**
     * Disposable source with unchanged sentinel.
     */
    project: tempfile::TempDir,
    /**
     * Actual serialized store, without a worker.
     */
    store: Arc<Store>,
    /**
     * Real origin middleware and endpoints.
     */
    app: Router,
    /**
     * Server-created run identity and intake version.
     */
    saved: Value,
    /**
     * Owned attempt source directory.
     */
    folder: PathBuf,
}
/**
 * Generates a valid required shape directly from the canonical role schema.
 */
fn required_value(schema: &Value) -> Value {
    if let Some(values) = schema["enum"].as_array() {
        return values[0].clone();
    }
    match schema["type"].as_str().unwrap_or_default() {
        "object" => {
            let mut result = serde_json::Map::new();
            if let Some(required) = schema["required"].as_array() {
                for key in required {
                    let key = key.as_str().unwrap();
                    result.insert(key.into(), required_value(&schema["properties"][key]));
                }
            }
            Value::Object(result)
        }
        "array" => Value::Array(
            (0..schema["minItems"].as_u64().unwrap_or_default())
                .map(|_| required_value(&schema["items"]))
                .collect(),
        ),
        "string" => json!("Generated fixture"),
        "boolean" => json!(false),
        "integer" | "number" => json!(schema["minimum"].as_i64().unwrap_or(1)),
        _ => Value::Null,
    }
}
/**
 * Creates complete canonical artifacts and captured input/settings, never a real analysis.
 */
fn materialize(
    data: &Path,
    record: &RunRecord,
    transform: impl FnOnce(&RunRecord, &Path, [Value; 3]) -> [Value; 3],
) -> PathBuf {
    let folder = data
        .join("executions")
        .join(&record.ticket_key)
        .join("exec-a/squad/runs")
        .join(&record.ticket_key);
    fs::create_dir_all(&folder).unwrap();
    for (path, value) in run_files::materialized_inputs(record) {
        let path = folder.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, value).unwrap();
    }
    let mut options = run_files::options(record);
    options["mode"] = json!("AnalyzeOnly");
    options["stopBeforeCode"] = json!(true);
    options["maxConcurrentWorkers"] = json!(1);
    fs::write(folder.join("run-options.json"), options.to_string()).unwrap();
    fs::write(
        folder.join("agent-definitions.json"),
        serde_json::to_vec(
            &record
                .agent_snapshot
                .iter()
                .map(|configuration| &configuration.agent)
                .collect::<Vec<_>>(),
        )
        .unwrap(),
    )
    .unwrap();
    let models: BTreeMap<_, _> = record.agent_snapshot.iter().map(|configuration| (&configuration.agent.id,json!({"model":configuration.model,"reasoningEffort":configuration.reasoning_effort}))).collect();
    fs::write(
        folder.join("agent-models.json"),
        serde_json::to_vec(&models).unwrap(),
    )
    .unwrap();
    if !record.executions[0].execution.dry_run {
        fs::write(
            folder.join("source/ticket.md"),
            [&record.ticket_text, &record.custom_prompt]
                .into_iter()
                .filter(|text| !text.trim().is_empty())
                .map(String::as_str)
                .collect::<Vec<_>>()
                .join("\r\n\r\n"),
        )
        .unwrap();
    }
    let ba_schema: Value =
        serde_json::from_str(include_str!("../../runner/schemas/ba-analysis.schema.json")).unwrap();
    let orchestration_schema: Value = serde_json::from_str(include_str!(
        "../../runner/schemas/orchestrator-decision.schema.json"
    ))
    .unwrap();
    let mut ba = required_value(&ba_schema);
    ba["ticketKey"] = json!(record.ticket_key);
    ba["status"] = json!("ready");
    ba["workstreams"]["beDbRequired"] = json!(true);
    let mut intake = required_value(&orchestration_schema);
    intake["ticketKey"] = json!(record.ticket_key);
    intake["runFolder"] = json!(folder.to_string_lossy());
    intake["currentPhase"] = json!("intake");
    intake["status"] = json!("ready");
    intake["nextAgent"] = json!("ba-analyst");
    let mut decision = intake.clone();
    decision["currentPhase"] = json!("assignment");
    decision["agentPlan"] = json!([{"agentId":"db","required":false,"reason":"No DB work"},{"agentId":"be-db","required":true,"reason":"Backend work"},{"agentId":"fe","required":false,"reason":"No UI work"}]);
    let [intake, ba, decision] = transform(record, &folder, [intake, ba, decision]);
    let documents: BTreeMap<&str, &str> = [&ba, &decision]
        .into_iter()
        .flat_map(|stage| stage["artifactContents"].as_array().into_iter().flatten())
        .map(|artifact| {
            (
                artifact["path"].as_str().unwrap(),
                artifact["content"].as_str().unwrap(),
            )
        })
        .collect();
    for path in DOCS.into_iter().chain(["assignments/be-db.md"]) {
        fs::create_dir_all(folder.join(path).parent().unwrap()).unwrap();
        let content = if documents.is_empty() {
            LITERAL
        } else {
            documents[path]
        };
        fs::write(folder.join(path), content).unwrap();
    }
    for (path, value) in [
        ("analysis/ba-analysis.json", ba),
        ("analysis/orchestrator-intake.json", intake),
        ("assignments/orchestrator-decision.json", decision),
    ] {
        fs::write(folder.join(path), value.to_string()).unwrap();
    }
    folder
}
/**
 * Builds a completed recognized attempt by generated persistence, without invoking a supervisor.
 */
fn environment(dry_run: bool) -> Fixture {
    environment_state(dry_run, "ready", "completed")
}

/**
 * Varies only generated persisted lifecycle/outcome state without invoking any execution.
 */
fn environment_state(dry_run: bool, outcome: &str, state: &str) -> Fixture {
    environment_with(dry_run, outcome, state, |_, _| {}, |_, _, stages| stages)
}

/**
 * Builds a private generated run and optionally supplies validated rehearsal stages.
 */
fn environment_with(
    dry_run: bool,
    outcome: &str,
    state: &str,
    configure: impl FnOnce(&Store, &mut Value),
    transform: impl FnOnce(&RunRecord, &Path, [Value; 3]) -> [Value; 3],
) -> Fixture {
    let data = tempfile::tempdir().unwrap();
    let project = tempfile::tempdir().unwrap();
    fs::write(project.path().join("keep.txt"), "source stays unchanged").unwrap();
    let store =
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap();
    let mut input = json!({"source":"Manual","ticket":"REVIEW-1","projectRoot":project.path().to_string_lossy(),"mode":"FullFlow","maxConcurrentWorkers":3,"stopBeforeCode":false,"ticketText":"Authoritative requirements","customPrompt":"Captured custom instructions"});
    configure(&store, &mut input);
    let input: RunInput = serde_json::from_value(input).unwrap();
    let saved = store.create_run(input).unwrap();
    drop(store);
    let path = data.path().join("runs.json");
    let mut records: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
    records[0]["executions"] = json!([{"execution":{"executionId":"exec-a","kind":if dry_run {"simulation"} else {"analysis"},"dryRun":dry_run,"analysisOutcome":if dry_run {Value::Null} else {json!(outcome)},"analysisMessage":"Generated test only","state":state,"startedAt":"2026-11-20T00:00:00Z","endedAt":"2026-11-20T00:00:01Z","exitCode":0,"diagnostic":"No provider was called"},"request":{"action":"analyze","dryRun":dry_run,"confirmCodeChanges":false,"expectedUpdatedAt":saved["updatedAt"],"requestId":"generated-execution"}}]);
    fs::write(&path, records.to_string()).unwrap();
    let record: RunRecord = serde_json::from_value(records[0].clone()).unwrap();
    let folder = materialize(data.path(), &record, transform);
    let store = Arc::new(
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap(),
    );
    let config = Config {
        api_port: DEFAULT_API_PORT,
        frontend_port: DEFAULT_FRONTEND_PORT,
        data_dir: data.path().to_owned(),
        repository_root: Some(project.path().to_owned()),
    };
    let app = router(AppState::new(config, store.clone()));
    Fixture {
        data,
        project,
        store,
        app,
        saved,
        folder,
    }
}
/**
 * Uses the exact current guard tuple while retaining a stable retry identity.
 */
fn capture_request(fixture: &Fixture, id: &str) -> CaptureRequest {
    CaptureRequest {
        expected_execution_id: "exec-a".into(),
        expected_updated_at: fixture.saved["updatedAt"].as_str().unwrap().into(),
        expected_review_version: 0,
        request_id: id.into(),
    }
}
/**
 * Constructs an approval against the exact revision returned by capture.
 */
fn approval_request(capture: &CaptureRequest, run: &Value, id: &str) -> ApprovalRequest {
    let revision = &run["reviewRevisions"][0];
    ApprovalRequest {
        expected_execution_id: capture.expected_execution_id.clone(),
        expected_updated_at: capture.expected_updated_at.clone(),
        expected_review_version: run["reviewVersion"].as_u64().unwrap(),
        request_id: id.into(),
        revision_id: revision["revisionId"].as_str().unwrap().into(),
        content_hash: revision["contentHash"].as_str().unwrap().into(),
    }
}
/**
 * Returns the generated immutable snapshot directory from catalog metadata.
 */
fn snapshot(fixture: &Fixture, revision_id: &str) -> PathBuf {
    fixture
        .data
        .path()
        .join("reviews")
        .join(fixture.saved["ticketKey"].as_str().unwrap())
        .join(revision_id)
}
/**
 * Sends actual JSON through the local middleware without sockets or workers.
 */
async fn send(app: Router, method: &str, path: &str, body: Option<Value>) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .header("host", "127.0.0.1:5090");
    if body.is_some() {
        request = request.header("content-type", "application/json");
    }
    let response = app
        .oneshot(
            request
                .body(body.map_or_else(Body::empty, |body| Body::from(body.to_string())))
                .unwrap(),
        )
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (
        status,
        serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({"raw":String::from_utf8_lossy(&bytes)})),
    )
}

const REHEARSAL_TICKET: &str = "LIVE-FIXTURE-1";
const REHEARSAL_TEXT: &str = "A synthetic report lists only ID and Status. Specify a CSV export that includes a header and every row in view. Define one empty-result case. No integrations or code changes.";
const REHEARSAL_PROMPT: &str = "Use this supplied text only. Return analysis artifacts for review and stop before implementation.";
const STAGES: [&str; 3] = ["intake", "analysis", "assignment"];

/**
 * Saves compact synthetic role definitions before taking the actual run snapshot.
 */
fn configure_rehearsal(store: &Store, input: &mut Value) {
    for (id, context) in [
        (
            "orchestrator",
            "Route supplied requirements and return the requested analysis decision.",
        ),
        (
            "ba-analyst",
            "Analyze supplied requirements and return the requested Markdown as data.",
        ),
    ] {
        let mut agent = store
            .agents()
            .unwrap()
            .into_iter()
            .find(|item| item.agent.id == id)
            .unwrap();
        agent.agent.context = context.into();
        agent.agent.scope = "Use the generated CSV fixture only.".into();
        agent.agent.must_do = "Stop after producing analysis artifacts.".into();
        agent.agent.must_not_do = "Do not call tools, read files, or modify source.".into();
        agent.agent.allowed_paths.clear();
        agent.model = "gpt-6-luna".into();
        agent.reasoning_effort = "low".into();
        store.save_agent(agent, Some(id)).unwrap();
    }
    input["ticket"] = json!(REHEARSAL_TICKET);
    input["ticketText"] = json!(REHEARSAL_TEXT);
    input["customPrompt"] = json!(REHEARSAL_PROMPT);
    input["maxConcurrentWorkers"] = json!(1);
    input["stopBeforeCode"] = json!(true);
}

/**
 * Represents the exact request a test-only controller is allowed to dispatch.
 */
#[derive(Debug, PartialEq, Eq)]
struct FakeRequest<'a> {
    attempt: &'a analysis_worker::FixtureInput,
    stage: &'a str,
    context: &'a str,
}

/**
 * Limits a synthetic grant to one exact stage and expiry.
 */
struct FakeApproval<'a> {
    expected: FakeRequest<'a>,
    expires_at: Instant,
    cancelled: bool,
}

/**
 * Provides three predetermined responses without a transport, credentials or an endpoint.
 */
struct FakeProvider {
    responses: [Value; 3],
    calls: Vec<&'static str>,
}

impl FakeProvider {
    fn dispatch(
        &mut self,
        request: &FakeRequest<'_>,
        approval: Option<&FakeApproval<'_>>,
        now: Instant,
    ) -> Option<Vec<u8>> {
        let approval = approval?;
        let index = self.calls.len();
        let stage = *STAGES.get(index)?;
        if approval.cancelled
            || now >= approval.expires_at
            || request != &approval.expected
            || request.stage != stage
        {
            return None;
        }
        self.calls.push(stage);
        Some(serde_json::to_vec(&self.responses[index]).unwrap())
    }
}

/**
 * Runs a single sequential fixture through stage validation and materializes the exact response bytes.
 */
fn rehearse_stages(record: &RunRecord, _: &Path, stages: [Value; 3]) -> [Value; 3] {
    rehearse_stages_with(record, stages, |_, _, _| {})
}

/**
 * Lets the host transport test observe the same validated stage inputs and responses.
 */
fn rehearse_stages_with(
    record: &RunRecord,
    mut stages: [Value; 3],
    mut observe: impl FnMut(&str, &str, &str),
) -> [Value; 3] {
    let started = Instant::now();
    let expires_at = started + Duration::from_secs(28);
    stages[0]["runFolder"] = json!(record.ticket_key);
    stages[1]["artifactContents"] = json!(DOCS.iter()
        .filter(|&&path| path != "analysis/specification.md")
        .map(|path| json!({"path":path,"content":"# Synthetic CSV requirements\nInclude ID, Status, and a header. An empty view exports just the header.\n"}))
        .collect::<Vec<_>>());
    stages[2]["runFolder"] = json!(record.ticket_key);
    stages[2]["nextAgent"] = json!("user");
    stages[2]["artifactContents"] = json!([
        {"path":"analysis/specification.md","content":"# Synthetic CSV specification\nExport every visible row with columns ID and Status. An empty view exports just the header.\n"},
        {"path":"assignments/be-db.md","content":"# Proposed assignment for review\nSpecify CSV export behavior and empty-view coverage.\n"}
    ]);

    let payload_json = analysis_worker::capture(record).unwrap();
    let input = analysis_worker::FixtureInput {
        protocol_version: u32::from(analysis_worker::PROTOCOL_VERSION),
        job_id: "generated-job".into(),
        execution_id: "exec-a".into(),
        run_id: record.ticket_key.clone(),
        nonce: "0123456789abcdef0123456789abcdef".into(),
        fence: 7,
        profile_hash: analysis_worker::PROFILE_HASH.into(),
        payload_sha256: analysis_worker::payload_hash(&payload_json),
        payload_json,
        scenario: analysis_worker::Scenario::Ready,
    };
    let frame = serde_json::to_vec(&input).unwrap();
    let input = analysis_worker::read_input(frame.as_slice()).unwrap();
    println!("REHEARSAL_INPUT_BYTES {}", frame.len());
    let payload = analysis_worker::validate_input(&input).unwrap();
    assert_eq!(payload.ticket_text, REHEARSAL_TEXT);
    assert_eq!(payload.custom_prompt, REHEARSAL_PROMPT);
    let mut provider = FakeProvider {
        responses: stages,
        calls: Vec::new(),
    };
    let mut prior = String::new();
    let mut validated = Vec::new();
    let mut artifact_bytes = 0;
    for (index, stage) in STAGES.into_iter().enumerate() {
        let context = analysis_worker::stage_context(stage, &input, &payload, &prior).unwrap();
        assert!(context.ends_with(&format!("Validated predecessor JSON: {prior}")));
        let request = FakeRequest {
            attempt: &input,
            stage,
            context: &context,
        };
        let mut approval = FakeApproval {
            expected: FakeRequest {
                attempt: &input,
                stage,
                context: &context,
            },
            expires_at,
            cancelled: false,
        };

        assert!(provider.dispatch(&request, None, started).is_none());
        assert!(
            provider
                .dispatch(&request, Some(&approval), expires_at)
                .is_none()
        );
        approval.cancelled = true;
        assert!(
            provider
                .dispatch(&request, Some(&approval), started)
                .is_none()
        );
        approval.cancelled = false;

        for (field, wrong) in [
            ("runId", json!("OTHER-RUN")),
            ("executionId", json!("old-attempt")),
            ("jobId", json!("foreign-job")),
            ("nonce", json!("fedcba9876543210fedcba9876543210")),
            ("fence", json!(input.fence - 1)),
            ("payloadSha256", json!("0".repeat(64))),
        ] {
            let mut altered = serde_json::to_value(&input).unwrap();
            altered[field] = wrong;
            let altered = serde_json::from_value(altered).unwrap();
            let wrong_request = FakeRequest {
                attempt: &altered,
                ..request
            };
            assert!(
                provider
                    .dispatch(&wrong_request, Some(&approval), started)
                    .is_none(),
                "{field}"
            );
        }
        let wrong_stage = FakeRequest {
            stage: STAGES[(index + 1) % STAGES.len()],
            ..request
        };
        let wrong_context = FakeRequest {
            context: "mismatched predecessor",
            ..request
        };
        assert!(
            provider
                .dispatch(&wrong_stage, Some(&approval), started)
                .is_none()
        );
        assert!(
            provider
                .dispatch(&wrong_context, Some(&approval), started)
                .is_none()
        );
        assert_eq!(provider.calls, STAGES[..index]);

        let response = provider
            .dispatch(&request, Some(&approval), Instant::now())
            .unwrap();
        assert!(
            provider
                .dispatch(&request, Some(&approval), Instant::now())
                .is_none()
        );
        assert_eq!(provider.calls, STAGES[..=index]);
        assert!(response.len() < worker_simulator::MAX_FRAME_BYTES);
        let value: Value = serde_json::from_slice(&response).unwrap();
        analysis_worker::validate_stage(stage, &value, &input.run_id).unwrap();
        assert_eq!(value["status"], "ready");
        let mut invalid = value.clone();
        invalid["ticketKey"] = json!("OTHER-RUN");
        assert!(analysis_worker::validate_stage(stage, &invalid, &input.run_id).is_err());
        for document in value["artifactContents"].as_array().into_iter().flatten() {
            let bytes = document["content"].as_str().unwrap().len();
            assert!(bytes <= worker_simulator::MAX_DOCUMENT_BYTES);
            artifact_bytes += bytes;
        }
        artifact_bytes += response.len();
        prior = String::from_utf8(response).unwrap();
        observe(stage, &context, &prior);
        validated.push(value);
    }
    assert!(artifact_bytes <= worker_simulator::MAX_ARTIFACT_BYTES);
    assert!(Instant::now() < expires_at);
    validated.try_into().unwrap()
}

/**
 * Emits only the generated fixture's exact host wire inputs and locally validated response text.
 */
#[test]
fn host_transport_synthetic_fixture() {
    let fixture = environment_with(
        false,
        "ready",
        "completed",
        configure_rehearsal,
        |record, _, stages| {
            rehearse_stages_with(record, stages, |stage, context, response| {
                let schema = if stage == "analysis" {
                    include_str!("../../runner/schemas/ba-analysis.schema.json")
                } else {
                    include_str!("../../runner/schemas/orchestrator-decision.schema.json")
                };
                let schema: Value = serde_json::from_str(schema).unwrap();
                let input = format!("{context}\n\nOutput schema:\n{schema}");
                println!(
                    "HOST_TRANSPORT_FIXTURE {}",
                    json!({"stage": stage, "input": input, "expected": response})
                );
            })
        },
    );
    assert_eq!(fixture.saved["sourceTicketId"], REHEARSAL_TICKET);
}

/**
 * Rehearses scoped fake dispatch and the actual artifact-only approval endpoints in one test process.
 */
#[tokio::test(flavor = "current_thread")]
async fn one_worker_fake_provider_rehearses_both_gates() {
    #[cfg(target_os = "linux")]
    if let Ok(profile) = worker_simulator::measure_profile()
        && profile.profile_matches
    {
        println!(
            "REHEARSAL_PROFILE {}",
            serde_json::to_string(&profile).unwrap()
        );
    }

    let fixture = environment_with(
        false,
        "ready",
        "completed",
        configure_rehearsal,
        rehearse_stages,
    );
    let key = fixture.saved["ticketKey"].as_str().unwrap();
    let route = format!("/api/agents/runs/{key}");
    assert_eq!(
        fixture.store.run_record(key).unwrap().source_ticket_id,
        REHEARSAL_TICKET
    );
    assert_eq!(fixture.saved["maxConcurrentWorkers"], 1);
    let (status, runtime) = send(fixture.app.clone(), "GET", "/api/agents/runtime", None).await;
    assert_eq!(status, StatusCode::OK);
    for key in [
        "analysisAvailable",
        "liveExecutionAvailable",
        "implementationAvailable",
    ] {
        assert_eq!(runtime[key], false, "{runtime}");
    }
    let run_before = fixture.store.run(key).unwrap();
    let (status, _) = send(
        fixture.app.clone(), "POST", &format!("{route}/start"),
        Some(json!({"action":"analyze","dryRun":false,"confirmCodeChanges":false,"expectedUpdatedAt":fixture.saved["updatedAt"],"requestId":"blocked-real-start"})),
    ).await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
    let run_after = fixture.store.run(key).unwrap();
    assert_eq!(run_before, run_after);

    let capture = capture_request(&fixture, "capture-rehearsal");
    let (status, captured) = send(
        fixture.app.clone(),
        "POST",
        &format!("{route}/revisions"),
        Some(json!(capture)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{captured}");
    assert_eq!(captured["reviewRevisions"][0]["approved"], false);
    let approval = approval_request(&capture, &captured, "approve-rehearsal");
    let detail = fixture.store.review(key, &approval.revision_id).unwrap();
    assert_eq!(detail["integrity"], "valid");
    assert_eq!(detail["canApprove"], true, "{detail}");
    assert_eq!(detail["canImplement"], false);
    let path = "analysis/specification.md";
    let content = fixture
        .store
        .review_file(key, &approval.revision_id, path, &approval.content_hash)
        .unwrap();
    let assignment: Value = serde_json::from_slice(
        &fs::read(
            fixture
                .folder
                .join("assignments/orchestrator-decision.json"),
        )
        .unwrap(),
    )
    .unwrap();
    assert_eq!(
        content["content"],
        assignment["artifactContents"][0]["content"]
    );

    let approve_route = format!("{route}/approve");
    for (field, wrong) in [
        ("contentHash", json!("0".repeat(64))),
        ("expectedExecutionId", json!("old-attempt")),
        ("expectedReviewVersion", json!(0)),
    ] {
        let mut altered = serde_json::to_value(&approval).unwrap();
        altered[field] = wrong;
        let (status, body) = send(fixture.app.clone(), "POST", &approve_route, Some(altered)).await;
        assert_eq!(status, StatusCode::CONFLICT, "{field}: {body}");
    }
    assert_eq!(
        fixture.store.run(key).unwrap()["reviewRevisions"][0]["approved"],
        false
    );

    let (status, approved) = send(
        fixture.app.clone(),
        "POST",
        &approve_route,
        Some(json!(approval)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["reviewVersion"], 2);
    assert_eq!(
        approved["reviewRevisions"][0]["approvalScope"],
        "artifacts-only"
    );
    assert_eq!(approved["capabilities"]["canStart"], false);
    assert_eq!(fixture.store.run_record(key).unwrap().executions.len(), 1);
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        "source stays unchanged"
    );
    println!(
        "REHEARSAL workers=1 stages=intake,analysis,assignment fakeCalls=3 unauthorizedCalls=0 artifactApproval=artifacts-only realExecution=disabled"
    );
}

/**
 * Verifies exact capture/approval identity, explicit artifact scope, immutable preview and retry semantics.
 */
#[tokio::test]
async fn capture_approve_and_replay_are_hash_bound_without_execution() {
    let fixture = environment(false);
    let key = fixture.saved["ticketKey"].as_str().unwrap();
    let capture = capture_request(&fixture, "capture-a");
    let route = format!("/api/agents/runs/{key}");
    let (status, run) = send(
        fixture.app.clone(),
        "POST",
        &(route.clone() + "/revisions"),
        Some(json!(capture)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{run}");
    assert_eq!(run["reviewVersion"], 1);
    assert_eq!(run["updatedAt"], fixture.saved["updatedAt"]);
    assert_eq!(run["capabilities"]["canStart"], false);
    let approval = approval_request(&capture, &run, "approve-a");
    let detail = fixture.store.review(key, &approval.revision_id).unwrap();
    assert_eq!(detail["integrity"], "valid");
    assert_eq!(detail["canApprove"], true, "{detail}");
    assert_eq!(detail["canImplement"], false);
    assert_eq!(detail["agentPlan"].as_array().unwrap().len(), 3);
    let file = fixture
        .store
        .review_file(key, &approval.revision_id, DOCS[0], &approval.content_hash)
        .unwrap();
    assert_eq!(file["content"], LITERAL);
    assert_eq!(file["executionId"], "exec-a");
    assert_eq!(file["revisionId"], approval.revision_id);
    assert_eq!(file["contentHash"], approval.content_hash);
    let (status, approved) = send(
        fixture.app.clone(),
        "POST",
        &(route + "/approve"),
        Some(json!(approval)),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{approved}");
    assert_eq!(approved["reviewVersion"], 2);
    assert_eq!(approved["updatedAt"], fixture.saved["updatedAt"]);
    assert_eq!(
        approved["reviewRevisions"][0]["approvalScope"],
        "artifacts-only"
    );
    assert_eq!(approved["capabilities"]["canStart"], false);
    assert_eq!(
        fixture.store.capture_review(key, capture.clone()).unwrap()["reviewVersion"],
        2
    );
    assert_eq!(
        fixture.store.approve_review(key, approval.clone()).unwrap()["reviewVersion"],
        2
    );
    let mut wrong = capture;
    wrong.expected_review_version = 1;
    assert!(matches!(
        fixture.store.capture_review(key, wrong),
        Err(StoreError::Conflict(_))
    ));
    let mut wrong = approval;
    wrong.content_hash = "0".repeat(64);
    assert!(matches!(
        fixture.store.approve_review(key, wrong),
        Err(StoreError::Conflict(_))
    ));
    assert_eq!(
        fs::read_to_string(fixture.project.path().join("keep.txt")).unwrap(),
        "source stays unchanged"
    );
}
/**
 * Samples can be captured and read but cannot acquire approval under a forged real-looking payload.
 */
#[test]
fn sample_snapshots_never_approve() {
    let fixture = environment(true);
    let key = fixture.saved["ticketKey"].as_str().unwrap();
    let capture = capture_request(&fixture, "sample-a");
    let run = fixture.store.capture_review(key, capture.clone()).unwrap();
    let approval = approval_request(&capture, &run, "sample-approval");
    let detail = fixture.store.review(key, &approval.revision_id).unwrap();
    assert_eq!(detail["integrity"], "valid");
    assert_eq!(detail["dryRun"], true);
    assert_eq!(detail["canApprove"], false);
    assert!(matches!(
        fixture.store.approve_review(key, approval),
        Err(StoreError::Conflict(_))
    ));
}
/**
 * Later intake edits invalidate current approval while historical bytes and audit fields stay readable.
 */
#[test]
fn edits_reversions_and_noops_preserve_snapshot_history_and_monotonic_review_versions() {
    let fixture = environment(false);
    let key = fixture.saved["ticketKey"].as_str().unwrap();
    let capture = capture_request(&fixture, "capture-history");
    let run = fixture.store.capture_review(key, capture.clone()).unwrap();
    let approval = approval_request(&capture, &run, "approve-history");
    let approved = fixture.store.approve_review(key, approval.clone()).unwrap();
    let noop:RunPatch=serde_json::from_value(json!({"customPrompt":"Captured custom instructions","expectedUpdatedAt":approved["updatedAt"]})).unwrap();
    assert_eq!(
        fixture.store.update_run(key, noop).unwrap()["reviewVersion"],
        2
    );
    let patch: RunPatch = serde_json::from_value(
        json!({"customPrompt":"Changed instructions","expectedUpdatedAt":approved["updatedAt"]}),
    )
    .unwrap();
    let changed = fixture.store.update_run(key, patch).unwrap();
    assert_eq!(changed["reviewVersion"], 3);
    assert!(changed["currentReviewRevisionId"].is_null());
    let old = fixture.store.review(key, &approval.revision_id).unwrap();
    assert_eq!(old["integrity"], "valid");
    assert_eq!(old["approved"], false);
    assert!(old["approvedAt"].is_string());
    assert_eq!(old["approvalScope"], "artifacts-only");
    assert_eq!(
        fixture
            .store
            .review_file(key, &approval.revision_id, DOCS[0], &approval.content_hash)
            .unwrap()["content"],
        LITERAL
    );
    assert_eq!(
        fixture.store.approve_review(key, approval).unwrap()["reviewVersion"],
        3
    );
    assert_eq!(
        fixture.store.capture_review(key, capture).unwrap()["reviewVersion"],
        3
    );
    let patch:RunPatch=serde_json::from_value(json!({"customPrompt":"Captured custom instructions","expectedUpdatedAt":changed["updatedAt"]})).unwrap();
    let reverted = fixture.store.update_run(key, patch).unwrap();
    assert_eq!(reverted["reviewVersion"], 4);
    assert_eq!(reverted["reviewRevisions"][0]["approved"], false);
}
/**
 * Coherent physical input/settings/options changes cannot impersonate the authoritative saved intake.
 */
#[test]
fn coherent_materialization_tampering_is_rejected() {
    for mode in ["input", "ticket", "options", "settings", "provider"] {
        let fixture = environment(false);
        let key = fixture.saved["ticketKey"].as_str().unwrap();
        match mode {
            "input" => fs::write(
                fixture.folder.join("source/ticket-input.md"),
                "different saved task",
            )
            .unwrap(),
            "ticket" => fs::write(
                fixture.folder.join("source/ticket.md"),
                "different analyzed task",
            )
            .unwrap(),
            "options" => {
                let path = fixture.folder.join("run-options.json");
                let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                value["projectRoot"] = json!("different source");
                fs::write(path, value.to_string()).unwrap();
            }
            "provider" => {
                let path = fixture.folder.join("agent-models.json");
                let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                let agent_id = fixture.store.run_record(key).unwrap().agent_snapshot[0].agent.id.clone();
                value[agent_id]["provider"] = json!("anthropic-api");
                fs::write(path, value.to_string()).unwrap();
            }
            _ => {
                for name in [
                    "agent-profiles.json",
                    "agent-definitions.json",
                    "agent-models.json",
                ] {
                    let path = fixture.folder.join(name);
                    let mut value: Value =
                        serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
                    if name == "agent-profiles.json" {
                        value[0]["agent"]["context"] = json!("coherently changed context");
                        value[0]["model"] = json!("changed-model");
                    } else if name == "agent-definitions.json" {
                        value[0]["context"] = json!("coherently changed context");
                    } else {
                        let agent_id = fixture.store.run_record(key).unwrap().agent_snapshot[0]
                            .agent
                            .id
                            .clone();
                        value[agent_id]["model"] = json!("changed-model");
                    }
                    fs::write(path, value.to_string()).unwrap();
                }
            }
        }
        assert!(
            matches!(
                fixture
                    .store
                    .capture_review(key, capture_request(&fixture, "tamper")),
                Err(StoreError::Conflict(_))
            ),
            "{mode}"
        );
        assert!(
            fixture
                .store
                .run_record(key)
                .unwrap()
                .review_revisions
                .is_empty()
        );
    }
}
/**
 * Recomputing exact bytes rejects both live and snapshot edits without relying on length or timestamps.
 */
#[test]
fn changed_live_or_immutable_bytes_never_approve() {
    for tamper_snapshot in [false, true] {
        let fixture = environment(false);
        let key = fixture.saved["ticketKey"].as_str().unwrap();
        let capture = capture_request(&fixture, "capture-tamper");
        let run = fixture.store.capture_review(key, capture.clone()).unwrap();
        let approval = approval_request(&capture, &run, "approval-tamper");
        let path = if tamper_snapshot {
            snapshot(&fixture, &approval.revision_id).join(DOCS[0])
        } else {
            fixture.folder.join(DOCS[0])
        };
        let old_metadata = fs::metadata(&path).unwrap();
        let old_time = old_metadata.modified().unwrap();
        let mut content = fs::read(&path).unwrap();
        content[0] = b'!';
        fs::write(&path, &content).unwrap();
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_modified(old_time).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), old_metadata.len());
        assert!(matches!(
            fixture.store.approve_review(key, approval.clone()),
            Err(StoreError::Conflict(_))
        ));
        let detail = fixture.store.review(key, &approval.revision_id).unwrap();
        assert_eq!(detail["canApprove"], false);
        if tamper_snapshot {
            assert!(
                fixture
                    .store
                    .review_file(key, &approval.revision_id, DOCS[0], &approval.content_hash)
                    .is_err()
            );
        } else {
            assert_eq!(
                fixture
                    .store
                    .review_file(key, &approval.revision_id, DOCS[0], &approval.content_hash)
                    .unwrap()["content"],
                LITERAL
            );
        }
    }
}
/**
 * Enforces all canonical schema fields and numeric bounds plus every blocker owner and role decision.
 */
#[test]
fn malformed_schema_questions_and_all_blocker_owners_fail_closed() {
    for mode in [
        "missing",
        "extra",
        "minimum",
        "agent-blocker",
        "user-question",
        "missing-role",
        "contradictory",
    ] {
        let fixture = environment(false);
        let key = fixture.saved["ticketKey"].as_str().unwrap();
        let path = fixture.folder.join(
            if mode == "agent-blocker" || mode == "missing-role" || mode == "contradictory" {
                "assignments/orchestrator-decision.json"
            } else {
                "analysis/ba-analysis.json"
            },
        );
        let mut value: Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        match mode {
            "missing" => {
                value.as_object_mut().unwrap().remove("requirementSummary");
            }
            "extra" => value["unknown"] = json!(true),
            "minimum" => {
                let schema: Value = serde_json::from_str(include_str!(
                    "../../runner/schemas/ba-analysis.schema.json"
                ))
                .unwrap();
                let mut step = required_value(&schema["properties"]["implementationPlan"]["items"]);
                step["step"] = json!(0);
                value["implementationPlan"] = json!([step]);
            }
            "agent-blocker" => {
                value["blockers"] = json!([{"owner":"be-db","question":"Agent-owned blocker","impact":"Cannot finish"}])
            }
            "user-question" => {
                value["openQuestions"] =
                    json!([{"question":"Decision?","impact":"Cannot finish","blocking":true}])
            }
            "missing-role" => value["agentPlan"] = json!([]),
            _ => value["agentPlan"][1]["required"] = json!(false),
        }
        fs::write(path, value.to_string()).unwrap();
        assert!(
            matches!(
                fixture
                    .store
                    .capture_review(key, capture_request(&fixture, "invalid")),
                Err(StoreError::Conflict(_))
            ),
            "{mode}"
        );
    }
}
/**
 * Same-request races publish once, and an edit/approval race cannot leave current approval for stale intake.
 */
#[test]
fn store_transactions_serialize_capture_approve_and_edit() {
    let fixture = environment(false);
    let key = fixture.saved["ticketKey"].as_str().unwrap().to_owned();
    let capture = capture_request(&fixture, "race-capture");
    let barrier = Arc::new(Barrier::new(3));
    let mut threads = Vec::new();
    for _ in 0..2 {
        let (store, key, request, barrier) = (
            fixture.store.clone(),
            key.clone(),
            capture.clone(),
            barrier.clone(),
        );
        threads.push(std::thread::spawn(move || {
            barrier.wait();
            store.capture_review(&key, request).unwrap()
        }));
    }
    barrier.wait();
    for thread in threads {
        assert_eq!(thread.join().unwrap()["reviewVersion"], 1);
    }
    let run = fixture.store.run(&key).unwrap();
    assert_eq!(run["reviewRevisions"].as_array().unwrap().len(), 1);
    let approval = approval_request(&capture, &run, "race-approve");
    let barrier = Arc::new(Barrier::new(3));
    let (store, key2, request, barrier2) = (
        fixture.store.clone(),
        key.clone(),
        approval.clone(),
        barrier.clone(),
    );
    let approve = std::thread::spawn(move || {
        barrier2.wait();
        store.approve_review(&key2, request)
    });
    let (store, key2, barrier2) = (fixture.store.clone(), key.clone(), barrier.clone());
    let edit = std::thread::spawn(move || {
        let patch: RunPatch =
            serde_json::from_value(json!({"customPrompt":"Racing changed intake"})).unwrap();
        barrier2.wait();
        store.update_run(&key2, patch)
    });
    barrier.wait();
    let _ = approve.join().unwrap();
    edit.join().unwrap().unwrap();
    let detail = fixture.store.review(&key, &approval.revision_id).unwrap();
    assert_eq!(detail["approved"], false);
    assert_eq!(detail["canApprove"], false);
}
/**
 * A failed catalog commit leaves an invisible retained orphan and cannot publish review authority.
 */
#[test]
fn publication_failure_never_publishes_or_adopts_orphans() {
    let fixture = environment(false);
    let key = fixture.saved["ticketKey"].as_str().unwrap();
    let catalog = fixture.data.path().join("runs.json");
    let original = fs::read(&catalog).unwrap();
    fs::remove_file(&catalog).unwrap();
    fs::create_dir(&catalog).unwrap();
    assert!(matches!(
        fixture
            .store
            .capture_review(key, capture_request(&fixture, "failed-publish")),
        Err(StoreError::Unavailable)
    ));
    assert!(
        fixture
            .store
            .run_record(key)
            .unwrap()
            .review_revisions
            .is_empty()
    );
    let parent = fixture.data.path().join("reviews").join(key);
    let directories: Vec<_> = fs::read_dir(&parent)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(directories.len(), 1);
    let orphan = directories[0].file_name().unwrap().to_str().unwrap();
    assert!(matches!(
        fixture.store.review(key, orphan),
        Err(StoreError::NotFound)
    ));
    fs::remove_dir(&catalog).unwrap();
    fs::write(catalog, original).unwrap();
    let run = fixture
        .store
        .capture_review(key, capture_request(&fixture, "retry-publish"))
        .unwrap();
    assert_eq!(run["reviewVersion"], 1);
    assert_eq!(fs::read_dir(parent).unwrap().count(), 2);
}
/**
 * Keeps HTTP field guards, path allowlists and hash/revision ownership explicit.
 */
#[tokio::test]
async fn http_guards_reject_unknown_fields_paths_and_hash_replay() {
    let fixture = environment(false);
    let key = fixture.saved["ticketKey"].as_str().unwrap();
    let route = format!("/api/agents/runs/{key}");
    let mut body = json!(capture_request(&fixture, "http-bad"));
    body["confirmCodeChanges"] = json!(true);
    let (status, _) = send(
        fixture.app.clone(),
        "POST",
        &(route.clone() + "/revisions"),
        Some(body),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let capture = capture_request(&fixture, "http-good");
    let run = fixture.store.capture_review(key, capture.clone()).unwrap();
    let approval = approval_request(&capture, &run, "http-approve");
    for path in [
        "../runs.json",
        "source/.env",
        "analysis/requirements.md:stream",
        "analysis/REQUIREMENTS.md",
    ] {
        assert!(matches!(
            fixture
                .store
                .review_file(key, &approval.revision_id, path, &approval.content_hash),
            Err(StoreError::NotFound)
        ));
    }
    let (status, _) = send(
        fixture.app.clone(),
        "GET",
        &format!(
            "{route}/revisions/{}/file?path=analysis%2Frequirements.md&expectedContentHash={}",
            approval.revision_id,
            "0".repeat(64)
        ),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert!(matches!(
        fixture.store.review(key, "other-revision"),
        Err(StoreError::NotFound)
    ));
}
/**
 * Rejects linked captured paths without copying bytes from outside the owned attempt.
 */
#[cfg(unix)]
#[test]
fn symbolic_and_hard_links_fail_closed() {
    use std::os::unix::fs::symlink;
    for hard in [false, true] {
        let fixture = environment(false);
        let path = fixture.folder.join(DOCS[0]);
        fs::remove_file(&path).unwrap();
        let outside = fixture.project.path().join("keep.txt");
        if hard {
            fs::hard_link(outside, &path).unwrap();
        } else {
            symlink(outside, &path).unwrap();
        }
        assert!(
            fixture
                .store
                .capture_review(
                    fixture.saved["ticketKey"].as_str().unwrap(),
                    capture_request(&fixture, "linked")
                )
                .is_err()
        );
    }
}

/**
 * Committed review identity/audit survive an actual store restart; unknown disk directories stay invisible.
 */
#[test]
fn committed_history_survives_restart_without_orphan_adoption() {
    let fixture = environment(false);
    let key = fixture.saved["ticketKey"].as_str().unwrap().to_owned();
    let capture = capture_request(&fixture, "restart-capture");
    let run = fixture.store.capture_review(&key, capture.clone()).unwrap();
    let approval = approval_request(&capture, &run, "restart-approval");
    fixture
        .store
        .approve_review(&key, approval.clone())
        .unwrap();
    let orphan = fixture
        .data
        .path()
        .join("reviews")
        .join(&key)
        .join("review-orphan");
    fs::create_dir(&orphan).unwrap();
    fs::write(orphan.join("partial"), b"no publication authority").unwrap();
    let Fixture {
        data,
        project,
        store,
        app,
        ..
    } = fixture;
    drop(app);
    drop(store);
    let store =
        Store::open_with_repository_root(data.path(), Some(project.path().to_owned())).unwrap();
    let current = store.run(&key).unwrap();
    assert_eq!(current["reviewVersion"], 2);
    assert_eq!(current["reviewRevisions"].as_array().unwrap().len(), 1);
    assert_eq!(
        store.review(&key, &approval.revision_id).unwrap()["approved"],
        true
    );
    assert!(matches!(
        store.review(&key, "review-orphan"),
        Err(StoreError::NotFound)
    ));
    assert!(orphan.join("partial").is_file());
}
/**
 * Wrong identity tokens and non-ready lifecycle/business outcomes cannot create a review revision.
 */
#[test]
fn stale_tokens_outcomes_and_active_states_cannot_capture() {
    for (outcome, state) in [
        ("blocked", "completed"),
        ("needs-user-input", "completed"),
        ("no-action-needed", "completed"),
        ("failed", "completed"),
        ("ready", "failed"),
        ("ready", "interrupted"),
        ("ready", "running"),
    ] {
        let fixture = environment_state(false, outcome, state);
        let key = fixture.saved["ticketKey"].as_str().unwrap();
        assert_eq!(
            fixture.store.run(key).unwrap()["reviewCapabilities"]["canCapture"],
            false
        );
        assert!(matches!(
            fixture
                .store
                .capture_review(key, capture_request(&fixture, "ineligible")),
            Err(StoreError::Conflict(_))
        ));
    }
    for token in ["execution", "intake", "review"] {
        let fixture = environment(false);
        let mut request = capture_request(&fixture, "stale-token");
        match token {
            "execution" => request.expected_execution_id = "exec-other".into(),
            "intake" => request.expected_updated_at = "older-intake".into(),
            _ => request.expected_review_version = 1,
        }
        assert!(matches!(
            fixture
                .store
                .capture_review(fixture.saved["ticketKey"].as_str().unwrap(), request),
            Err(StoreError::Conflict(_))
        ));
    }
}
/**
 * Different runs and explicit actions cannot reuse another review's hash or retry identity.
 */
#[test]
fn cross_run_hash_and_cross_action_replay_never_approve() {
    let left = environment(false);
    let right = environment(false);
    let left_capture = capture_request(&left, "capture-left");
    let right_capture = capture_request(&right, "capture-right");
    let left_run = left
        .store
        .capture_review(
            left.saved["ticketKey"].as_str().unwrap(),
            left_capture.clone(),
        )
        .unwrap();
    let right_run = right
        .store
        .capture_review(
            right.saved["ticketKey"].as_str().unwrap(),
            right_capture.clone(),
        )
        .unwrap();
    let mut request = approval_request(&right_capture, &right_run, "cross-hash");
    assert_ne!(
        left_run["reviewRevisions"][0]["contentHash"],
        right_run["reviewRevisions"][0]["contentHash"]
    );
    request.content_hash = left_run["reviewRevisions"][0]["contentHash"]
        .as_str()
        .unwrap()
        .into();
    assert!(matches!(
        right
            .store
            .approve_review(right.saved["ticketKey"].as_str().unwrap(), request),
        Err(StoreError::Conflict(_))
    ));
    let request = approval_request(&left_capture, &left_run, &left_capture.request_id);
    assert!(matches!(
        left.store
            .approve_review(left.saved["ticketKey"].as_str().unwrap(), request),
        Err(StoreError::Conflict(_))
    ));
}
/**
 * Per-file bounds and a blocked review storage parent fail before catalog publication.
 */
#[test]
fn resource_and_storage_parent_failures_do_not_publish() {
    for mode in ["oversized", "storage-parent"] {
        let fixture = environment(false);
        if mode == "oversized" {
            fs::write(fixture.folder.join(DOCS[0]), vec![b'x'; 1024 * 1024 + 1]).unwrap();
        } else {
            fs::write(fixture.data.path().join("reviews"), b"not a directory").unwrap();
        }
        assert!(
            fixture
                .store
                .capture_review(
                    fixture.saved["ticketKey"].as_str().unwrap(),
                    capture_request(&fixture, "bounded")
                )
                .is_err()
        );
        assert!(
            fixture
                .store
                .run_record(fixture.saved["ticketKey"].as_str().unwrap())
                .unwrap()
                .review_revisions
                .is_empty()
        );
    }
}
/**
 * Both leaf and ancestor case collisions are rejected rather than selecting platform-dependent content.
 */
#[cfg(unix)]
#[test]
fn case_colliding_files_and_directories_fail_closed() {
    for directory in [false, true] {
        let fixture = environment(false);
        if directory {
            fs::create_dir(fixture.folder.join("Analysis")).unwrap();
        } else {
            fs::write(
                fixture.folder.join("analysis/Requirements.md"),
                b"ambiguous case",
            )
            .unwrap();
        }
        assert!(
            fixture
                .store
                .capture_review(
                    fixture.saved["ticketKey"].as_str().unwrap(),
                    capture_request(&fixture, "case-collision")
                )
                .is_err()
        );
    }
}
