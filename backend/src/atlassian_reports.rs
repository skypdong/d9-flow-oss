//! Browser-scoped OAuth and link checks for Jira Reports.

use crate::{api::AppState, atlassian_mcp as mcp};
use axum::{
    Json, Router,
    extract::{Query, State, rejection::QueryRejection},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::{
    sync::{Semaphore, SemaphorePermit},
    time::timeout,
};

const BASE: &str = "/api/reports/jira";
const CALLBACK: &str = "/api/reports/jira/oauth/callback";
const COOKIE: &str = "d9_jira_session";
const PENDING_LIFETIME: Duration = Duration::from_secs(300);
const SESSION_LIFETIME: Duration = Duration::from_secs(3600);
const REMOTE_BUDGET: Duration = Duration::from_secs(25);
const MAX_SESSIONS: usize = 8;

pub(crate) struct AtlassianReports {
    transport: mcp::Transport,
    sessions: Mutex<HashMap<String, Session>>,
    requests: Semaphore,
}
struct Session {
    expires: Instant,
    value: SessionValue,
}
enum SessionValue {
    Pending {
        state: String,
        authorization: mcp::Authorization,
    },
    Authorized(mcp::Authorized),
}

#[derive(Deserialize)]
struct OAuthReturn {
    code: Option<String>,
    state: Option<String>,
}
#[derive(Deserialize)]
struct VerifyReport {
    url: String,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SyncTickets { site: String, project: String }
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewTicket { url: String }

impl AtlassianReports {
    /**
     * Starts with no credentials and permits one bounded Atlassian operation at a time.
     */
    pub(crate) fn new() -> Self {
        Self {
            transport: mcp::transport(),
            sessions: Mutex::new(HashMap::new()),
            requests: Semaphore::new(1),
        }
    }

    /**
     * Loads the in-memory session map and drops expired entries.
     */
    fn sessions(
        &self,
    ) -> Result<std::sync::MutexGuard<'_, HashMap<String, Session>>, ReportFailure> {
        let mut sessions = self
            .sessions
            .lock()
            .map_err(|_| mcp::Failure::Unavailable)?;
        sessions.retain(|_, session| session.expires > Instant::now());
        Ok(sessions)
    }

    /**
     * Acquires the request slot without queueing browser requests behind provider timeouts.
     */
    fn slot(&self) -> Result<SemaphorePermit<'_>, ReportFailure> {
        self.requests.try_acquire().map_err(|_| {
            ReportFailure(
                StatusCode::TOO_MANY_REQUESTS,
                "An Atlassian request is already in progress.",
            )
        })
    }
}

/**
 * Keeps the Jira integration independent from workers and the workspace catalog.
 */
pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route(
            &format!("{BASE}/connection"),
            get(connection).delete(disconnect),
        )
        .route(&format!("{BASE}/oauth/start"), post(start))
        .route(CALLBACK, get(callback))
        .route(&format!("{BASE}/dashboard"), post(check_report))
        .route(&format!("{BASE}/tickets/sync"), post(sync_tickets))
        .route(&format!("{BASE}/tickets/preview"), post(preview_ticket))
}

/// Returns Jira fields for user review without changing a ticket or starting an agent.
async fn preview_ticket(State(app): State<AppState>, headers: HeaderMap, payload: Json<PreviewTicket>) -> Result<Response, ReportFailure> {
    browser_origin(&app, &headers)?;
    let session = session_cookie(&headers).ok_or(mcp::Failure::Authorization)?;
    let _slot = app.atlassian.slot()?;
    let token = {
        let sessions = app.atlassian.sessions()?;
        match sessions.get(session).map(|entry| &entry.value) {
            Some(SessionValue::Authorized(authorized)) => authorized.token.clone(),
            _ => return Err(mcp::Failure::Authorization.into()),
        }
    };
    let result = timeout(REMOTE_BUDGET, mcp::read_ticket(&app.atlassian.transport, &token, &payload.url)).await.map_err(|_| mcp::Failure::Unavailable)?;
    match result {
        Ok(preview) => Ok(private_json(json!(preview))),
        Err(mcp::Failure::Authorization) => { app.atlassian.sessions()?.remove(session); Err(ReportFailure(StatusCode::UNAUTHORIZED, "Your Atlassian connection expired. Reconnect in Tools → Jira Reports.")) },
        Err(mcp::Failure::InvalidLink) => Err(ReportFailure(StatusCode::BAD_REQUEST, "Enter a Jira Cloud ticket URL, such as https://your-team.atlassian.net/browse/KEY-123.")),
        Err(mcp::Failure::Unsupported) => Err(ReportFailure(StatusCode::SERVICE_UNAVAILABLE, "This Atlassian connection does not offer the required read-only ticket lookup.")),
        Err(failure) => Err(failure.into()),
    }
}

