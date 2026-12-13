//! HTTP adapters for agent configuration and the explicitly shared repository catalog.

use crate::{
    agents::AgentConfiguration,
    api::{ApiError, AppState, invalid_json, run_storage},
    repositories::{
        RepositoryDependencyRequest, RepositoryIndexRequest, RepositoryRequest, WindowsRepositoryRequest,
    },
};
use axum::{
    Json, Router,
    extract::{Path, State, rejection::JsonRejection},
    routing::{get, post, put},
};
use serde::Deserialize;
use serde_json::{Value, json};

/**
 * Adds catalog routes under the same request-origin middleware as workflow APIs.
 */
pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/agents/catalog", get(agent_profiles))
        .route("/api/skills", get(list_skills).post(create_skill))
        .route("/api/skills/{id}", put(update_skill).delete(delete_skill))
        .route(
            "/api/agents/configurations",
            get(agent_configurations).post(save_agent),
        )
        .route("/api/agents/configurations/{id}", put(update_agent))
        .route(
            "/api/agents/catalog/{id}",
            axum::routing::delete(delete_agent),
        )
        .route("/api/agents/settings", get(model_settings))
        .route(
            "/api/repositories",
            get(list_repositories).post(save_repository),
        )
        .route(
            "/api/repositories/{id}",
            put(update_repository).delete(delete_repository),
        )
        .route("/api/repositories/windows", post(save_windows_repository))
        .route("/api/repositories/windows/{id}", put(update_windows_repository))
        .route("/api/repositories/{id}/index", get(repository_index).put(save_repository_index))
        .route(
            "/api/repositories/{id}/dependencies/{dependency_id}",
            put(save_repository_dependency).delete(delete_repository_dependency),
        )
        .route("/api/repositories/browse", post(browse))
        .route("/api/repositories/selection", put(select_repository))
}

async fn list_skills(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.skills().map(|items| json!(items))).await.map(Json)
}
async fn create_skill(State(state): State<AppState>, payload: Result<Json<crate::skills::Skill>, JsonRejection>) -> Result<Json<Value>, ApiError> {
    let Json(skill) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save_skill(skill, None).map(|item| json!(item))).await.map(Json)
}
async fn update_skill(State(state): State<AppState>, Path(id): Path<String>, payload: Result<Json<crate::skills::Skill>, JsonRejection>) -> Result<Json<Value>, ApiError> {
    let Json(skill) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save_skill(skill, Some(&id)).map(|item| json!(item))).await.map(Json)
}
async fn delete_skill(State(state): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.delete_skill(&id).map(|_| json!({"deleted":true}))).await.map(Json)
}

/**
 * Reads instructions and execution choices from one consistent catalog snapshot.
 */
async fn agent_configurations(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.agents().map(|items| json!(items)))
        .await
        .map(Json)
}

/**
 * Retains the legacy profile-only listing route for workflow consumers.
 */
async fn agent_profiles(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state
            .store
            .agents()
            .map(|items| json!(items.into_iter().map(|item| item.agent).collect::<Vec<_>>()))
    })
    .await
    .map(Json)
}

/**
 * Supplies only advertised capability metadata, never local account configuration.
 */
async fn model_settings(State(state): State<AppState>) -> Json<Value> {
    Json(
        json!({"models":state.store.models(),"catalogMessage":"Bundled Codex model snapshot; account availability may differ. Other providers are saved as preferences but cannot run until an isolated provider runner is verified.","doNotCommitOrPush":true}),
    )
}

/**
 * Creates a whole agent configuration after shared model and field validation.
 */
async fn save_agent(
    State(state): State<AppState>,
    payload: Result<Json<AgentConfiguration>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        if value.connection_id.as_ref().is_some_and(|id| !state.prompt_ai.agent_connection_matches(id, value.provider)) {
            return Err(crate::storage::StoreError::Invalid("Choose an enabled provider connection that matches the agent provider.".into()));
        }
        state
            .store
            .save_agent(value, None)
            .map(|value| json!(value))
    })
    .await
    .map(Json)
}

/**
 * Updates instructions and execution choices without permitting an identity change.
 */
