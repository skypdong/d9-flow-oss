//! Local team members and ticket planning; no external writes or agent execution.
use crate::{api::{AppState, ApiError, invalid_json, run_storage}, domain::valid_id, storage::StoreError};
use axum::{Json, Router, extract::{Path, State, rejection::JsonRejection}, routing::{get, post}};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct TeamWorkspace { pub members: Vec<Member>, pub tickets: Vec<Ticket>, pub sprints: Vec<Sprint> }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Sprint { pub id: String, pub name: String, pub start_date: String, pub end_date: String, pub status: String }

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Member {
    pub id: String, pub first_name: String, pub last_name: String, pub role: String,
    pub email: String, pub github: String, pub jira_account: String, pub avatar: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct Ticket {
    pub id: String, pub key: String, pub name: String, pub description: String, pub requirements: String, pub ticket_url: String,
    pub member_id: String, pub sprint: String, pub status: String, pub completed_date: String,
    pub story_points: Option<f64>, pub dev_points: Option<f64>, pub qa_points: Option<f64>,
    pub jira_site: String, pub jira_issue_id: String, pub last_synced_at: String,
}

#[derive(Clone, Debug)]
pub(crate) struct JiraIssue { pub id: String, pub key: String, pub name: String, pub status: String, pub assignee: String }

/// Atomically applies a bounded read-only result. Missing issues are never deleted.
pub(crate) fn apply_jira(data: &mut TeamWorkspace, site: &str, issues: Vec<JiraIssue>) -> Result<(), StoreError> {
    use sha2::{Digest, Sha256};
    let now = chrono::Utc::now().to_rfc3339();
    let mut seen = std::collections::BTreeSet::new();
    for issue in issues {
        if issue.id.is_empty() || !single(&issue.id, 200) || issue.key.trim().is_empty() || !single(&issue.key, 100) || issue.name.trim().is_empty() || !single(&issue.name, 200) || !single(&issue.status, 100) || !single(&issue.assignee, 200) || !seen.insert(issue.id.clone()) {
            return Err(invalid("Jira returned invalid or duplicate ticket data. No changes were saved."));
        }
        let matches: Vec<_> = data.members.iter().filter(|m| !issue.assignee.is_empty() && m.jira_account == issue.assignee).collect();
        let member_id = if matches.len() == 1 { matches[0].id.clone() } else { String::new() };
        let existing = data.tickets.iter().position(|t| t.jira_site == site && t.jira_issue_id == issue.id);
        if data.tickets.iter().enumerate().any(|(index, t)| Some(index) != existing && !t.key.is_empty() && t.key.trim().eq_ignore_ascii_case(issue.key.trim())) {
            return Err(StoreError::Conflict("A local ticket already uses a Jira key in this sync. Resolve the duplicate before syncing; nothing was changed.".into()));
        }
        let mut ticket = existing.map(|index| data.tickets[index].clone()).unwrap_or_else(|| {
            let hash: String = Sha256::digest(format!("{site}\0{}", issue.id).as_bytes()).iter().map(|byte| format!("{byte:02x}")).collect();
            Ticket { id: format!("jira-{hash}"), ..Ticket::default() }
        });
        ticket.key = issue.key; ticket.ticket_url = format!("{site}/browse/{}", ticket.key); ticket.name = issue.name; ticket.status = issue.status; ticket.member_id = member_id;
        ticket.jira_site = site.into(); ticket.jira_issue_id = issue.id; ticket.last_synced_at = now.clone();
        if !ticket_valid(&ticket) { return Err(invalid("Jira returned invalid ticket data. No changes were saved.")); }
        if let Some(index) = existing { data.tickets[index] = ticket; } else {
            if data.tickets.len() >= 10000 { return Err(invalid("The ticket limit was reached. No changes were saved.")); }
            data.tickets.push(ticket);
        }
    }
    Ok(())
}

fn field(value: &str, limit: usize) -> bool { value.chars().count() <= limit && !value.chars().any(|c| c.is_control() && c != '\n' && c != '\t') }
fn single(value: &str, limit: usize) -> bool { value.chars().count() <= limit && !value.chars().any(char::is_control) }
fn avatar_valid(value: &str) -> bool {
    if let Some(encoded) = value.strip_prefix("data:image/jpeg;base64,") {
        return encoded.starts_with("/9j/") && encoded.len() <= 180_000 && encoded.len() % 4 == 0
            && encoded.bytes().all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='));
    }
    single(value, 8)
}
fn member_valid(m: &Member) -> bool {
    valid_id(&m.id) && !m.first_name.trim().is_empty() && single(&m.first_name, 100) && single(&m.last_name, 100)
        && single(&m.role, 120) && single(&m.email, 254) && single(&m.github, 100) && single(&m.jira_account, 200) && avatar_valid(&m.avatar)
}
fn ticket_valid(t: &Ticket) -> bool {
    valid_id(&t.id) && !t.name.trim().is_empty() && single(&t.name, 200) && single(&t.key, 100)
        && field(&t.description, 4000) && field(&t.requirements, 8000) && (t.ticket_url.is_empty() || crate::atlassian_mcp::issue_url(&t.ticket_url).is_ok()) && single(&t.sprint, 120) && single(&t.status, 100) && single(&t.jira_site, 256) && single(&t.jira_issue_id, 200) && single(&t.last_synced_at, 64)
        && (t.completed_date.is_empty() || chrono::NaiveDate::parse_from_str(&t.completed_date, "%Y-%m-%d").is_ok())
        && [t.story_points, t.dev_points, t.qa_points].into_iter().flatten().all(|v| v.is_finite() && (0.0..=10000.0).contains(&v))
}
fn invalid(message: &str) -> StoreError { StoreError::Invalid(message.into()) }

pub(crate) fn routes() -> Router<AppState> {
    Router::new().route("/api/team-workspace", get(list))
        .route("/api/team/members", post(create_member))
        .route("/api/team/members/{id}", axum::routing::put(update_member).delete(delete_member))
        .route("/api/tickets", post(create_ticket))
        .route("/api/tickets/{id}", axum::routing::put(update_ticket).delete(delete_ticket))
        .route("/api/sprints", post(create_sprint))
        .route("/api/sprints/{id}", axum::routing::put(update_sprint).delete(delete_sprint))
}
fn valid_sprint(sprint: &Sprint) -> bool {
    let date = |value: &str| chrono::NaiveDate::parse_from_str(value, "%Y-%m-%d").ok().filter(|parsed| parsed.to_string() == value);
    valid_id(&sprint.id) && !sprint.name.trim().is_empty() && sprint.name == sprint.name.trim() && single(&sprint.name, 120)
        && matches!((date(&sprint.start_date), date(&sprint.end_date)), (Some(start), Some(end)) if start <= end)
        && matches!(sprint.status.as_str(), "Planned" | "Active" | "Completed" | "Cancelled")
}
fn save_sprint(data: &mut TeamWorkspace, sprint: Sprint, id: Option<String>) -> Result<(), StoreError> {
    if !valid_sprint(&sprint) { return Err(invalid("Enter a sprint name, valid dates in order, and a status.")); }
    if data.sprints.iter().any(|item| item.id != sprint.id && item.name.eq_ignore_ascii_case(&sprint.name)) { return Err(StoreError::Conflict("A sprint with that name already exists.".into())); }
    if let Some(id) = id {
        if id != sprint.id { return Err(invalid("The sprint identity cannot change.")); }
        let index = data.sprints.iter().position(|item| item.id == id).ok_or(StoreError::NotFound)?;
        let previous = data.sprints[index].name.clone();
        for ticket in &mut data.tickets { if ticket.sprint.eq_ignore_ascii_case(&previous) { ticket.sprint.clone_from(&sprint.name); } }
        data.sprints[index] = sprint;
    } else {
        if data.sprints.len() >= 1000 || data.sprints.iter().any(|item| item.id == sprint.id) { return Err(StoreError::Conflict("The sprint already exists or the sprint limit was reached.".into())); }
        data.sprints.push(sprint);
    }
    Ok(())
}
async fn create_sprint(State(app): State<AppState>, payload: Result<Json<Sprint>, JsonRejection>) -> Result<Json<TeamWorkspace>, ApiError> {
    let Json(sprint) = payload.map_err(invalid_json)?;
    run_storage(move || app.store.edit_team(|data| save_sprint(data, sprint, None))).await.map(Json)
}
async fn update_sprint(State(app): State<AppState>, Path(id): Path<String>, payload: Result<Json<Sprint>, JsonRejection>) -> Result<Json<TeamWorkspace>, ApiError> {
    let Json(sprint) = payload.map_err(invalid_json)?;
    run_storage(move || app.store.edit_team(|data| save_sprint(data, sprint, Some(id)))).await.map(Json)
}
async fn delete_sprint(State(app): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    run_storage(move || app.store.edit_team(|data| {
        let sprint = data.sprints.iter().find(|item| item.id == id).ok_or(StoreError::NotFound)?;
        if data.tickets.iter().any(|ticket| ticket.sprint.eq_ignore_ascii_case(&sprint.name)) { return Err(StoreError::Conflict("Remove this sprint from its tickets before deleting it.".into())); }
        data.sprints.retain(|item| item.id != id); Ok(())
    }).map(|_| json!({"deleted":true}))).await.map(Json)
}
async fn list(State(app): State<AppState>) -> Result<Json<TeamWorkspace>, ApiError> {
    run_storage(move || app.store.team_workspace()).await.map(Json)
}
async fn create_member(State(app): State<AppState>, payload: Result<Json<Member>, JsonRejection>) -> Result<Json<TeamWorkspace>, ApiError> {
    let Json(member) = payload.map_err(invalid_json)?;
    run_storage(move || app.store.edit_team(|data| {
        if !member_valid(&member) { return Err(invalid("Enter a first name and valid member details.")); }
        if data.members.len() >= 1000 || data.members.iter().any(|m| m.id == member.id) { return Err(StoreError::Conflict("The member already exists or the member limit was reached.".into())); }
        data.members.push(member); Ok(())
    })).await.map(Json)
}
async fn update_member(State(app): State<AppState>, Path(id): Path<String>, payload: Result<Json<Member>, JsonRejection>) -> Result<Json<TeamWorkspace>, ApiError> {
    let Json(member) = payload.map_err(invalid_json)?;
    run_storage(move || app.store.edit_team(|data| {
        if id != member.id || !member_valid(&member) { return Err(invalid("Enter valid member details.")); }
        *data.members.iter_mut().find(|m| m.id == id).ok_or(StoreError::NotFound)? = member; Ok(())
    })).await.map(Json)
}
async fn delete_member(State(app): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    run_storage(move || app.store.edit_team(|data| {
        if data.tickets.iter().any(|t| t.member_id == id) { return Err(StoreError::Conflict("Reassign this member's tickets before removing them.".into())); }
        let before = data.members.len(); data.members.retain(|m| m.id != id);
        if data.members.len() == before { return Err(StoreError::NotFound); } Ok(())
    }).map(|_| json!({"deleted":true}))).await.map(Json)
}
fn save_ticket(data: &mut TeamWorkspace, ticket: Ticket, update: Option<String>) -> Result<(), StoreError> {
    if !ticket_valid(&ticket) || (!ticket.member_id.is_empty() && !data.members.iter().any(|m| m.id == ticket.member_id)) { return Err(invalid("Enter valid ticket details and select an existing member.")); }
    if !ticket.key.trim().is_empty() && data.tickets.iter().any(|t| t.id != ticket.id && t.key.trim().eq_ignore_ascii_case(ticket.key.trim())) { return Err(StoreError::Conflict("A ticket with this key already exists.".into())); }
    if let Some(id) = update {
        if id != ticket.id { return Err(invalid("The ticket identity cannot change.")); }
        let old = data.tickets.iter_mut().find(|t| t.id == id).ok_or(StoreError::NotFound)?;
        if old.jira_site != ticket.jira_site || old.jira_issue_id != ticket.jira_issue_id || old.last_synced_at != ticket.last_synced_at { return Err(invalid("Jira sync identity cannot be edited.")); }
        *old = ticket;
    } else {
        if !ticket.jira_site.is_empty() || !ticket.jira_issue_id.is_empty() || !ticket.last_synced_at.is_empty() { return Err(invalid("Jira sync identity is assigned by the server.")); }
        if data.tickets.len() >= 10000 || data.tickets.iter().any(|t| t.id == ticket.id) { return Err(StoreError::Conflict("The ticket already exists or the ticket limit was reached.".into())); }
        data.tickets.push(ticket);
    }
    Ok(())
}
async fn create_ticket(State(app): State<AppState>, payload: Result<Json<Ticket>, JsonRejection>) -> Result<Json<TeamWorkspace>, ApiError> {
    let Json(ticket) = payload.map_err(invalid_json)?;
    run_storage(move || app.store.edit_team(|data| save_ticket(data, ticket, None))).await.map(Json)
}
async fn update_ticket(State(app): State<AppState>, Path(id): Path<String>, payload: Result<Json<Ticket>, JsonRejection>) -> Result<Json<TeamWorkspace>, ApiError> {
    let Json(ticket) = payload.map_err(invalid_json)?;
    run_storage(move || app.store.edit_team(|data| save_ticket(data, ticket, Some(id)))).await.map(Json)
}
async fn delete_ticket(State(app): State<AppState>, Path(id): Path<String>) -> Result<Json<Value>, ApiError> {
    run_storage(move || app.store.edit_team(|data| { let before = data.tickets.len(); data.tickets.retain(|t| t.id != id); if before == data.tickets.len() { return Err(StoreError::NotFound); } Ok(()) }).map(|_| json!({"deleted":true}))).await.map(Json)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejected_jira_batch_does_not_commit_earlier_items() {
        let dir = tempfile::tempdir().unwrap();
        let store = crate::storage::Store::open(dir.path()).unwrap();
        store.edit_team(|data| { data.tickets.push(Ticket { id: "manual".into(), key: "QA-2".into(), name: "Existing".into(), ..Ticket::default() }); Ok(()) }).unwrap();
        let issue = |id: &str, key: &str| JiraIssue { id: id.into(), key: key.into(), name: "Imported".into(), status: "Open".into(), assignee: String::new() };
        assert!(store.edit_team(|data| apply_jira(data, "https://fixture.atlassian.net", vec![issue("1", "QA-1"), issue("2", "QA-2")])).is_err());
        let saved = store.team_workspace().unwrap();
        assert_eq!(saved.tickets.len(), 1);
        assert_eq!(saved.tickets[0].name, "Existing");
    }
}