/// Imports a complete bounded project result into local storage without writing to Jira.
async fn sync_tickets(State(app): State<AppState>, headers: HeaderMap, payload: Json<SyncTickets>) -> Result<Response, ReportFailure> {
    browser_origin(&app, &headers)?;
    let session = session_cookie(&headers).ok_or(mcp::Failure::Authorization)?;
    let _slot = app.atlassian.slot()?;
    let token = {
        let sessions = app.atlassian.sessions()?;
        match sessions.get(session).map(|entry| &entry.value) {
            Some(SessionValue::Authorized(authorized)) => authorized.token.clone(),
            _ => return Err(mcp::Failure::Authorization.into()),
        }
    };
    let result = timeout(REMOTE_BUDGET, mcp::read_project_issues(&app.atlassian.transport, &token, &payload.site, &payload.project))
        .await.map_err(|_| mcp::Failure::Unavailable)?;
    let (site, issues) = match result {
        Ok(value) => value,
        Err(mcp::Failure::Authorization) => {
            app.atlassian.sessions()?.remove(session);
            return Err(ReportFailure(StatusCode::UNAUTHORIZED, "Your Atlassian connection expired. Reconnect in Tools → Jira Reports."));
        }
        Err(mcp::Failure::Unsupported) => return Err(ReportFailure(StatusCode::SERVICE_UNAVAILABLE, "This Atlassian connection does not offer the required read-only Jira search.")),
        Err(mcp::Failure::InvalidLink) => return Err(ReportFailure(StatusCode::BAD_REQUEST, "Enter a valid Jira Cloud site and project key.")),
        Err(failure) => return Err(failure.into()),
    };
    let count = issues.len();
    let store = app.store.clone();
    tokio::task::spawn_blocking(move || store.edit_team(|data| crate::team::apply_jira(data, &site, issues))).await
        .map_err(|_| ReportFailure(StatusCode::SERVICE_UNAVAILABLE, "Local ticket storage is unavailable."))?
        .map_err(|failure| match failure {
            crate::storage::StoreError::Conflict(_) => ReportFailure(StatusCode::CONFLICT, "A local ticket uses the same Jira key. Resolve the duplicate before syncing; no changes were saved."),
            _ => ReportFailure(StatusCode::BAD_REQUEST, "Jira data could not be saved; no tickets were changed."),
        })?;
    Ok(private_json(json!({"imported":count})))
}

/**
 * Returns only connection state for the requesting browser.
 */
