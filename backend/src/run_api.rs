//! Saved run intake, bounded previews, and explicitly opt-in owned simulations.

use crate::{
    api::{ApiError, AppState, invalid_json, run_storage},
    revisions::{ApprovalRequest, CaptureRequest},
    runner::{CancelRequest, StartRequest},
    runs::{RunInput, RunPatch},
};
use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};

/**
 * Places intake, simulation ownership, and previews under the existing local-origin middleware.
 */
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/agents/runtime", get(runtime))
        .route("/api/agents/overview", get(overview))
        .route("/api/agents/runs", get(list).post(create))
        .route(
            "/api/agents/runs/{key}",
            get(detail).put(update).delete(remove),
        )
        .route("/api/agents/runs/{key}/file", get(file))
        .route("/api/agents/runs/{key}/revisions", post(capture_review))
        .route("/api/agents/runs/{key}/revisions/{revisionId}", get(review))
        .route(
            "/api/agents/runs/{key}/revisions/{revisionId}/file",
            get(review_file),
        )
        .route("/api/agents/runs/{key}/approve", post(approve_review))
        .route("/api/agents/runs/{key}/plan-approval", post(approve_plan))
        .route("/api/agents/runs/{key}/b3-review", post(record_b3_review))
        .route("/api/agents/runs/{key}/deployment-confirmation", post(confirm_deployment))
        .route("/api/agents/runs/{key}/workflow-review", post(approve_workflow_review))
        .route("/api/agents/runs/{key}/start", post(start))
        .route("/api/agents/runs/{key}/cancel", post(cancel))
}

/**
 * Reports current native configuration without probing credentials or invoking an external CLI.
 */
async fn runtime(State(state): State<AppState>) -> Json<Value> {
    Json(state.runner.runtime())
}

/**
 * Decorates compatible phase-three run summaries with current runtime ownership capabilities.
 */
fn run_list(state: &AppState) -> Result<Value, crate::storage::StoreError> {
    Ok(Value::Array(
        state
            .store
            .runs()?
            .as_array()
            .ok_or(crate::storage::StoreError::Unavailable)?
            .iter()
            .cloned()
            .map(|run| state.runner.decorate(run))
            .collect(),
    ))
}

/**
 * Reports actual active simulation identities and the same capability reason used by run details.
 */
async fn overview(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        let runs = run_list(&state)?;
        let active: Vec<_> = runs.as_array().unwrap().iter().filter(|run| run["isActive"] == true).map(|run| run["ticketKey"].clone()).collect();
        let runtime = state.runner.runtime();
        Ok(json!({"runs":runs,"activeRunKey":active.first().cloned().unwrap_or(json!("")),"activeRunKeys":active,
            "available":runtime["dryRunAvailable"],"canWrite":true,"doNotCommitOrPush":true,"executionMessage":runtime["reason"]}))
    }).await.map(Json)
}

/**
 * Lists independent saved runs with simulation capabilities supplied by the current server.
 */
async fn list(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    run_storage(move || run_list(&state)).await.map(Json)
}

/**
 * Captures intake only; saving never starts a worker.
 */
async fn create(
    State(state): State<AppState>,
    payload: Result<Json<RunInput>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(input) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .create_run(input)
            .map(|run| state.runner.decorate(run))
    })
    .await
    .map(Json)
}

/**
 * Returns one run with durable attempt state and bounded artifact/log metadata.
 */
async fn detail(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.run(&key).map(|run| state.runner.decorate(run)))
        .await
        .map(Json)
}

/**
 * Applies an inactive patch; active execution reservations are enforced under the catalog mutex.
 */
async fn update(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<RunPatch>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(input) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .update_run(&key, input)
            .map(|run| state.runner.decorate(run))
    })
    .await
    .map(Json)
}

/**
 * Removes inactive metadata only and never recursively deletes source or output directories.
 */
