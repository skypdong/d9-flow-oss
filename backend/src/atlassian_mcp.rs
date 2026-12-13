//! Bounded, read-only transport for the Atlassian MCP v2 resource.

use getrandom::fill;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{future::Future, pin::Pin, process::Stdio, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
    time::timeout,
};

const RESOURCE: &str = "https://mcp.atlassian.com/v2/mcp";
const TOOLS: &str = "https://mcp.atlassian.com/v2/mcp?tools=all";
const RESOURCE_METADATA: &str =
    "https://mcp.atlassian.com/.well-known/oauth-protected-resource/v2/mcp";
const AUTH_ORIGIN: &str = "https://auth.atlassian.com";
const PROTOCOL: &str = "2025-11-25";
const MAX_RESPONSE: u64 = 1024 * 1024;
const TIMEOUT: Duration = Duration::from_secs(9);
const JIRA_READ: &str = "read:jira:agent-interface";
const READ_SCOPES: [&str; 3] = [JIRA_READ, "read:me", "read:account"];
const SITES_TOOL: &str = "getAccessibleAtlassianResources";
const DASHBOARDS_TOOL: &str = "listJiraDashboards";
const PROJECTS_TOOL: &str = "listJiraProjects";
const ISSUES_TOOL: &str = "searchJiraIssuesUsingJql";
const ISSUE_TOOL: &str = "getJiraIssue";
const PROJECT_REPORTS_PREFIX: &str = "jira/software/c/projects/";
const MAX_PROJECT_KEY_LENGTH: usize = 128;
const PAGE_LIMIT: usize = 8;
const PAGE_SIZE: usize = 50;

pub(crate) type Result<T> = std::result::Result<T, Failure>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Failure {
    Unavailable,
    Authorization,
    Access,
    InvalidLink,
    Unsupported,
    DashboardMissing,
    ProjectMissing,
    Limit,
}
pub(crate) type Transport = Arc<
    dyn Fn(HttpRequest) -> Pin<Box<dyn Future<Output = Result<HttpResponse>> + Send>> + Send + Sync,