async fn update_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<AgentConfiguration>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        if let Some(connection_id) = &value.connection_id {
            let unchanged = state.store.agents()?.iter().any(|old| old.agent.id == id && old.connection_id.as_ref() == Some(connection_id) && old.provider == value.provider);
            if !unchanged && !state.prompt_ai.agent_connection_matches(connection_id, value.provider) {
                return Err(crate::storage::StoreError::Invalid("Choose an enabled provider connection that matches the agent provider.".into()));
            }
        }
        state
            .store
            .save_agent(value, Some(&id))
            .map(|value| json!(value))
    })
    .await
    .map(Json)
}

/**
 * Removes only unreferenced custom agents; built-in pipeline roles remain editable.
 */
async fn delete_agent(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state.store.delete_agent(&id)?;
        Ok(json!({"agentId":id,"deleted":true}))
    })
    .await
    .map(Json)
}

/**
 * Reads saved repository metadata and whether each path remains accessible.
 */
async fn list_repositories(State(state): State<AppState>) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.repositories())
        .await
        .map(Json)
}

/**
 * Registers a directory inside the configured share.
 */
async fn save_repository(
    State(state): State<AppState>,
    payload: Result<Json<RepositoryRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .save_repository(value, None)
            .map(|value| json!(value))
    })
    .await
    .map(Json)
}

/**
 * Changes a saved directory without changing the repository identity.
 */
async fn update_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<RepositoryRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .save_repository(value, Some(&id))
            .map(|value| json!(value))
    })
    .await
    .map(Json)
}

/**
 * Registers metadata generated by the Windows helper.
 */
async fn save_windows_repository(
    State(state): State<AppState>,
    payload: Result<Json<WindowsRepositoryRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save_windows_repository(value, None).map(|item| json!(item)))
        .await
        .map(Json)
}

/**
 * Updates a Windows folder without changing its catalog identity.
 */
async fn update_windows_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<WindowsRepositoryRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save_windows_repository(value, Some(&id)).map(|item| json!(item)))
        .await
        .map(Json)
}

/**
 * Returns only the saved file inventory for this catalog entry.
 */
async fn repository_index(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || state.store.repository_index(&id).map(|index| json!(index)))
        .await
        .map(Json)
}

/**
 * Atomically replaces the inventory after checking the captured entry revision.
 */
async fn save_repository_index(
    State(state): State<AppState>,
    Path(id): Path<String>,
    payload: Result<Json<RepositoryIndexRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save_repository_index(&id, value).map(|index| json!(index)))
        .await
        .map(Json)
}

/**
 * Updates one directed repository link using the shared catalog origin guard.
 */
async fn save_repository_dependency(
    State(state): State<AppState>,
    Path((id, dependency_id)): Path<(String, String)>,
    payload: Result<Json<RepositoryDependencyRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state.store.save_repository_dependency(&id, &dependency_id, value).map(|link| json!(link))
    })
    .await
    .map(Json)
}

/**
 * Removes the directed repository link identified by the two catalog IDs.
 */
async fn delete_repository_dependency(
    State(state): State<AppState>,
    Path((id, dependency_id)): Path<(String, String)>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state.store.delete_repository_dependency(&id, &dependency_id)?;
        Ok(json!({"deleted":true}))
    })
    .await
    .map(Json)
}

/**
 * Removes metadata and its default selection while leaving the directory intact.
 */
async fn delete_repository(
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<Value>, ApiError> {
    run_storage(move || {
        state.store.delete_repository(&id)?;
        Ok(json!({"repositoryId":id,"deleted":true}))
    })
    .await
    .map(Json)
}

/**
 * Carries an optional directory-picker location within the configured root.
 */
#[derive(Default, Deserialize)]
#[serde(default)]
struct BrowseRequest {
    path: String,
}

/**
 * Lists bounded directory metadata without exposing arbitrary filesystem locations.
 */
async fn browse(
    State(state): State<AppState>,
    payload: Result<Json<BrowseRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state
            .store
            .browse_repositories(&value.path)
            .map(|value| json!(value))
    })
    .await
    .map(Json)
}

/**
 * Selects the saved repository used as the default for a later run.
 */
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct SelectionRequest {
    repository_id: String,
}

/**
 * Persists selection without launching agents or accessing repository file contents.
 */
async fn select_repository(
    State(state): State<AppState>,
    payload: Result<Json<SelectionRequest>, JsonRejection>,
) -> Result<Json<Value>, ApiError> {
    let Json(value) = payload.map_err(invalid_json)?;
    run_storage(move || {
        state.store.select_repository(&value.repository_id)?;
        Ok(json!({"repositoryId":value.repository_id}))
    })
    .await
    .map(Json)
}
