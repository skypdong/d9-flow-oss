//! Generated PR feedback previews and immutable workspace snapshots.

use crate::{
    api::{ApiError, AppState, invalid_json, run_storage},
    revisions::digest,
    storage::StoreError,
};
use axum::{
    Json, Router,
    extract::{Path, Query, State, rejection::JsonRejection},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

const ROOT: &str = "/api/reports/pr-feedback";
const PREVIEW: &str = "/api/reports/pr-feedback/preview";
const SNAPSHOTS: &str = "/api/reports/pr-feedback/snapshots";
const SNAPSHOT: &str = "/api/reports/pr-feedback/snapshots/{id}";
const SAMPLE: &str = include_str!("../resources/pr-feedback-sample.json");
pub(crate) const SNAPSHOT_FILE: &str = "pr-feedback-snapshots.json";

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Sprint {
    id: String,
    label: String,
    start_date: String,
    end_date: String,
}

#[derive(Deserialize)]
struct Sample {
    sprint: Sprint,
    comments: Vec<Comment>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Comment {
    id: String,
    repository: String,
    pr_number: u32,
    pr_title: String,
    theme: String,
    body: String,
    is_resolved: bool,
}

#[derive(Clone, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Filter {
    sprint_id: String,
    repository: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
struct Theme {
    name: String,
    count: usize,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    sprint: Sprint,
    filter: Filter,
    comments: Vec<Comment>,
    pull_request_count: usize,
    open_count: usize,
    themes: Vec<Theme>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Preview {
    report: Report,
    pub(crate) revision: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct SaveSnapshot {
    pub(crate) id: String,
    pub(crate) filter: Filter,
    pub(crate) revision: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Snapshot {
    pub(crate) id: String,
    pub(crate) saved_at: String,
    pub(crate) preview: Preview,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Summary {
    id: String,
    sprint_label: String,
    repository: Option<String>,
    saved_at: String,
}

#[derive(Serialize)]
struct Catalog {
    sprints: Vec<Sprint>,
    repositories: Vec<String>,
    snapshots: Vec<Summary>,
}

impl Snapshot {
    /**
     * Identifies an exact retry without re-reading the current sample or replacing the snapshot.
     */
    pub(crate) fn matches(&self, request: &SaveSnapshot) -> bool {
        self.preview.report.filter == request.filter && self.preview.revision == request.revision
    }

    /**
     * Lists saved report metadata without sending all captured comments.
     */
    pub(crate) fn summary(&self) -> Summary {
        Summary {
            id: self.id.clone(),
            sprint_label: self.preview.report.sprint.label.clone(),
            repository: self.preview.report.filter.repository.clone(),
            saved_at: self.saved_at.clone(),
        }
    }
}

/**
 * Loads only the generated records bundled with the server.
 */
fn samples() -> Result<Vec<Sample>, StoreError> {
    serde_json::from_str(SAMPLE).map_err(|_| StoreError::Unavailable)
}

/**
 * Lists repository scopes in display order across the generated reporting periods.
 */
fn repositories(samples: &[Sample]) -> BTreeSet<&str> {
    samples
        .iter()
        .flat_map(|sample| sample.comments.iter().map(|row| row.repository.as_str()))
        .collect()
}

/**
 * Captures metrics and the exact evidence used for each of them.
 */
pub(crate) fn build_preview(filter: Filter) -> Result<Preview, StoreError> {
    let samples = samples()?;
    if let Some(repository) = &filter.repository
        && !repositories(&samples).contains(repository.as_str())
    {
        return Err(StoreError::Invalid(
            "Choose an available repository.".into(),
        ));
    }
    let sample = samples
        .into_iter()
        .find(|item| item.sprint.id == filter.sprint_id)
        .ok_or_else(|| StoreError::Invalid("Choose an available sprint.".into()))?;
    let comments: Vec<_> = sample
        .comments
        .into_iter()
        .filter(|row| {
            filter
                .repository
                .as_ref()
                .is_none_or(|name| name == &row.repository)
        })
        .collect();
    let mut references = BTreeSet::new();
    let mut by_theme = BTreeMap::new();
    let mut open_count = 0;
    for row in &comments {
        references.insert((&row.repository, row.pr_number));
        *by_theme.entry(row.theme.clone()).or_insert(0) += 1;
        open_count += usize::from(!row.is_resolved);
    }
    let pull_request_count = references.len();
    let mut themes: Vec<_> = by_theme
        .into_iter()
        .map(|(name, count)| Theme { name, count })
        .collect();
    themes.sort_by(|left, right| {
        right
            .count
            .cmp(&left.count)
            .then(left.name.cmp(&right.name))
    });
    let report = Report {
        sprint: sample.sprint,
        filter,
        comments,
        pull_request_count,
        open_count,
        themes,
    };
    let bytes = serde_json::to_vec(&report).map_err(|_| StoreError::Unavailable)?;
    Ok(Preview {
        report,
        revision: digest(&bytes),
    })
}

/**
 * Mounts the report endpoints under the same local request boundary as the existing catalogs.
 */
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route(ROOT, get(catalog))
        .route(PREVIEW, get(preview))
        .route(SNAPSHOTS, post(save))
        .route(SNAPSHOT, get(open))
}

/**
 * Combines the available generated scopes with saved snapshot history.
 */
async fn catalog(State(state): State<AppState>) -> Result<Json<Catalog>, ApiError> {
    let samples = samples().map_err(ApiError)?;
    let repositories = repositories(&samples)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let sprints = samples.into_iter().map(|sample| sample.sprint).collect();
    let snapshots = run_storage(move || state.store.report_snapshot_summaries()).await?;
    Ok(Json(Catalog {
        sprints,
        repositories,
        snapshots,
    }))
}

/**
 * Returns a deterministic preview without creating a snapshot.
 */
async fn preview(Query(filter): Query<Filter>) -> Result<Json<Preview>, ApiError> {
    build_preview(filter).map(Json).map_err(ApiError)
}

/**
 * Persists a preview only after the client explicitly requests a snapshot.
 */
async fn save(
    State(state): State<AppState>,
    payload: Result<Json<SaveSnapshot>, JsonRejection>,
) -> Result<Json<Snapshot>, ApiError> {
    let Json(request) = payload.map_err(invalid_json)?;
    run_storage(move || state.store.save_report_snapshot(request))
        .await
        .map(Json)
}

/**
 * Reopens the saved evidence independently of the current repository and sprint filters.
 */
async fn open(State(state): State<AppState>, Path(id): Path<String>) -> Result<Response, ApiError> {
    match run_storage(move || state.store.report_snapshot(&id)).await {
        Ok(snapshot) => Ok(Json(snapshot).into_response()),
        Err(ApiError(StoreError::NotFound)) => Ok((
            StatusCode::NOT_FOUND,
            Json(serde_json::json!({"message": "Report snapshot not found."})),
        )
            .into_response()),
        Err(error) => Err(error),
    }
}