async fn remove(
    State(state): State<AppState>,
    Path(key): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state.store.delete_run(&key)?;
        Ok(json!({"ticketKey":key,"deleted":true}))
    })
    .await
    .map(Json)
}

/**
 * Carries a run-relative preview path and optional observed attempt, never an arbitrary host location.
 */
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct FileQuery {
    path: String,
    /**
     * Pins the preview to the observed attempt; an explicit empty value asserts no execution.
     */
    expected_execution_id: Option<String>,
}

/**
 * Returns a bounded preview, optionally pinned to the captured execution identity.
 */
async fn file(
    State(state): State<AppState>,
    Path(key): Path<String>,
    Query(query): Query<FileQuery>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state
            .store
            .run_file_for_execution(&key, &query.path, query.expected_execution_id.as_deref())
            .map(|file| json!(file))
    })
    .await
    .map(Json)
}

/**
 * Accepts only the frozen simulation payload and reports the durable server-created execution identity.
 */
async fn start(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<StartRequest>, JsonRejection>,
) -> Result<(StatusCode, Json<Value>), ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || state.runner.start(&key, request))
        .await
        .map(|value| (StatusCode::ACCEPTED, Json(value)))
}

/**
 * Approves the exact current offline Full workflow plan without starting implementation.
 */
async fn approve_plan(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<crate::full_workflow_plan::ApprovalRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state.store.approve_workflow_plan(&key, request).map(|run| state.runner.decorate(run))
    })
    .await
    .map(Json)
}

/**
 * Saves the offline Full workflow's human decision and returns the current run detail.
 */
async fn record_b3_review(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<crate::full_workflow_plan::HumanReviewRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state.store.record_b3_review(&key, request).map(|run| state.runner.decorate(run))
    })
    .await
    .map(Json)
}

/**
 * Records manual deployment evidence for one current model-free workflow attempt.
 */
async fn confirm_deployment(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<crate::workflow_simulation::DeploymentConfirmation>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || state.runner.confirm_deployment(&key, request)).await.map(Json)
}

async fn approve_workflow_review(
    State(state): State<AppState>, Path(key): Path<String>,
    payload: Result<Json<crate::workflow_simulation::ReviewRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || state.runner.approve_workflow_review(&key, request)).await.map(Json)
}

/**
 * Cancels only a matching currently owned attempt and returns its authoritative run detail.
 */
async fn cancel(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<CancelRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || state.runner.cancel(&key, request))
        .await
        .map(Json)
}

/**
 * Captures explicit review bytes only; this route never starts an execution.
 */
async fn capture_review(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<CaptureRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .capture_review(&key, request)
            .map(|run| state.runner.decorate(run))
    })
    .await
    .map(Json)
}
/**
 * Records a hash-bound artifact review without granting implementation authority.
 */
async fn approve_review(
    State(state): State<AppState>,
    Path(key): Path<String>,
    payload: Result<Json<ApprovalRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .approve_review(&key, request)
            .map(|run| state.runner.decorate(run))
    })
    .await
    .map(Json)
}
/**
 * Returns selected immutable revision metadata and freshly checked integrity.
 */
async fn review(
    State(state): State<AppState>,
    Path((key, revision_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.review(&key, &revision_id))
        .await
        .map(Json)
}
/**
 * Pins a literal snapshot preview to the exact manifest reviewed by the user.
 */
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReviewFileQuery {
    /**
     * Exact fixed manifest file selected for preview.
     */
    path: String,
    /**
     * Digest returned for the selected immutable revision.
     */
    expected_content_hash: String,
}
/**
 * Reads one bounded snapshot file and echoes its run/attempt/revision/hash identity.
 */
async fn review_file(
    State(state): State<AppState>,
    Path((key, revision_id)): Path<(String, String)>,
    Query(query): Query<ReviewFileQuery>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state.store.review_file(
            &key,
            &revision_id,
            &query.path,
            &query.expected_content_hash,
        )
    })
    .await
    .map(Json)
}
