//! HTTP adapters retaining the existing workflow route and response field names.

use crate::{
    config::Config,
    domain::Workflow,
    storage::{Store, StoreError},
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, Request, State, rejection::JsonRejection},
    http::{StatusCode, header},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::get,
};
use serde_json::{Value, json};
use std::sync::Arc;

const WORKFLOWS_ROUTE: &str = "/api/agents/workflows";
const WORKFLOW_ROUTE: &str = "/api/agents/workflows/{id}";
const MAX_REQUEST_BYTES: usize = 4 * 1024 * 1024;

/**

* State copied into handlers while the catalog and process lock stay shared.

*/
#[derive(Clone)]
pub struct AppState {
    /**
     * Validated local host and storage configuration.
     */
    pub config: Config,
    /**
     * Catalog shared by all HTTP requests.
     */
    pub store: Arc<Store>,
    /**
     * Owns only explicitly configured simulation workers.
     */
    pub runner: Arc<crate::runner::RunnerSupervisor>,
    /**
     * Owns the requesting browser’s in-memory Atlassian OAuth session.
     */
    pub(crate) atlassian: Arc<crate::atlassian_reports::AtlassianReports>,
    pub(crate) prompt_ai: Arc<crate::prompt_ai::PromptAi>,
}

impl AppState {
    /**
     * Constructs an application with execution disabled unless a trusted startup caller opts in.
     */
    pub fn new(config: Config, store: Arc<Store>) -> Self {
        let runner = crate::runner::RunnerSupervisor::disabled(store.clone());
        Self {
            config,
            store,
            runner,
            atlassian: Arc::new(crate::atlassian_reports::AtlassianReports::new()),
            prompt_ai: Arc::new(crate::prompt_ai::PromptAi::new()),
        }
    }
    /**
     * Installs a startup-owned native supervisor or deterministic integration-test fixture.
     */
    pub fn with_runner(mut self, runner: Arc<crate::runner::RunnerSupervisor>) -> Self {
        self.store.set_workflow_simulation_configured(runner.workflow_simulation_configured());
        self.runner = runner;
        self
    }
}

/**

* Builds an HTTP application without binding sockets, enabling boundary tests.

*/
pub fn router(state: AppState) -> Router {
    Router::new()
        .merge(crate::catalog_api::routes())
        .merge(crate::team::routes())
        .merge(crate::run_api::routes())
        .merge(crate::reports::routes())
        .merge(crate::atlassian_reports::routes())
        .merge(crate::prompt_ai::routes())
        .merge(crate::broker_api::routes(state.clone()))
        .route("/api/health", get(health))
        .route(WORKFLOWS_ROUTE, get(list).post(create))
        .route(WORKFLOW_ROUTE, get(find).put(update).delete(remove))
        .layer(DefaultBodyLimit::max(MAX_REQUEST_BYTES))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            local_requests,
        ))
        .with_state(state)
}

/**

* Rejects foreign hosts and origins before reading or mutating local workflow data.

*/
async fn local_requests(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let valid_host = request
        .headers()
        .get(header::HOST)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|host| state.config.allows_host(host));
    let valid_origin = match request.headers().get(header::ORIGIN) {
        Some(value) => value
            .to_str()
            .is_ok_and(|origin| state.config.allows_origin(origin)),
        None => true,
    };
    if !valid_host || !valid_origin {
        return (
            StatusCode::FORBIDDEN,
            Json(json!({"message": "Only configured local requests are allowed."})),
        )
            .into_response();
    }
    next.run(request).await
}

/**

* Reports API readiness without claiming agent execution has migrated.

*/
async fn health() -> Json<Value> {
    Json(json!({"status": "ok", "service": "d9 Flow", "milestone": "run-management"}))
}

/**

* Lists persistent workflow definitions for the searchable library.

*/
async fn list(State(state): State<AppState>) -> Result<Json<Vec<Workflow>>, ApiError> {
    run_storage(move || state.store.list()).await.map(Json)
}

/**

* Loads one workflow for editing with its original identity and metadata.

*/
async fn find(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Workflow>, ApiError> {
    run_storage(move || state.store.get(&id)).await.map(Json)
}

/**

* Saves a new graph after the JSON boundary and domain validations succeed.

*/
async fn create(
    State(state): State<AppState>,
    payload: Result<Json<Workflow>, JsonRejection>,
) -> Result<Json<Workflow>, ApiError> {
    let Json(workflow) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save(workflow, None))
        .await
        .map(Json)
}

/**

* Replaces the named graph while preserving its creation timestamp.

*/
async fn update(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<Workflow>, JsonRejection>,
) -> Result<Json<Workflow>, ApiError> {
    let Json(workflow) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save(workflow, Some(&id)))
        .await
        .map(Json)
}

/**

* Deletes only the requested workflow definition.

*/
async fn remove(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state.store.delete(&id)?;
        Ok(json!({"workflowId": id, "deleted": true}))
    })
    .await
    .map(Json)
}

/**

* Keeps filesystem operations and catalog serialization off asynchronous I/O workers.

*/
pub(crate) async fn run_storage<T: Send + 'static>(
    operation: impl FnOnce() -> Result<T, StoreError> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::task::spawn_blocking(operation)
        .await
        .map_err(|_| ApiError(StoreError::Unavailable))?
        .map_err(ApiError)
}

/**

* Gives malformed JSON the same user-readable error shape as domain validation.

*/
pub(crate) fn invalid_json(error: JsonRejection) -> ApiError {
    ApiError(StoreError::Invalid(format!(
        "Invalid request JSON: {}",
        error.body_text()
    )))
}

/**

* Translates expected failures without leaking catalog paths to the browser.

*/
pub struct ApiError(pub(crate) StoreError);

impl IntoResponse for ApiError {
    /**
     * Converts one storage or validation failure to the existing message contract.
     */
    fn into_response(self) -> Response {
        let (status, message) = match self.0 {
            StoreError::Invalid(message) => (StatusCode::BAD_REQUEST, message),
            StoreError::Conflict(message) => (StatusCode::CONFLICT, message),
            StoreError::Unsupported(message) => (StatusCode::NOT_IMPLEMENTED, message),
            StoreError::NotFound => (StatusCode::NOT_FOUND, "Workflow not found.".into()),
            StoreError::Unavailable => (
                StatusCode::SERVICE_UNAVAILABLE,
                "Workflow storage is unavailable. Your changes were not saved.".into(),
            ),
        };
        (status, Json(json!({"message": message}))).into_response()
    }
}