async fn connection(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ReportFailure> {
    let connected = session_cookie(&headers).is_some_and(|id| {
        app.atlassian.sessions().is_ok_and(|sessions| {
            sessions
                .get(id)
                .is_some_and(|session| matches!(session.value, SessionValue::Authorized(_)))
        })
    });
    Ok(private_json(json!({ "connected":connected })))
}

/**
 * Starts OAuth only from a same-origin browser action.
 */
async fn start(State(app): State<AppState>, headers: HeaderMap) -> Result<Response, ReportFailure> {
    let origin = browser_origin(&app, &headers)?;
    let _slot = app.atlassian.slot()?;
    let old_session = session_cookie(&headers);
    {
        let sessions = app.atlassian.sessions()?;
        if sessions.len() >= MAX_SESSIONS
            && !old_session.is_some_and(|id| sessions.contains_key(id))
        {
            return Err(ReportFailure(
                StatusCode::TOO_MANY_REQUESTS,
                "There are too many pending Atlassian connections. Try again later.",
            ));
        }
    }
    let session = mcp::nonce()?;
    let oauth_state = mcp::nonce()?;
    let redirect = format!("{origin}{CALLBACK}");
    let (authorization, authorization_url) = timeout(
        REMOTE_BUDGET,
        mcp::begin(&app.atlassian.transport, &redirect, &oauth_state),
    )
    .await
    .map_err(|_| mcp::Failure::Unavailable)??;
    let mut sessions = app.atlassian.sessions()?;
    if let Some(id) = old_session {
        sessions.remove(id);
    }
    sessions.insert(
        session.clone(),
        Session {
            expires: Instant::now() + PENDING_LIFETIME,
            value: SessionValue::Pending {
                state: oauth_state,
                authorization,
            },
        },
    );
    Ok(with_cookie(
        private_json(json!({"authorizationUrl":authorization_url})),
        &session,
    ))
}

/**
 * Consumes a callback once and navigates to a clean URL carrying only the connection result.
 */
async fn callback(
    State(app): State<AppState>,
    headers: HeaderMap,
    query: Result<Query<OAuthReturn>, QueryRejection>,
) -> Response {
    let result = match query {
        Ok(Query(query)) => redeem(&app, &headers, query).await,
        Err(_) => Err(mcp::Failure::Authorization.into()),
    };
    let location = match result {
        Ok(_) => "/?jiraConnection=ready",
        Err(_) => "/?jiraConnection=failed",
    };
    let mut response = Redirect::to(location).into_response();
    no_cache(response.headers_mut());
    match result {
        Ok(id) => with_cookie(response, &id),
        Err(_) => response,
    }
}

/**
 * Checks the bound browser state before exchanging a code, then rotates the session identifier.
 */
async fn redeem(
    app: &AppState,
    headers: &HeaderMap,
    query: OAuthReturn,
) -> Result<String, ReportFailure> {
    let session = session_cookie(headers).ok_or(mcp::Failure::Authorization)?;
    let supplied_state = query
        .state
        .as_deref()
        .filter(|value| valid_handle(value))
        .ok_or(mcp::Failure::Authorization)?;
    let _slot = app.atlassian.slot()?;
    let authorization = {
        let mut sessions = app.atlassian.sessions()?;
        let entry = sessions.get(session).ok_or(mcp::Failure::Authorization)?;
        if !matches!(&entry.value, SessionValue::Pending { state, .. }
            if bool::from(state.as_bytes().ct_eq(supplied_state.as_bytes())))
        {
            return Err(mcp::Failure::Authorization.into());
        }
        let Some(Session {
            value: SessionValue::Pending { authorization, .. },
            ..
        }) = sessions.remove(session)
        else {
            return Err(mcp::Failure::Authorization.into());
        };
        authorization
    };
    let code = query
        .code
        .as_deref()
        .filter(|value| {
            !value.is_empty()
                && value.len() <= 8192
                && value.bytes().all(|byte| byte.is_ascii_graphic())
        })
        .ok_or(mcp::Failure::Authorization)?;
    let authorized = timeout(
        REMOTE_BUDGET,
        mcp::finish(&app.atlassian.transport, authorization, code),
    )
    .await
    .map_err(|_| mcp::Failure::Unavailable)??;
    let id = mcp::nonce()?;
    let lifetime = SESSION_LIFETIME.min(Duration::from_secs(authorized.expires_in));
    app.atlassian.sessions()?.insert(
        id.clone(),
        Session {
            expires: Instant::now() + lifetime,
            value: SessionValue::Authorized(authorized),
        },
    );
    Ok(id)
}

/**
 * Removes the browser session without logging out of Jira or affecting other browsers.
 */
async fn disconnect(
    State(app): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, ReportFailure> {
    browser_origin(&app, &headers)?;
    let _slot = app.atlassian.slot()?;
    if let Some(id) = session_cookie(&headers) {
        app.atlassian.sessions()?.remove(id);
    }
    Ok(with_cookie(private_json(json!({"connected":false})), ""))
}

/**
 * Resolves a dashboard or project Reports link through the authorized read-only MCP session.
 */
async fn check_report(
    State(app): State<AppState>,
    headers: HeaderMap,
    payload: Json<VerifyReport>,
) -> Result<Response, ReportFailure> {
    browser_origin(&app, &headers)?;
    let link = mcp::report_link(&payload.url)?;
    let session = session_cookie(&headers).ok_or(mcp::Failure::Authorization)?;
    let _slot = app.atlassian.slot()?;
    let token = {
        let sessions = app.atlassian.sessions()?;
        match sessions.get(session).map(|entry| &entry.value) {
            Some(SessionValue::Authorized(authorized)) => authorized.token.clone(),
            _ => return Err(mcp::Failure::Authorization.into()),
        }
    };
    match timeout(
        REMOTE_BUDGET,
        mcp::check_report(&app.atlassian.transport, &token, &link),
    )
    .await
    .map_err(|_| mcp::Failure::Unavailable)?
    {
        Ok(title) => Ok(private_json(
            json!({ "reportTitle":title, "sourceUrl":link.url }),
        )),
        Err(failure) => {
            if failure == mcp::Failure::Authorization {
                app.atlassian.sessions()?.remove(session);
            }
            Err(failure.into())
        }
    }
}

/**
 * Requires a loopback browser origin even when a request reaches the local API directly.
 */
fn browser_origin<'a>(app: &AppState, headers: &'a HeaderMap) -> Result<&'a str, ReportFailure> {
    headers
        .get(header::ORIGIN)
        .and_then(|value| value.to_str().ok())
        .filter(|origin| app.config.allows_origin(origin))
        .ok_or(ReportFailure(
            StatusCode::FORBIDDEN,
            "Open Jira Reports from the local d9 Flow app.",
        ))
}

/**
 * Accepts only opaque, server-issued random session identifiers from the cookie.
 */
fn session_cookie(headers: &HeaderMap) -> Option<&str> {
    let value = headers.get(header::COOKIE)?.to_str().ok()?;
    value
        .split(';')
        .filter_map(|part| part.trim().split_once('='))
        .find(|(name, value)| *name == COOKIE && valid_handle(value))
        .map(|(_, value)| value)
}

/**
 * Validates the exact format used for server-issued random handles.
 */
fn valid_handle(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|byte| byte.is_ascii_hexdigit())
}

/**
 * Applies the non-persistent browser session cookie to a local response.
 */
fn with_cookie(mut response: Response, id: &str) -> Response {
    let expiration = if id.is_empty() { "; Max-Age=0" } else { "" };
    if let Ok(value) = HeaderValue::from_str(&format!(
        "{COOKIE}={id}; Path={BASE}; HttpOnly; SameSite=Lax{expiration}"
    )) {
        response.headers_mut().insert(header::SET_COOKIE, value);
    }
    response
}

/**
 * Prevents OAuth responses and callback parameters from being cached or forwarded as referers.
 */
fn no_cache(headers: &mut HeaderMap) {
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    headers.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
}

