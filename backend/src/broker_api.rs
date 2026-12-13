//! Authenticated bounded pull-only routes for the fixed Docker SAMPLE broker.
use crate::{
    api::{ApiError, AppState, run_storage},
    broker::{ClaimRequest, CleanupRequest, HeartbeatRequest, RegisterRequest, ResultRequest},
    storage::StoreError,
};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Request, State, rejection::JsonRejection},
    http::StatusCode,
    middleware::{self, Next},
    response::{IntoResponse, Response},
    routing::post,
};
use serde_json::{Value, json};
const MAX_BODY: usize = 1024 * 1024;
/**
 * Adds private authenticated control routes without weakening the existing local host/origin boundary.
 */
pub fn routes(state: AppState) -> Router<AppState> {
    let version = state.runner.broker().map_or(1, |b| b.version());
    let prefix = if version == 2 {
        "/api/worker-broker/v2"
    } else {
        "/api/worker-broker/v1"
    };
    Router::new()
        .route(&format!("{prefix}/register"), post(register))
        .route(&format!("{prefix}/claim"), post(claim))
        .route(&format!("{prefix}/heartbeat"), post(heartbeat))
        .route(&format!("{prefix}/result"), post(result))
        .route(&format!("{prefix}/cleanup"), post(cleanup))
        .layer(DefaultBodyLimit::max(MAX_BODY))
        .route_layer(middleware::from_fn_with_state(state, authorize))
}
/**
 * Rejects unauthorized requests before JSON extraction and never echoes malformed bearer values.
 */
async fn authorize(State(state): State<AppState>, request: Request, next: Next) -> Response {
    if !state
        .runner
        .broker()
        .is_some_and(|b| b.authorized(request.headers()))
    {
        return (
            StatusCode::UNAUTHORIZED,
            Json(json!({"message":"Broker authorization is required."})),
        )
            .into_response();
    }
    next.run(request).await
}
/**
 * Sanitizes private malformed JSON diagnostics so submitted data never appears in responses.
 */
fn payload<T>(input: Result<Json<T>, JsonRejection>) -> Result<T, ApiError> {
    input.map(|Json(value)| value).map_err(|_| {
        ApiError(StoreError::Invalid(
            "Broker JSON shape or bounded request is invalid.".into(),
        ))
    })
}

/**
 * Processes one authenticated register transaction off the asynchronous request executor.
 */
async fn register(
    State(state): State<AppState>,
    input: Result<Json<RegisterRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let request = payload(input)?;
    run_storage(move || {
        state
            .runner
            .broker()
            .ok_or(StoreError::Unavailable)?
            .register(request)
    })
    .await
    .map(Json)
}

/**
 * Processes one authenticated claim transaction off the asynchronous request executor.
 */
async fn claim(
    State(state): State<AppState>,
    input: Result<Json<ClaimRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let request = payload(input)?;
    run_storage(move || {
        state
            .runner
            .broker()
            .ok_or(StoreError::Unavailable)?
            .claim(request)
    })
    .await
    .map(Json)
}

/**
 * Processes one authenticated heartbeat transaction off the asynchronous request executor.
 */
async fn heartbeat(
    State(state): State<AppState>,
    input: Result<Json<HeartbeatRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let request = payload(input)?;
    run_storage(move || {
        state
            .runner
            .broker()
            .ok_or(StoreError::Unavailable)?
            .heartbeat(request)
    })
    .await
    .map(Json)
}

/**
 * Processes one authenticated result transaction off the asynchronous request executor.
 */
async fn result(
    State(state): State<AppState>,
    input: Result<Json<ResultRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let request = payload(input)?;
    run_storage(move || {
        state
            .runner
            .broker()
            .ok_or(StoreError::Unavailable)?
            .result(request)
    })
    .await
    .map(Json)
}

/**
 * Processes one authenticated cleanup transaction off the asynchronous request executor.
 */
async fn cleanup(
    State(state): State<AppState>,
    input: Result<Json<CleanupRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let request = payload(input)?;
    run_storage(move || {
        state
            .runner
            .broker()
            .ok_or(StoreError::Unavailable)?
            .cleanup(request)
    })
    .await
    .map(Json)
}