>;
pub(crate) struct HttpRequest {
    pub(crate) url: String,
    pub(crate) body: Option<(&'static str, String)>,
    pub(crate) bearer: Option<String>,
    pub(crate) session: Option<String>,
    pub(crate) protocol: Option<String>,
}
pub(crate) struct HttpResponse {
    pub(crate) status: u16,
    pub(crate) session: String,
    pub(crate) body: String,
}
pub(crate) struct Authorization {
    client_id: String,
    token_url: String,
    verifier: String,
    redirect_uri: String,
    scopes: String,
}
pub(crate) struct Authorized {
    pub(crate) token: String,
    pub(crate) expires_in: u64,
}
enum ReportTarget {
    Dashboard(u64),
    Project(String),
}

pub(crate) struct ReportLink {
    origin: String,
    target: ReportTarget,
    pub(crate) url: String,
}

/**
 * Accepts a Jira Cloud dashboard or project Reports URL and derives a canonical source link.
 */
pub(crate) fn report_link(value: &str) -> Result<ReportLink> {
    if value.len() > 1024 {
        return Err(Failure::InvalidLink);
    }
    let (host, path) = value
        .trim()
        .strip_prefix("https://")
        .and_then(|url| url.split_once('/'))
        .ok_or(Failure::InvalidLink)?;
    let tenant = host
        .strip_suffix(".atlassian.net")
        .ok_or(Failure::InvalidLink)?;
    if tenant.is_empty()
        || tenant.len() > 63
        || tenant.starts_with('-')
        || tenant.ends_with('-')
        || !tenant
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
    {
        return Err(Failure::InvalidLink);
    }
    let origin = format!("https://{host}");
    if let Some(key) = path
        .strip_prefix(PROJECT_REPORTS_PREFIX)
        .and_then(|path| {
            path.strip_suffix("/reports")
                .or_else(|| path.strip_suffix("/reports/"))
        })
        .filter(|key| {
            key.len() <= MAX_PROJECT_KEY_LENGTH
                && key.as_bytes().first().is_some_and(u8::is_ascii_alphabetic)
                && key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        })
    {
        let key = key.to_ascii_uppercase();
        return Ok(ReportLink {
            url: format!("{origin}/{PROJECT_REPORTS_PREFIX}{key}/reports"),
            origin,
            target: ReportTarget::Project(key),
        });
    }
    let id_text = path
        .strip_prefix("jira/dashboards/")
        .or_else(|| path.strip_prefix("secure/Dashboard.jspa?selectPageId="))
        .ok_or(Failure::Unsupported)?;
    let id = id_text
        .parse::<u64>()
        .ok()
        .filter(|id| *id > 0 && id_text.bytes().all(|b| b.is_ascii_digit()))
        .ok_or(Failure::Unsupported)?;
    Ok(ReportLink {
        url: format!("{origin}/jira/dashboards/{id}"),
        origin,
        target: ReportTarget::Dashboard(id),
    })
}

/**
 * Generates a fresh opaque OAuth state, session handle, or PKCE verifier.
 */
pub(crate) fn nonce() -> Result<String> {
    let mut bytes = [0_u8; 32];
    fill(&mut bytes).map_err(|_| Failure::Unavailable)?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

/**
 * Encodes the SHA-256 digest as the unpadded base64url value required by PKCE S256.
 */
fn challenge(verifier: &str) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let digest = Sha256::digest(verifier.as_bytes());
    let mut output = String::with_capacity(43);
    for bytes in digest.chunks(3) {
        let a = bytes[0] as usize;
        let b = bytes.get(1).copied().unwrap_or(0) as usize;
        let c = bytes.get(2).copied().unwrap_or(0) as usize;
        output.push(ALPHABET[a >> 2] as char);
        output.push(ALPHABET[((a & 3) << 4) | (b >> 4)] as char);
        if bytes.len() > 1 {
            output.push(ALPHABET[((b & 15) << 2) | (c >> 6)] as char);
        }
        if bytes.len() > 2 {
            output.push(ALPHABET[c & 63] as char);
        }
    }
    output
}

/**
 * Encodes fixed OAuth parameters for the URL and token request body.
 */
fn form(fields: &[(&str, &str)]) -> String {
    fields
        .iter()
        .map(|(key, value)| {
            let mut result = format!("{key}=");
            for byte in value.bytes() {
                if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                    result.push(byte as char);
                } else {
                    result.push_str(&format!("%{byte:02X}"));
                }
            }
            result
        })
        .collect::<Vec<_>>()
        .join("&")
}

/**
 * Restricts OAuth metadata endpoints to the expected TLS authorization origin.
 */
fn authorization_url(value: &Value) -> Result<&str> {
    let url = value.as_str().ok_or(Failure::Unavailable)?;
    let path = url
        .strip_prefix(AUTH_ORIGIN)
        .and_then(|part| part.strip_prefix('/'))
        .ok_or(Failure::Unavailable)?;
    if path.is_empty()
        || path.len() > 320
        || !path
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"/-._".contains(&byte))
    {
        return Err(Failure::Unavailable);
    }
    Ok(url)
}

/**
 * Rejects control characters and oversized identifiers before using them in HTTP headers or OAuth forms.
 */
fn opaque(value: &Value, max: usize) -> Result<&str> {
    value
        .as_str()
        .filter(|text| {
            !text.is_empty() && text.len() <= max && text.bytes().all(|b| b.is_ascii_graphic())
        })
        .ok_or(Failure::Unavailable)
}

/**
 * Parses successful JSON responses and classifies remote permission failures without exposing their bodies.
 */
fn json_reply(reply: HttpResponse) -> Result<Value> {
    match reply.status {
        200..=299 => serde_json::from_str(&reply.body).map_err(|_| Failure::Unavailable),
        401 => Err(Failure::Authorization),
        403 => Err(Failure::Access),
        _ => Err(Failure::Unavailable),
    }
}

/**
 * Creates a request to a fixed/configuration-validated provider endpoint.
 */