/**
 * Returns a private response without including any Atlassian credential.
 */
fn private_json(value: Value) -> Response {
    let mut response = Json(value).into_response();
    no_cache(response.headers_mut());
    response
}

#[derive(Debug)]
struct ReportFailure(StatusCode, &'static str);

impl From<mcp::Failure> for ReportFailure {
    /**
     * Translates provider failures without returning remote bodies or credentials.
     */
    fn from(value: mcp::Failure) -> Self {
        match value {
            mcp::Failure::InvalidLink => Self(
                StatusCode::BAD_REQUEST,
                "Enter a valid HTTPS Jira Cloud link.",
            ),
            mcp::Failure::Unsupported => Self(
                StatusCode::BAD_REQUEST,
                "Use a Jira Cloud dashboard or project Reports page link.",
            ),
            mcp::Failure::Authorization => Self(
                StatusCode::UNAUTHORIZED,
                "Connect Atlassian MCP to check this Jira link.",
            ),
            mcp::Failure::Access => Self(
                StatusCode::FORBIDDEN,
                "This Atlassian account cannot access that Jira site or report.",
            ),
            mcp::Failure::DashboardMissing => Self(
                StatusCode::NOT_FOUND,
                "This Jira dashboard was not found or is not shared with your account.",
            ),
            mcp::Failure::ProjectMissing => Self(
                StatusCode::NOT_FOUND,
                "This Jira project was not found or is not shared with your account.",
            ),
            mcp::Failure::Limit => Self(
                StatusCode::SERVICE_UNAVAILABLE,
                "The Atlassian lookup reached its response limit. Try again later.",
            ),
            mcp::Failure::Unavailable => Self(
                StatusCode::SERVICE_UNAVAILABLE,
                "Atlassian MCP could not complete the request. Try again or check your organization’s connection policy.",
            ),
        }
    }
}

impl IntoResponse for ReportFailure {
    /**
     * Uses the existing message field with privacy headers for integration errors.
     */
    fn into_response(self) -> Response {
        let mut response = (self.0, Json(json!({ "message":self.1 }))).into_response();
        no_cache(response.headers_mut());
        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{api::router, config::Config, storage::Store};
    use axum::{body::Body, http::Request};
    use http_body_util::BodyExt;
    use std::sync::Arc;
    use tower::ServiceExt;

    const ORIGIN: &str = "http://127.0.0.1:5180";
    const HOST: &str = "127.0.0.1:5090";
    const DASH_URL: &str = "https://project-fixture.atlassian.net/jira/dashboards/42";
    const PROJECT_URL: &str =
        "https://project-fixture.atlassian.net/jira/software/c/projects/QA2/reports";
    const ISSUER: &str = "https://auth.atlassian.com/fixture";
    const JIRA_SCOPE: &str = "read:jira:agent-interface";

    /**
     * Serves generated OAuth metadata and MCP replies without using external transport.
     */
    fn fixture_transport(seen: Arc<Mutex<Vec<String>>>, broad_scope: bool) -> mcp::Transport {
        Arc::new(move |request| {
            let seen = seen.clone();
            Box::pin(async move {
                let mut seen = seen.lock().unwrap();
                let mut session = String::new();
                let mut stream = false;
                let value = match request.url.as_str() {
                    "https://mcp.atlassian.com/.well-known/oauth-protected-resource/v2/mcp" => {
                        seen.push("resource_metadata".into());
                        json!({"resource":"https://mcp.atlassian.com/v2/mcp","authorization_servers":[ISSUER],
                            "scopes_supported":[JIRA_SCOPE,"read:me","write:jira:agent-interface"]})
                    }
                    "https://auth.atlassian.com/.well-known/oauth-authorization-server/fixture" => {
                        seen.push("authorization_metadata".into());
                        json!({"issuer":ISSUER,"authorization_endpoint":"https://auth.atlassian.com/authorize",
                            "token_endpoint":"https://auth.atlassian.com/oauth/token","registration_endpoint":"https://auth.atlassian.com/fixture/register",
                            "code_challenge_methods_supported":["S256"]})
                    }
                    "https://auth.atlassian.com/fixture/register" => {
                        seen.push("register".into());
                        let body: Value = serde_json::from_str(&request.body.unwrap().1).unwrap();
                        assert_eq!(body["scope"], format!("{JIRA_SCOPE} read:me"));
                        assert_eq!(body["redirect_uris"][0], format!("{ORIGIN}{CALLBACK}"));
                        assert_eq!(body["token_endpoint_auth_method"], "none");
                        json!({"client_id":"fixture-client","token_endpoint_auth_method":"none"})
                    }
                    "https://auth.atlassian.com/oauth/token" => {
                        seen.push("token".into());
                        let body = request.body.unwrap().1;
                        assert!(body.contains("code=fixture-authorization-code"));
                        assert_eq!(
                            body.split('&')
                                .find_map(|item| item.strip_prefix("code_verifier="))
                                .unwrap()
                                .len(),
                            64
                        );
                        let scope = if broad_scope {
                            "read:jira:agent-interface write:jira:agent-interface"
                        } else {
                            JIRA_SCOPE
                        };
                        json!({"token_type":"Bearer","access_token":"fixture-token","expires_in":1800,"scope":scope})
                    }
                    "https://mcp.atlassian.com/v2/mcp?tools=all" => {
                        let message: Value =
                            serde_json::from_str(&request.body.unwrap().1).unwrap();
                        let method = message["method"].as_str().unwrap();
                        assert_eq!(request.bearer.as_deref(), Some("fixture-token"));
                        if method != "initialize" {
                            assert_eq!(request.session.as_deref(), Some("fixture-mcp"));
                            assert_eq!(request.protocol.as_deref(), Some("2025-11-25"));
                        }
                        let result = match method {
                            "initialize" => {
                                seen.push(method.into());
                                session = "fixture-mcp".into();
                                json!({"protocolVersion":"2025-11-25"})
                            }
                            "notifications/initialized" => {
                                seen.push(method.into());
                                return Ok(mcp::HttpResponse {
                                    status: 202,
                                    session,
                                    body: String::new(),
                                });
                            }
                            "tools/list" => {
                                seen.push(method.into());
                                json!({"tools":[
                                    {"name":"createJiraIssue","inputSchema":{}},
                                    {"name":"listJiraDashboards","inputSchema":{"properties":{"cloudId":{},"startAt":{},"maxResults":{}}}},
                                    {"name":"listJiraProjects","inputSchema":{"properties":{"cloudId":{},"query":{},"action":{},"startAt":{},"maxResults":{}}}},
                                    {"name":"searchJiraIssuesUsingJql","inputSchema":{"properties":{"cloudId":{},"jql":{},"maxResults":{},"fields":{},"nextPageToken":{}}}}
                                    ,{"name":"getJiraIssue","inputSchema":{"properties":{"cloudId":{},"issueIdOrKey":{},"fields":{}}}}
                                ]})
                            }
                            "tools/call" => {
                                let name = message["params"]["name"].as_str().unwrap();
                                seen.push(name.into());
                                match name {
                                    "getAccessibleAtlassianResources" => {
                                        json!({"content":[{"type":"text","text":
                                            json!([{"url":"https://project-fixture.atlassian.net","id":"fixture-cloud"}]).to_string()
                                        }]})
                                    }
                                    "listJiraDashboards" => {
                                        assert_eq!(
                                            message["params"]["arguments"]["cloudId"],
                                            "fixture-cloud"
                                        );
                                        stream = true;
                                        if message["params"]["arguments"]["startAt"] == 0 {
                                            json!({"structuredContent":{"dashboards":[{"id":"41","name":"Different dashboard"}],"total":2}})
                                        } else {
                                            assert_eq!(
                                                message["params"]["arguments"]["startAt"],
                                                1
                                            );
                                            json!({"structuredContent":{"dashboards":[{"id":"42","name":"Generated dashboard"}],"total":2}})
                                        }
                                    }
                                    "listJiraProjects" => {
                                        let args = &message["params"]["arguments"];
                                        assert_eq!(args["cloudId"], "fixture-cloud");
                                        assert_eq!(args["action"], "browse");
                                        assert!(
                                            args["query"] == "QA2" || args["query"] == "UNKNOWN"
                                        );
                                        json!({"structuredContent":{"data":{"values":[
                                            {"key":"QA20","name":"Similar project"},
                                            {"key":"QA2","name":"Generated QA"}
                                        ],"isLast":true}}})
                                    }
                                    "searchJiraIssuesUsingJql" => {
                                        assert_eq!(message["params"]["arguments"]["cloudId"], "fixture-cloud");
                                        let args = &message["params"]["arguments"];
                                        if args["jql"] == "project = INCOMPLETE ORDER BY updated DESC" {
                                            json!({"structuredContent":{"issues":[{"id":"31","key":"INCOMPLETE-1","fields":{"summary":"Unconfirmed page","status":{"name":"Open"},"assignee":null}}]}})
                                        } else if args["jql"] == "project = PAGE ORDER BY updated DESC" {
                                            if args["nextPageToken"].is_null() {
                                                json!({"structuredContent":{"data":{"issues":[{"id":"11","key":"PAGE-1","fields":{"summary":"First","status":{"name":"Open"},"assignee":null}}]},"nextPageToken":"page-2"}})
                                            } else {
                                                assert_eq!(args["nextPageToken"], "page-2");
                                                json!({"structuredContent":{"data":{"issues":[{"id":"12","key":"PAGE-2","fields":{"summary":"Second","status":{"name":"Open"},"assignee":null}}]},"isLast":true}})
                                            }
                                        } else {
                                            assert_eq!(args["jql"], "project = QA2 ORDER BY updated DESC");
                                            json!({"structuredContent":{"issues":[{"id":"1001","key":"QA2-1","fields":{"summary":"Generated issue","status":{"name":"In progress"},"assignee":{"accountId":"fixture-account"}}}],"isLast":true}})
                                        }
                                    }
                                    "getJiraIssue" => {
                                        assert_eq!(message["params"]["arguments"]["issueIdOrKey"], "QA2-1");
                                        json!({"structuredContent":{"key":"QA2-1","fields":{"summary":"Generated issue","description":{"type":"doc","content":[{"type":"paragraph","content":[{"type":"text","text":"Requirement from Jira"}]}]},"status":{"name":"In progress"},"assignee":{"accountId":"fixture-account"}}}})
                                    }
                                    _ => panic!("attempted a tool outside the read-only contract"),
                                }
                            }
                            _ => panic!("unexpected MCP method"),
                        };
                        json!({"jsonrpc":"2.0","id":message["id"],"result":result})
                    }
                    _ => panic!("unexpected provider endpoint"),
                };
                let body = if stream {
                    format!("event: message\r\ndata: {value}\r\n\r\n")
                } else {
                    value.to_string()
                };
                Ok(mcp::HttpResponse {
                    status: 200,
                    session,
                    body,
                })
            })
        })
    }

    /**
     * Builds the real app router with a test-only transport and generated catalog.
     */
    fn fixture(broad_scope: bool) -> (Router, tempfile::TempDir, Arc<Mutex<Vec<String>>>) {
        let folder = tempfile::tempdir().unwrap();
        let config = Config {
            api_port: 5090,
            frontend_port: 5180,
            data_dir: folder.path().into(),
            repository_root: None,
        };
        let mut state = AppState::new(config, Arc::new(Store::open(folder.path()).unwrap()));
        let seen = Arc::new(Mutex::new(Vec::new()));
        Arc::get_mut(&mut state.atlassian).unwrap().transport =
            fixture_transport(seen.clone(), broad_scope);
        (router(state), folder, seen)
    }

    /**
     * Sends a request through the production origin middleware and Jira API.
     */
    async fn call(
        app: &Router,
        method: &str,
        path: &str,
        cookie: &str,
        body: Option<Value>,
    ) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", HOST)
            .header("origin", ORIGIN)
            .header("cookie", cookie)
            .header("content-type", "application/json");
        app.clone()
            .oneshot(
                request
                    .body(body.map_or_else(Body::empty, |value| Body::from(value.to_string())))
                    .unwrap(),
            )
            .await
            .unwrap()
    }

    /**
     * Parses the JSON from an app response while preserving header checks in the caller.
     */
    async fn body(response: Response) -> Value {
        serde_json::from_slice(&response.into_body().collect().await.unwrap().to_bytes()).unwrap()
    }

    /**
     * Extracts the session cookie and opaque OAuth state from a fixture start response.
     */
    async fn start_fixture(app: &Router) -> (String, String) {
        let response = call(app, "POST", &format!("{BASE}/oauth/start"), "", None).await;
        assert_eq!(response.status(), StatusCode::OK);
        let full = response.headers()["set-cookie"].to_str().unwrap();
        assert!(full.contains("HttpOnly") && full.contains("SameSite=Lax"));
        assert!(!full.contains("Max-Age"));
        let cookie = full.split(';').next().unwrap().to_owned();
        let payload = body(response).await;
        let url = payload["authorizationUrl"].as_str().unwrap();
        assert!(url.starts_with("https://auth.atlassian.com/authorize?"));
        assert!(url.contains("code_challenge_method=S256"));
        let state = url
            .split('&')
            .find_map(|param| param.strip_prefix("state="))
            .unwrap()
            .to_owned();
        (cookie, state)
    }

    #[tokio::test]
    async fn jira_sync_is_read_only_bound_to_session_and_preserves_local_planning() {
        let (app, _folder, seen) = fixture(false);
        let request = json!({"site":"https://project-fixture.atlassian.net","project":"QA2"});
        assert_eq!(call(&app, "POST", &format!("{BASE}/tickets/sync"), "", Some(request.clone())).await.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(call(&app, "POST", "/api/team/members", "", Some(json!({"id":"member1","firstName":"Alex","jiraAccount":"fixture-account"}))).await.status(), StatusCode::OK);
        let (pending, state) = start_fixture(&app).await;
        let ready = call(&app, "GET", &format!("{CALLBACK}?code=fixture-authorization-code&state={state}"), &pending, None).await;
        let cookie = ready.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
        let synced = call(&app, "POST", &format!("{BASE}/tickets/sync"), &cookie, Some(request.clone())).await;
        assert_eq!(synced.status(), StatusCode::OK);
        assert_eq!(body(synced).await["imported"], 1);
        let workspace = body(call(&app, "GET", "/api/team-workspace", "", None).await).await;
        let mut ticket = workspace["tickets"][0].clone();
        assert_eq!(ticket["memberId"], "member1");
        ticket["sprint"] = json!("Sprint 1"); ticket["storyPoints"] = json!(3);
        let id = ticket["id"].as_str().unwrap().to_owned();
        assert_eq!(call(&app, "PUT", &format!("/api/tickets/{id}"), "", Some(ticket)).await.status(), StatusCode::OK);
        assert_eq!(call(&app, "POST", &format!("{BASE}/tickets/sync"), &cookie, Some(request)).await.status(), StatusCode::OK);
        let after = body(call(&app, "GET", "/api/team-workspace", "", None).await).await;
        assert_eq!(after["tickets"][0]["sprint"], "Sprint 1");
        assert_eq!(after["tickets"][0]["storyPoints"].as_f64(), Some(3.0));
        assert!(!seen.lock().unwrap().iter().any(|entry| entry == "createJiraIssue"));
    }

    #[tokio::test]
    async fn jira_ticket_preview_is_read_only_and_session_bound() {
        let (app, _folder, seen) = fixture(false);
        let url = "https://project-fixture.atlassian.net/browse/QA2-1";
        assert_eq!(call(&app, "POST", &format!("{BASE}/tickets/preview"), "", Some(json!({"url":url}))).await.status(), StatusCode::UNAUTHORIZED);
        let (pending, state) = start_fixture(&app).await;
        let ready = call(&app, "GET", &format!("{CALLBACK}?code=fixture-authorization-code&state={state}"), &pending, None).await;
        let cookie = ready.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
        let preview = call(&app, "POST", &format!("{BASE}/tickets/preview"), &cookie, Some(json!({"url":url}))).await;
        assert_eq!(preview.status(), StatusCode::OK);
        let data = body(preview).await;
        assert_eq!(data["key"], "QA2-1"); assert_eq!(data["description"], "Requirement from Jira");
        assert_eq!(data["assigneeAccount"], "fixture-account");
        let workspace = body(call(&app, "GET", "/api/team-workspace", "", None).await).await;
        assert!(workspace["tickets"].as_array().unwrap().is_empty());
        assert!(!seen.lock().unwrap().iter().any(|name| name == "createJiraIssue"));
        assert_eq!(call(&app, "POST", &format!("{BASE}/tickets/preview"), &cookie, Some(json!({"url":"http://example.invalid/browse/QA2-1"}))).await.status(), StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn jira_sync_refuses_a_local_key_collision_without_overwriting() {
        let (app, _folder, _) = fixture(false);
        let local = json!({"id":"manual","key":"QA2-1","name":"Local ticket"});
        assert_eq!(call(&app, "POST", "/api/tickets", "", Some(local)).await.status(), StatusCode::OK);
        let (pending, state) = start_fixture(&app).await;
        let ready = call(&app, "GET", &format!("{CALLBACK}?code=fixture-authorization-code&state={state}"), &pending, None).await;
        let cookie = ready.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
        let response = call(&app, "POST", &format!("{BASE}/tickets/sync"), &cookie, Some(json!({"site":"https://project-fixture.atlassian.net","project":"QA2"}))).await;
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let after = body(call(&app, "GET", "/api/team-workspace", "", None).await).await;
        assert_eq!(after["tickets"].as_array().unwrap().len(), 1);
        assert_eq!(after["tickets"][0]["name"], "Local ticket");
    }

    #[tokio::test]
    async fn jira_sync_reads_all_pages_before_saving() {
        let (app, _folder, seen) = fixture(false);
        let (pending, state) = start_fixture(&app).await;
        let ready = call(&app, "GET", &format!("{CALLBACK}?code=fixture-authorization-code&state={state}"), &pending, None).await;
        let cookie = ready.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
        let response = call(&app, "POST", &format!("{BASE}/tickets/sync"), &cookie, Some(json!({"site":"https://project-fixture.atlassian.net","project":"PAGE"}))).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(body(response).await["imported"], 2);
        let after = body(call(&app, "GET", "/api/team-workspace", "", None).await).await;
        assert_eq!(after["tickets"].as_array().unwrap().len(), 2);
        assert_eq!(seen.lock().unwrap().iter().filter(|name| name.as_str() == "searchJiraIssuesUsingJql").count(), 2);
    }

    #[tokio::test]
    async fn jira_sync_rejects_results_with_unknown_completeness() {
        let (app, _folder, _) = fixture(false);
        let (pending, state) = start_fixture(&app).await;
        let ready = call(&app, "GET", &format!("{CALLBACK}?code=fixture-authorization-code&state={state}"), &pending, None).await;
        let cookie = ready.headers()["set-cookie"].to_str().unwrap().split(';').next().unwrap().to_owned();
        let response = call(&app, "POST", &format!("{BASE}/tickets/sync"), &cookie, Some(json!({"site":"https://project-fixture.atlassian.net","project":"INCOMPLETE"}))).await;
        assert_eq!(response.status(), StatusCode::SERVICE_UNAVAILABLE);
        let after = body(call(&app, "GET", "/api/team-workspace", "", None).await).await;
        assert!(after["tickets"].as_array().unwrap().is_empty());
    }

    /**
     * Proves browser binding, one-shot OAuth, read-only pagination, and local disconnection.
     */
    #[tokio::test]
    async fn atlassian_oauth_and_dashboard_are_read_only_and_bound_to_the_browser() {
        let (app, _folder, seen) = fixture(false);
        let (pending, state) = start_fixture(&app).await;
        let url = format!("{CALLBACK}?code=fixture-authorization-code&state={state}");
        let wrong = call(&app, "GET", &url, "", None).await;
        assert_eq!(wrong.headers()["location"], "/?jiraConnection=failed");
        assert_eq!(seen.lock().unwrap().len(), 3);
        let ready = call(&app, "GET", &url, &pending, None).await;
        assert_eq!(ready.headers()["location"], "/?jiraConnection=ready");
        assert_eq!(ready.headers()["cache-control"], "no-store");
        let cookie = ready.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        assert_ne!(cookie, pending);
        let replay = call(&app, "GET", &url, &pending, None).await;
        assert_eq!(replay.headers()["location"], "/?jiraConnection=failed");
        assert_eq!(seen.lock().unwrap().len(), 4);
        let checked = call(
            &app,
            "POST",
            &format!("{BASE}/dashboard"),
            cookie,
            Some(json!({"url":DASH_URL})),
        )
        .await;
        assert_eq!(checked.status(), StatusCode::OK);
        assert_eq!(
            body(checked).await,
            json!({"reportTitle":"Generated dashboard","sourceUrl":DASH_URL})
        );
        assert_eq!(
            &seen.lock().unwrap()[4..],
            [
                "initialize",
                "notifications/initialized",
                "getAccessibleAtlassianResources",
                "tools/list",
                "listJiraDashboards",
                "listJiraDashboards",
            ]
        );
        let other = call(
            &app,
            "POST",
            &format!("{BASE}/dashboard"),
            cookie,
            Some(json!({"url":"https://other-fixture.atlassian.net/jira/dashboards/42"})),
        )
        .await;
        assert_eq!(other.status(), StatusCode::FORBIDDEN);
        assert_eq!(
            &seen.lock().unwrap()[10..],
            [
                "initialize",
                "notifications/initialized",
                "getAccessibleAtlassianResources",
            ]
        );
        let detached = call(&app, "DELETE", &format!("{BASE}/connection"), cookie, None).await;
        assert_eq!(body(detached).await["connected"], false);
        let stale = call(
            &app,
            "POST",
            &format!("{BASE}/dashboard"),
            cookie,
            Some(json!({"url":DASH_URL})),
        )
        .await;
        assert_eq!(stale.status(), StatusCode::UNAUTHORIZED);
        assert_eq!(seen.lock().unwrap().len(), 13);
    }

    /**
     * Verifies exact project access with generated data and rejects invalid links locally.
     */
    #[tokio::test]
    async fn atlassian_project_reports_require_exact_project_access() {
        let (app, _folder, seen) = fixture(false);
        let (pending, state) = start_fixture(&app).await;
        let url = format!("{CALLBACK}?code=fixture-authorization-code&state={state}");
        let ready = call(&app, "GET", &url, &pending, None).await;
        let cookie = ready.headers()["set-cookie"]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let route = format!("{BASE}/dashboard");
        let invalid = format!("{PROJECT_URL}/extra");
        let rejected = call(&app, "POST", &route, cookie, Some(json!({"url":invalid}))).await;
        assert_eq!(rejected.status(), StatusCode::BAD_REQUEST);
        assert_eq!(seen.lock().unwrap().len(), 4);
        let lower = PROJECT_URL.replace("QA2", "qa2") + "/";
        let verified = call(&app, "POST", &route, cookie, Some(json!({"url":lower}))).await;
        assert_eq!(verified.status(), StatusCode::OK);
        assert_eq!(
            body(verified).await,
            json!({"reportTitle":"Generated QA Reports","sourceUrl":PROJECT_URL})
        );
        let unknown = PROJECT_URL.replace("QA2", "UNKNOWN");
        let rejected = call(&app, "POST", &route, cookie, Some(json!({"url":unknown}))).await;
        assert_eq!(rejected.status(), StatusCode::NOT_FOUND);
        let external = PROJECT_URL.replace("project-fixture", "other-fixture");
        let rejected = call(&app, "POST", &route, cookie, Some(json!({"url":external}))).await;
        assert_eq!(rejected.status(), StatusCode::FORBIDDEN);
        let seen = seen.lock().unwrap();
        assert_eq!(
            seen.iter()
                .filter(|tool| *tool == "listJiraProjects")
                .count(),
            2
        );
        assert!(!seen.iter().any(|tool| tool == "listJiraDashboards"));
    }

    /**
     * A token with write scope and an invalid link cannot advance to MCP tool calls.
     */
    #[tokio::test]
    async fn atlassian_oauth_rejects_granted_write_scope() {
        let (app, _folder, seen) = fixture(true);
        let (cookie, state) = start_fixture(&app).await;
        let url = format!("{CALLBACK}?code=fixture-authorization-code&state={state}");
        let failed = call(&app, "GET", &url, &cookie, None).await;
        assert_eq!(failed.headers()["location"], "/?jiraConnection=failed");
        let malformed = call(
            &app,
            "POST",
            &format!("{BASE}/dashboard"),
            &cookie,
            Some(
                json!({"url":"https://project-fixture.atlassian.net@localhost/jira/dashboards/42"}),
            ),
        )
        .await;
        assert_eq!(malformed.status(), StatusCode::BAD_REQUEST);
        assert_eq!(seen.lock().unwrap().len(), 4);
    }
}