fn request(url: &str, body: Option<(&'static str, String)>) -> HttpRequest {
    HttpRequest {
        url: url.to_owned(),
        body,
        bearer: None,
        session: None,
        protocol: None,
    }
}

/**
 * Discovers Atlassian's OAuth endpoints, registers a public client, and prepares one PKCE authorization.
 */
pub(crate) async fn begin(
    transport: &Transport,
    redirect_uri: &str,
    state: &str,
) -> Result<(Authorization, String)> {
    let resource = json_reply(transport(request(RESOURCE_METADATA, None)).await?)?;
    if resource["resource"] != RESOURCE {
        return Err(Failure::Unavailable);
    }
    let issuer = resource["authorization_servers"]
        .as_array()
        .and_then(|list| list.first())
        .ok_or(Failure::Unavailable)
        .and_then(authorization_url)?;
    let issuer_path = issuer
        .strip_prefix(AUTH_ORIGIN)
        .ok_or(Failure::Unavailable)?;
    let discovery = format!("{AUTH_ORIGIN}/.well-known/oauth-authorization-server{issuer_path}");
    let first = transport(request(&discovery, None)).await?;
    let authorization = if first.status == 404 {
        json_reply(
            transport(request(
                &format!("{issuer}/.well-known/oauth-authorization-server"),
                None,
            ))
            .await?,
        )?
    } else {
        json_reply(first)?
    };
    if authorization["issuer"] != issuer
        || !authorization["code_challenge_methods_supported"]
            .as_array()
            .is_some_and(|list| list.iter().any(|item| item == "S256"))
    {
        return Err(Failure::Unavailable);
    }
    let authorize = authorization_url(&authorization["authorization_endpoint"])?;
    let token_url = authorization_url(&authorization["token_endpoint"])?;
    let register = authorization_url(&authorization["registration_endpoint"])?;
    let available = resource["scopes_supported"]
        .as_array()
        .ok_or(Failure::Access)?;
    let scopes = READ_SCOPES
        .into_iter()
        .filter(|scope| available.iter().any(|item| item == *scope))
        .collect::<Vec<_>>();
    if !scopes.contains(&JIRA_READ) {
        return Err(Failure::Access);
    }
    let scopes = scopes.join(" ");
    let registration = json!({
        "client_name":"d9 Flow Jira Reports", "application_type":"native",
        "redirect_uris":[redirect_uri], "grant_types":["authorization_code"], "response_types":["code"],
        "token_endpoint_auth_method":"none", "scope":scopes,
    });
    let client = json_reply(
        transport(request(
            register,
            Some(("application/json", registration.to_string())),
        ))
        .await?,
    )?;
    if client["token_endpoint_auth_method"]
        .as_str()
        .is_some_and(|method| method != "none")
    {
        return Err(Failure::Unavailable);
    }
    let client_id = opaque(&client["client_id"], 256)?.to_owned();
    let verifier = nonce()?;
    let url = format!(
        "{authorize}?{}",
        form(&[
            ("response_type", "code"),
            ("client_id", &client_id),
            ("redirect_uri", redirect_uri),
            ("scope", &scopes),
            ("state", state),
            ("code_challenge", &challenge(&verifier)),
            ("code_challenge_method", "S256"),
            ("resource", RESOURCE),
        ])
    );
    Ok((
        Authorization {
            client_id,
            token_url: token_url.into(),
            verifier,
            redirect_uri: redirect_uri.into(),
            scopes,
        },
        url,
    ))
}

/**
 * Redeems the single-use code and accepts only the requested read-only scopes.
 */
pub(crate) async fn finish(
    transport: &Transport,
    auth: Authorization,
    code: &str,
) -> Result<Authorized> {
    let payload = form(&[
        ("grant_type", "authorization_code"),
        ("client_id", &auth.client_id),
        ("code", code),
        ("redirect_uri", &auth.redirect_uri),
        ("code_verifier", &auth.verifier),
        ("resource", RESOURCE),
    ]);
    let token = json_reply(
        transport(request(
            &auth.token_url,
            Some(("application/x-www-form-urlencoded", payload)),
        ))
        .await?,
    )?;
    if !token["token_type"]
        .as_str()
        .is_some_and(|kind| kind.eq_ignore_ascii_case("bearer"))
    {
        return Err(Failure::Authorization);
    }
    if let Some(scope) = token["scope"].as_str() {
        if !scope
            .split_ascii_whitespace()
            .any(|granted| granted == JIRA_READ)
            || scope.split_ascii_whitespace().any(|granted| {
                !auth
                    .scopes
                    .split_ascii_whitespace()
                    .any(|allowed| allowed == granted)
            })
        {
            return Err(Failure::Access);
        }
    }
    let bearer = opaque(&token["access_token"], 8192)?;
    if !bearer
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-._~+/=".contains(&b))
    {
        return Err(Failure::Authorization);
    }
    let expires_in = token["expires_in"]
        .as_u64()
        .filter(|secs| *secs > 0)
        .ok_or(Failure::Authorization)?;
    Ok(Authorized {
        token: bearer.to_owned(),
        expires_in,
    })
}

/**
 * Supplies the preinstalled platform curl transport without placing credentials on the command line.
 */
pub(crate) fn transport() -> Transport {
    Arc::new(|request| Box::pin(exchange(request)))
}

/**
 * Executes one HTTPS request with no redirects, bounded input/output, and sanitized failures.
 */
async fn exchange(request: HttpRequest) -> Result<HttpResponse> {
    let binary = if cfg!(windows) {
        std::path::PathBuf::from(std::env::var_os("SystemRoot").ok_or(Failure::Unavailable)?)
            .join("System32/curl.exe")
    } else {
        "/usr/bin/curl".into()
    };
    let mut config = format!(
        "url = {}\nheader = \"Accept: application/json, text/event-stream\"\n",
        json!(request.url)
    );
    if request.url.starts_with("https://api.anthropic.com/v1/") {
        config.push_str("header = \"anthropic-version: 2026-10-21\"\n");
    }
    for (name, value) in [
        (
            "Authorization",
            request.bearer.map(|token| format!("Bearer {token}")),
        ),
        ("Mcp-Session-Id", request.session),
        ("MCP-Protocol-Version", request.protocol),
    ] {
        if let Some(value) = value {
            config.push_str(&format!("header = {}\n", json!(format!("{name}: {value}"))));
        }
    }
    if let Some((kind, body)) = request.body {
        config.push_str(&format!(
            "header = \"Content-Type: {kind}\"\ndata-binary = {}\n",
            json!(body)
        ));
    }
    if config.len() > 32 * 1024 {
        return Err(Failure::Limit);
    }
    let is_prompt_provider = matches!(request.url.as_str(),
        "https://api.openai.com/v1/responses" | "https://api.anthropic.com/v1/messages" |
        "https://generativelanguage.googleapis.com/v1beta/openai/chat/completions" |
        "https://api.groq.com/openai/v1/chat/completions" | "https://api.x.ai/v1/chat/completions" | "https://api.mistral.ai/v1/chat/completions" |
        "https://api.deepseek.com/chat/completions" | "https://openrouter.ai/api/v1/chat/completions");
    let max_time = if is_prompt_provider { "45" } else { "8" };
    let budget = if is_prompt_provider { Duration::from_secs(46) } else { TIMEOUT };
    let mut process = Command::new(binary)
        .args([
            "--disable",
            "--silent",
            "--proto",
            "=https",
            "--max-time",
            max_time,
            "--max-filesize",
            "1048576",
            "--write-out",
            "\n%{http_code}\n%header{mcp-session-id}",
            "--config",
            "-",
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Failure::Unavailable)?;
    let mut stdin = process.stdin.take().ok_or(Failure::Unavailable)?;
    let stdout = process.stdout.take().ok_or(Failure::Unavailable)?;
    let mut bytes = Vec::new();
    timeout(budget, async {
        stdin
            .write_all(config.as_bytes())
            .await
            .map_err(|_| Failure::Unavailable)?;
        drop(stdin);
        stdout
            .take(MAX_RESPONSE + 1)
            .read_to_end(&mut bytes)
            .await
            .map_err(|_| Failure::Unavailable)?;
        if bytes.len() as u64 > MAX_RESPONSE {
            return Err(Failure::Limit);
        }
        if !process
            .wait()
            .await
            .map_err(|_| Failure::Unavailable)?
            .success()
        {
            return Err(Failure::Unavailable);
        }
        Ok(())
    })
    .await
    .map_err(|_| Failure::Unavailable)??;
    let output = String::from_utf8(bytes).map_err(|_| Failure::Unavailable)?;
    let (body_status, session) = output.rsplit_once('\n').ok_or(Failure::Unavailable)?;
    let (body, status) = body_status.rsplit_once('\n').ok_or(Failure::Unavailable)?;
    let status = status.parse().map_err(|_| Failure::Unavailable)?;
    if session.len() > 256 || !session.bytes().all(|b| b.is_ascii_graphic()) {
        return Err(Failure::Unavailable);
    }
    Ok(HttpResponse {
        status,
        session: session.into(),
        body: body.into(),
    })
}

/**
 * Reads one matching JSON-RPC response from either JSON or a Streamable HTTP event response.
 */
fn rpc_reply(reply: HttpResponse, id: u32) -> Result<Value> {
    match reply.status {
        401 => return Err(Failure::Authorization),
        403 => return Err(Failure::Access),
        200..=299 => (),
        _ => return Err(Failure::Unavailable),
    }
    let message = serde_json::from_str::<Value>(&reply.body)
        .ok()
        .or_else(|| {
            reply
                .body
                .replace("\r\n", "\n")
                .split("\n\n")
                .filter_map(|event| {
                    let data = event
                        .lines()
                        .filter_map(|line| line.strip_prefix("data:"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    serde_json::from_str::<Value>(&data).ok()
                })
                .find(|value| value["id"].as_u64() == Some(id.into()))
        })
        .ok_or(Failure::Unavailable)?;
    if message["jsonrpc"] != "2.0" || message["id"].as_u64() != Some(id.into()) {
        return Err(Failure::Unavailable);
    }
    message.get("result").cloned().ok_or(Failure::Unavailable)
}

/**
 * Keeps the negotiated MCP headers and request IDs scoped to one bounded lookup.
 */
struct Mcp<'a> {
    transport: &'a Transport,
    bearer: &'a str,
    session: Option<String>,
    protocol: Option<String>,
    id: u32,
}

impl Mcp<'_> {
    /**
     * Sends a protocol operation with the negotiated session headers.
     */
    async fn send(&self, data: Value) -> Result<HttpResponse> {
        let mut request = request(TOOLS, Some(("application/json", data.to_string())));
        request.bearer = Some(self.bearer.into());
        request.session = self.session.clone();
        request.protocol = self.protocol.clone();
        (self.transport)(request).await
    }

    /**
     * Completes the initialization handshake without offering sampling, prompts, or tool callbacks.
     */
    async fn initialize(&mut self) -> Result<()> {
        let reply = self.send(json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{
            "protocolVersion":PROTOCOL,"capabilities":{},"clientInfo":{"name":"d9-flow","version":env!("CARGO_PKG_VERSION")}
        }})).await?;
        if !reply.session.is_empty() {
            self.session = Some(reply.session.clone());
        }
        let result = rpc_reply(reply, 1)?;
        let protocol = result["protocolVersion"]
            .as_str()
            .filter(|value| {
                matches!(
                    *value,
                    PROTOCOL | "2025-06-18" | "2025-03-26" | "2026-07-28"
                )
            })
            .ok_or(Failure::Unavailable)?;
        self.protocol = Some(protocol.into());
        self.id = 1;
        let reply = self
            .send(json!({"jsonrpc":"2.0","method":"notifications/initialized"}))
            .await?;
        if !(200..300).contains(&reply.status) {
            return Err(Failure::Unavailable);
        }
        Ok(())
    }

    /**
     * Executes a fixed protocol method and matches the response to the issued ID.
     */
    async fn invoke(&mut self, method: &str, params: Value) -> Result<Value> {
        self.id += 1;
        let reply = self
            .send(json!({"jsonrpc":"2.0","id":self.id,"method":method,"params":params}))
            .await?;
        rpc_reply(reply, self.id)
    }

    /**
     * Calls one of the approved read tools and decodes its structured or text payload.
     */
    async fn read(&mut self, name: &'static str, arguments: Value) -> Result<Value> {
        if !matches!(name, SITES_TOOL | DASHBOARDS_TOOL | PROJECTS_TOOL | ISSUES_TOOL | ISSUE_TOOL) {
            return Err(Failure::Access);
        }
        let result = self
            .invoke("tools/call", json!({"name":name,"arguments":arguments}))
            .await?;
        if result["isError"] == true {
            return Err(Failure::Access);
        }
        if let Some(data) = result.get("structuredContent") {
            return Ok(data.clone());
        }
        result["content"]
            .as_array()
            .and_then(|items| {
                items.iter().find_map(|item| {
                    if item["type"] != "text" {
                        return None;
                    }
                    serde_json::from_str(item["text"].as_str()?).ok()
                })
            })
            .ok_or(Failure::Unavailable)
    }

    /**
     * Finds the selected read-only tool in the published flat tool catalog.
     */
    async fn report_schema(&mut self, name: &str) -> Result<Value> {
        let mut params = json!({});
        for _ in 0..PAGE_LIMIT {
            let page = self.invoke("tools/list", params).await?;
            let tools = page["tools"].as_array().ok_or(Failure::Unavailable)?;
            if let Some(tool) = tools.iter().find(|tool| tool["name"] == name) {
                return Ok(tool["inputSchema"].clone());
            }
            let Some(cursor) = page["nextCursor"]
                .as_str()
                .filter(|value| value.len() <= 512)
            else {
                return Err(Failure::Access);
            };
            params = json!({"cursor":cursor});
        }
        Err(Failure::Limit)
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct TicketPreview { url: String, key: String, name: String, description: String, status: String, assignee_account: String, description_truncated: bool }

fn description_text(value: &Value) -> Result<(String, bool)> {
    fn visit(node: &Value, text: &mut String, count: &mut usize, depth: usize) -> Result<()> {
        *count += 1;
        if *count > 5000 || depth > 20 { return Err(Failure::Limit); }
        if let Some(value) = node.as_str().or_else(|| node.get("text").and_then(Value::as_str)) {
            text.push_str(value);
        } else if let Some(children) = node.get("content").and_then(Value::as_array).or_else(|| node.as_array()) {
            for child in children { visit(child, text, count, depth + 1)?; }
            if matches!(node["type"].as_str(), Some("paragraph" | "heading" | "listItem")) { text.push('\n'); }
        }
        Ok(())
    }
    let mut text = String::new(); let mut count = 0;
    if !value.is_null() { visit(value, &mut text, &mut count, 0)?; }
    let text: String = text.chars().filter(|character| !character.is_control() || matches!(character, '\n' | '\t')).collect();
    let truncated = text.chars().count() > 4000;
    Ok((text.chars().take(4000).collect::<String>().trim().to_owned(), truncated))
}

/// Validates a Jira Cloud issue URL without making a network request.
pub(crate) fn issue_url(url: &str) -> Result<(String, String)> {
    if url.len() > 1024 { return Err(Failure::InvalidLink); }
    let (site, raw_key) = url.trim().split_once("/browse/").ok_or(Failure::InvalidLink)?;
    let key = raw_key.split(['?', '#']).next().unwrap_or_default();
    let (project, number) = key.rsplit_once('-').ok_or(Failure::InvalidLink)?;
    if project.is_empty() || project.len() > MAX_PROJECT_KEY_LENGTH || !project.as_bytes()[0].is_ascii_alphabetic()
        || !project.bytes().all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        || number.is_empty() || !number.bytes().all(|byte| byte.is_ascii_digit()) || key.len() > 100 { return Err(Failure::InvalidLink); }
    let key = key.to_ascii_uppercase();
    let link = report_link(&format!("{site}/jira/software/c/projects/{project}/reports"))?;
    Ok((link.origin, key))
}

/// Looks up exactly one Jira Cloud issue through the browser's read-only session.
pub(crate) async fn read_ticket(transport: &Transport, bearer: &str, url: &str) -> Result<TicketPreview> {
    let (origin, key) = issue_url(url)?;
    let mut mcp = Mcp { transport, bearer, id: 0, session: None, protocol: None };
    mcp.initialize().await?;
    let sites = mcp.read(SITES_TOOL, json!({})).await?;
    let available = sites.as_array().or_else(|| sites["resources"].as_array()).ok_or(Failure::Unavailable)?;
    let selected = available.iter().find(|item| item["url"].as_str().is_some_and(|value| value.trim_end_matches('/') == origin)).ok_or(Failure::Access)?;
    let cloud = opaque(selected.get("id").or_else(|| selected.get("cloudId")).ok_or(Failure::Unavailable)?, 256)?;
    let schema = mcp.report_schema(ISSUE_TOOL).await?;
    let properties = schema["properties"].as_object().ok_or(Failure::Unavailable)?;
    if !properties.contains_key("cloudId") || !properties.contains_key("issueIdOrKey") { return Err(Failure::Unsupported); }
    let mut args = json!({"cloudId":cloud, "issueIdOrKey":key});
    if properties.contains_key("fields") { args["fields"] = json!(["summary", "description", "status", "assignee"]); }
    let reply = mcp.read(ISSUE_TOOL, args).await?;
    let issue = reply.get("data").unwrap_or(&reply);
    if issue["key"].as_str() != Some(key.as_str()) { return Err(Failure::Access); }
    let fields = &issue["fields"];
    let name = fields["summary"].as_str().filter(|value| !value.trim().is_empty() && value.chars().count() <= 200 && !value.chars().any(char::is_control)).ok_or(Failure::Unavailable)?.to_owned();
    let status = fields["status"]["name"].as_str().filter(|value| value.chars().count() <= 100 && !value.chars().any(char::is_control)).ok_or(Failure::Unavailable)?.to_owned();
    let assignee_account = if fields["assignee"].is_null() { String::new() } else { opaque(&fields["assignee"]["accountId"], 200)?.to_owned() };
    let (description, description_truncated) = description_text(&fields["description"])?;
    Ok(TicketPreview { url: format!("{origin}/browse/{key}"), key, name, description, status, assignee_account, description_truncated })
}

/// Reads a bounded Jira project result through the existing read-only MCP session.
/// Refuses truncated or unknown result shapes rather than importing a partial set.
pub(crate) async fn read_project_issues(transport: &Transport, bearer: &str, site: &str, project: &str) -> Result<(String, Vec<crate::team::JiraIssue>)> {
    let project = project.trim().to_ascii_uppercase();
    if project.is_empty() || project.len() > MAX_PROJECT_KEY_LENGTH || !project.as_bytes()[0].is_ascii_alphabetic()
        || !project.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_') { return Err(Failure::InvalidLink); }
    let link = report_link(&format!("{}/jira/software/c/projects/{project}/reports", site.trim().trim_end_matches('/')))?;
    let mut mcp = Mcp { transport, bearer, id: 0, session: None, protocol: None };
    mcp.initialize().await?;
    let sites = mcp.read(SITES_TOOL, json!({})).await?;
    let available = sites.as_array().or_else(|| sites["resources"].as_array()).ok_or(Failure::Unavailable)?;
    let selected = available.iter().find(|item| item["url"].as_str().is_some_and(|url| url.trim_end_matches('/') == link.origin)).ok_or(Failure::Access)?;
    let cloud = opaque(selected.get("id").or_else(|| selected.get("cloudId")).ok_or(Failure::Unavailable)?, 256)?;
    let schema = mcp.report_schema(ISSUES_TOOL).await?;
    let properties = schema["properties"].as_object().ok_or(Failure::Unavailable)?;
    if !properties.contains_key("cloudId") || !properties.contains_key("jql") || !properties.contains_key("maxResults") { return Err(Failure::Unsupported); }
    let mut args = json!({"cloudId":cloud, "jql":format!("project = {project} ORDER BY updated DESC"), "maxResults":50});
    if properties.contains_key("fields") { args["fields"] = json!(["summary", "status", "assignee"]); }
    let mut issues = Vec::new();
    for _ in 0..PAGE_LIMIT {
        let reply = mcp.read(ISSUES_TOOL, args.clone()).await?;
        let payload = reply.get("data").unwrap_or(&reply);
        let entries = payload["issues"].as_array().ok_or(Failure::Unavailable)?;
        if entries.len() > 50 || issues.len() + entries.len() > PAGE_LIMIT * 50 { return Err(Failure::Limit); }
        for entry in entries {
            let id = opaque(&entry["id"], 200)?.to_owned();
            let key = entry["key"].as_str().ok_or(Failure::Unavailable)?.to_owned();
            let fields = &entry["fields"];
            let name = fields["summary"].as_str().ok_or(Failure::Unavailable)?.to_owned();
            let status = fields["status"]["name"].as_str().ok_or(Failure::Unavailable)?.to_owned();
            let assignee = if fields["assignee"].is_null() { String::new() } else { fields["assignee"]["accountId"].as_str().ok_or(Failure::Unavailable)?.to_owned() };
            issues.push(crate::team::JiraIssue { id, key, name, status, assignee });
        }
        let token = payload.get("nextPageToken").and_then(Value::as_str).filter(|value| !value.is_empty()).or_else(|| reply.get("nextPageToken").and_then(Value::as_str).filter(|value| !value.is_empty()));
        if let Some(token) = token {
            if token.len() > 1024 || !properties.contains_key("nextPageToken") { return Err(Failure::Limit); }
            args["nextPageToken"] = json!(token);
            continue;
        }
        let is_last = payload.get("isLast").and_then(Value::as_bool).or_else(|| reply.get("isLast").and_then(Value::as_bool));
        let total = payload.get("total").and_then(Value::as_u64).or_else(|| reply.get("total").and_then(Value::as_u64));
        if is_last == Some(false) || total.is_some_and(|total| total > issues.len() as u64) || (is_last.is_none() && total.is_none()) { return Err(Failure::Limit); }
        return Ok((link.origin, issues));
    }
    Err(Failure::Limit)
}

/**
 * Checks the dashboard or project on the cloud site identified by the read-only connection.
 */
pub(crate) async fn check_report(
    transport: &Transport,
    bearer: &str,
    link: &ReportLink,
) -> Result<String> {
    let mut mcp = Mcp {
        transport,
        bearer,
        id: 0,
        session: None,
        protocol: None,
    };
    mcp.initialize().await?;
    let sites = mcp.read(SITES_TOOL, json!({})).await?;
    let available = sites
        .as_array()
        .or_else(|| sites["resources"].as_array())
        .ok_or(Failure::Unavailable)?;
    let site = available
        .iter()
        .find(|site| {
            site["url"]
                .as_str()
                .is_some_and(|url| url.trim_end_matches('/') == link.origin)
        })
        .ok_or(Failure::Access)?;
    let cloud = opaque(
        site.get("id")
            .or_else(|| site.get("cloudId"))
            .ok_or(Failure::Unavailable)?,
        256,
    )?;
    let (tool, entries_key, missing) = match &link.target {
        ReportTarget::Dashboard(_) => (DASHBOARDS_TOOL, "dashboards", Failure::DashboardMissing),
        ReportTarget::Project(_) => (PROJECTS_TOOL, "projects", Failure::ProjectMissing),
    };
    let schema = mcp.report_schema(tool).await?;
    let properties = schema["properties"]
        .as_object()
        .ok_or(Failure::Unavailable)?;
    if !properties.contains_key("cloudId") {
        return Err(Failure::Unavailable);
    }
    let mut base_args = json!({"cloudId":cloud});
    if let ReportTarget::Project(key) = &link.target {
        if !properties.contains_key("query") {
            return Err(Failure::Unavailable);
        }
        base_args["query"] = json!(key);
        if properties.contains_key("action") {
            base_args["action"] = json!("browse");
        }
    }
    let supports_pages = properties.contains_key("startAt");
    let mut start_at = 0;
    for _ in 0..PAGE_LIMIT {
        let mut args = base_args.clone();
        if supports_pages {
            args["startAt"] = json!(start_at);
        }
        if properties.contains_key("maxResults") {
            args["maxResults"] = json!(PAGE_SIZE);
        }
        let result = mcp.read(tool, args).await?;
        let result = result.get("data").unwrap_or(&result);
        let entries = result
            .as_array()
            .or_else(|| result[entries_key].as_array())
            .or_else(|| result["values"].as_array())
            .ok_or(Failure::Unavailable)?;
        if let Some(entry) = entries.iter().find(|item| match &link.target {
            ReportTarget::Dashboard(id) => {
                item["id"]
                    .as_u64()
                    .or_else(|| item["id"].as_str().and_then(|id| id.parse().ok()))
                    == Some(*id)
            }
            ReportTarget::Project(key) => item["key"].as_str() == Some(key.as_str()),
        }) {
            let title = entry["name"]
                .as_str()
                .filter(|title| !title.trim().is_empty() && title.len() <= 512)
                .ok_or(Failure::Unavailable)?;
            return Ok(match link.target {
                ReportTarget::Dashboard(_) => title.to_owned(),
                ReportTarget::Project(_) => format!("{} Reports", title.trim()),
            });
        }
        start_at += entries.len();
        if !supports_pages
            || entries.is_empty()
            || result["isLast"] == true
            || result["total"]
                .as_u64()
                .is_some_and(|total| start_at as u64 >= total)
        {
            return Err(missing);
        }
    }
    Err(Failure::Limit)
}

#[cfg(test)]
mod tests {
    use super::challenge;

    /**
     * Checks the SHA-256 and unpadded base64url result against RFC 7636 Appendix B.
     */
    #[test]
    fn atlassian_pkce_matches_the_rfc_vector() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }
}
