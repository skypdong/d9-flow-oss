//! Saved run intake and validation without starting a worker process.

use crate::{agents::AgentConfiguration, domain::Workflow};
use axum::http::Uri;
use serde::{Deserialize, Serialize};

pub const RUN_FILE: &str = "runs.json";
pub const MAX_RUNS: usize = 1000;
pub const MAX_WORKERS: i32 = 3;
pub const MAX_TICKET: usize = 2048;
pub const MAX_TICKET_ID: usize = 120;
pub const MAX_TEXT: usize = 100_000;
pub const MAX_PROMPT: usize = 40_000;
pub const MAX_EVENTS: usize = 1000;
pub const NOT_STARTED: &str = "not-started";
pub const INTAKE: &str = "intake";
pub const REPOSITORY_PLAN_ONLY: &str = "Repository targets are saved for planning. Execution for this setup is unavailable.";
pub const RUNNER_MESSAGE: &str = "Run settings are saved. Runner integration is the next migration milestone; no worker has started.";
pub(crate) const MAX_REFERENCE: usize = 200;
const MAX_SCENARIOS: usize = 20;
const MAX_SCENARIO_TEXT: usize = 20_000;
const MAX_ACTIONS: usize = 2000;
const DEFAULT_ACTIONS: &str =
    "Navigation, inspection and non-destructive interactions using test data.";

/**
 * Carries the original standalone review and QA comparison/browser context.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct CheckOptions {
    /**
     * Working-tree, local-base or pull-request comparison chosen by the user.
     */
    pub change_source: String,
    /**
     * Local branch or commit used for the later source comparison.
     */
    pub base_ref: String,
    /**
     * GitHub pull request reference retained for later verification.
     */
    pub pull_request_url: String,
    /**
     * Code, browser or combined verification scope.
     */
    pub qa_kind: String,
    /**
     * Application URL supplied for later browser scenarios; saving never visits it.
     */
    pub app_url: String,
    /**
     * User-selected test environment for browser verification.
     */
    pub environment: String,
    /**
     * Bounded scenario lines including their expected outcomes.
     */
    pub scenarios: String,
    /**
     * User-defined boundary for later browser interactions.
     */
    pub allowed_actions: String,
}

/**
 * Retains the original working-tree/code defaults for older request payloads.
 */
impl Default for CheckOptions {
    /**
     * Supplies the original intake defaults when an older caller omits optional fields.
     */
    fn default() -> Self {
        Self {
            change_source: "WorkingTree".into(),
            base_ref: String::new(),
            pull_request_url: String::new(),
            qa_kind: "Code".into(),
            app_url: String::new(),
            environment: String::new(),
            scenarios: String::new(),
            allowed_actions: DEFAULT_ACTIONS.into(),
        }
    }
}

/**
 * Carries the user's planned branch and starting revision for one registered repository.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RepositoryTarget {
    pub repository_id: String,
    pub branch: String,
    pub starting_revision: String,
}

/**
 * Retains the repository's display name even when its catalog entry changes.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedRepositoryTarget {
    #[serde(flatten)]
    pub target: RepositoryTarget,
    pub repository_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub depends_on: Vec<crate::repositories::RepositoryDependency>,
}

/**
 * Selects a repository for one step in the saved workflow graph.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepRepository {
    pub step_id: String,
    pub repository_id: String,
}

/**
 * Identifies the upstream evidence a future cross-repository gate will require.
 */
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum RepositoryHandoffCondition {
    AfterVerification,
    AfterDeployment,
}

/**
 * Adds a condition to an existing directed connection between repository steps.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct RepositoryHandoff {
    pub from: String,
    pub to: String,
    pub condition: RepositoryHandoffCondition,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub environment: String,
}

/**
 * Captures repository assignments and handoff conditions as editable run intake.
 */
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase", deny_unknown_fields)]
pub struct RepositoryPlan {
    pub assignments: Vec<StepRepository>,
    pub handoffs: Vec<RepositoryHandoff>,
}

impl RepositoryPlan {
    /// Checks only saved plan structure. This never authorizes or verifies real execution.
    pub fn execution_plan_issues(&self, targets: &[SavedRepositoryTarget], workflow: Option<&Workflow>) -> Vec<String> {
        use std::collections::{BTreeMap, BTreeSet};
        let mut issues = Vec::new();
        if targets.is_empty() { return vec!["Select the repositories needed for this run.".into()]; }
        let Some(workflow) = workflow else { return vec!["Select a custom workflow with repository assignments.".into()]; };
        if self.clone().validate(targets, Some(workflow)).is_err() {
            return vec!["The saved repository plan is invalid. Review the workflow and assignments.".into()];
        }
        let assigned: BTreeMap<&str, &str> = self.assignments.iter().map(|item| (item.step_id.as_str(), item.repository_id.as_str())).collect();
        let executable: BTreeSet<&str> = workflow.steps.iter().filter(|step| matches!(step.kind.as_str(), "agent" | "custom")).map(|step| step.id.as_str()).collect();
        if executable.iter().any(|step| !assigned.contains_key(step)) {
            issues.push("Assign every work step to a selected repository.".into());
        }
        let gates: BTreeSet<(&str, &str)> = self.handoffs.iter().map(|gate| (gate.from.as_str(), gate.to.as_str())).collect();
        if workflow.connections.iter().any(|edge| matches!((assigned.get(edge.from.as_str()), assigned.get(edge.to.as_str())), (Some(from), Some(to)) if from != to) && !gates.contains(&(edge.from.as_str(), edge.to.as_str()))) {
            issues.push("Choose an explicit verification or deployment handoff for every direct cross-repository connection.".into());
        }
        // A review or other unassigned step must not hide a cross-repository transition.
        // Current handoffs can only attach to direct assigned-to-assigned edges, so
        // report these paths as unsupported instead of treating them as ready.
        let mut indirect_transition = false;
        for (start, source_repo) in &assigned {
            let mut pending: Vec<&str> = workflow.connections.iter().filter(|edge| edge.from == *start)
                .map(|edge| edge.to.as_str()).filter(|next| !assigned.contains_key(next)).collect();
            let mut visited = BTreeSet::new();
            while let Some(step) = pending.pop() {
                if !visited.insert(step) { continue; }
                for edge in workflow.connections.iter().filter(|edge| edge.from == step) {
                    match assigned.get(edge.to.as_str()) {
                        Some(target_repo) if target_repo != source_repo => indirect_transition = true,
                        Some(_) => {},
                        None => pending.push(edge.to.as_str()),
                    }
                }
            }
        }
        if indirect_transition {
            issues.push("A cross-repository transition passes through an unassigned step. This handoff cannot yet be verified for real execution.".into());
        }
        // Reviewed relationships point from a dependent to its prerequisite.
        // Require every assigned prerequisite task to precede every assigned
        // dependent task; otherwise scheduling could run a consumer too early.
        let follows = |from: &str, to: &str| {
            let mut pending = vec![from.to_owned()];
            let mut visited = BTreeSet::new();
            while let Some(step) = pending.pop() {
                if !visited.insert(step.clone()) { continue; }
                for edge in workflow.connections.iter().filter(|edge| edge.from == step) {
                    if edge.to == to { return true; }
                    pending.push(edge.to.clone());
                }
            }
            false
        };
        let dependency_order_missing = targets.iter().any(|dependent| {
            let dependent_steps: Vec<_> = assigned.iter().filter(|(step, repo)| executable.contains(*step) && **repo == dependent.target.repository_id).map(|(step, _)| *step).collect();
            dependent.depends_on.iter().any(|dependency| {
                let upstream_steps: Vec<_> = assigned.iter().filter(|(step, repo)| executable.contains(*step) && **repo == dependency.repository_id).map(|(step, _)| *step).collect();
                dependent_steps.iter().any(|consumer| upstream_steps.iter().any(|upstream| !follows(upstream, consumer)))
            })
        });
        if dependency_order_missing {
            issues.push("Connect prerequisite repository work before dependent repository work; the saved relationships are not reflected in the workflow order.".into());
        }
        if targets.iter().any(|item| {
            let revision = item.target.starting_revision.as_str();
            !matches!(revision.len(), 40 | 64) || !revision.bytes().all(|byte| byte.is_ascii_hexdigit())
        }) {
            issues.push("Pin each starting revision to a full Git commit ID; branch names and tags can move.".into());
        }
        issues
    }

    /**
     * Keeps older runs and their artifact fingerprints compatible.
     */
    pub fn is_empty(&self) -> bool {
        self.assignments.is_empty() && self.handoffs.is_empty()
    }

    /**
     * Binds the plan to selected repositories and the run's captured workflow graph.
     */
    pub fn validate(
        mut self,
        targets: &[SavedRepositoryTarget],
        workflow: Option<&Workflow>,
    ) -> Result<Self, String> {
        use std::collections::{BTreeMap, BTreeSet};

        if self.is_empty() {
            return Ok(self);
        }
        let workflow = workflow.filter(|_| !targets.is_empty())
            .ok_or("Select repository targets and a custom workflow to save step assignments.")?;
        if self.assignments.len() > crate::domain::MAX_STEPS
            || self.handoffs.len() > crate::domain::MAX_CONNECTIONS
        {
            return Err("The repository plan exceeds the workflow graph limits.".into());
        }
        let steps: BTreeSet<_> = workflow.steps.iter()
            .filter(|step| !matches!(step.kind.as_str(), "start" | "end"))
            .map(|step| step.id.as_str()).collect();
        let repositories: BTreeSet<_> = targets.iter().map(|saved| saved.target.repository_id.as_str()).collect();
        let mut assignments = BTreeMap::new();
        for assignment in &self.assignments {
            if !steps.contains(assignment.step_id.as_str())
                || !repositories.contains(assignment.repository_id.as_str())
                || assignments.insert(assignment.step_id.as_str(), assignment.repository_id.as_str()).is_some()
            {
                return Err("Assign each workflow step to at most one selected repository.".into());
            }
        }
        let connections: BTreeSet<_> = workflow.connections.iter()
            .map(|link| (link.from.as_str(), link.to.as_str())).collect();
        let mut configured = BTreeSet::new();
        for handoff in &mut self.handoffs {
            let edge = (handoff.from.as_str(), handoff.to.as_str());
            if !connections.contains(&edge) || !configured.insert(edge)
                || !matches!((assignments.get(edge.0), assignments.get(edge.1)), (Some(from), Some(to)) if from != to)
            {
                return Err("Choose one handoff per connection between steps assigned to different repositories.".into());
            }
            handoff.environment = handoff.environment.trim().into();
            match handoff.condition {
                RepositoryHandoffCondition::AfterDeployment
                    if handoff.environment.is_empty()
                        || handoff.environment.encode_utf16().count() > MAX_REFERENCE
                        || handoff.environment.chars().any(char::is_control) =>
                {
                    return Err("Enter a deployment environment for each After deployment handoff.".into());
                }
                RepositoryHandoffCondition::AfterVerification if !handoff.environment.is_empty() => {
                    return Err("Only an After deployment handoff accepts a deployment environment.".into());
                }
                _ => {}
            }
        }
        Ok(self)
    }
}

/**
 * Accepts existing intake field names while keeping execution actions separate.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunInput {
    /**
     * Jira or manual ticket intake source.
     */
    pub source: String,
    /**
     * Full Jira link or manual task identifier from the intake form.
     */
    pub ticket: String,
    /**
     * Legacy ticket-key alias retained for existing API callers.
     */
    pub ticket_id: String,
    /**
     * Saved repository identity which takes precedence over folder fallback.
     */
    pub repository_id: String,
    /**
     * Registered repository targets for a planning-only run.
     */
    pub repository_targets: Vec<RepositoryTarget>,
    pub repository_plan: RepositoryPlan,
    /// Explicitly refresh the reviewed relationship snapshot on an existing run.
    pub refresh_repository_relationships: bool,
    /**
     * Display hint for the chosen source project.
     */
    pub project_hint: String,
    /**
     * Canonical project folder constrained to the configured share.
     */
    pub project_root: String,
    /**
     * Per-run parallel worker limit; omission retains one worker.
     */
    pub max_concurrent_workers: i32,
    /// Optional implementation budget; older intakes retain their original bytes.
    pub max_fix_rounds: Option<i32>,
    /**
     * Effective execution mode, or requested standard Flow on intake.
     */
    pub mode: String,
    /**
     * Selected custom workflow identity, or empty for a standard Flow.
     */
    pub workflow_id: String,
    /**
     * Supplied ticket details preserved for artifact preview.
     */
    pub ticket_text: String,
    /**
     * Additional user instructions preserved with the intake.
     */
    pub custom_prompt: String,
    /**
     * Whether full-flow implementation requires artifact approval.
     */
    pub stop_before_code: bool,
    /**
     * Mode-specific source comparison and browser context.
     */
    pub check_options: CheckOptions,
}

/**
 * Keeps one worker and artifact approval as the initial intake preferences.
 */
impl Default for RunInput {
    /**
     * Supplies the original intake defaults when an older caller omits optional fields.
     */
    fn default() -> Self {
        Self {
            source: "Jira".into(),
            ticket: String::new(),
            ticket_id: String::new(),
            repository_id: String::new(),
            repository_targets: Vec::new(),
            repository_plan: RepositoryPlan::default(),
            refresh_repository_relationships: false,
            project_hint: String::new(),
            project_root: String::new(),
            max_concurrent_workers: 1,
            max_fix_rounds: None,
            mode: "FullFlow".into(),
            workflow_id: String::new(),
            ticket_text: String::new(),
            custom_prompt: String::new(),
            stop_before_code: true,
            check_options: CheckOptions::default(),
        }
    }
}

/**
 * Preserves omitted properties so partial updates cannot reset saved intake choices.
 */
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct RunPatch {
    /**
     * Optional optimistic concurrency token for the intake editor.
     */
    pub expected_updated_at: Option<String>,
    /**
     * Jira or manual ticket intake source.
     */
    pub source: Option<String>,
    /**
     * Full Jira link or manual task identifier from the intake form.
     */
    pub ticket: Option<String>,
    /**
     * Legacy ticket-key alias retained for existing API callers.
     */
    pub ticket_id: Option<String>,
    /**
     * Saved repository identity which takes precedence over folder fallback.
     */
    pub repository_id: Option<String>,
    /**
     * Replaces the target selection only when explicitly supplied.
     */
    pub repository_targets: Option<Vec<RepositoryTarget>>,
    pub repository_plan: Option<RepositoryPlan>,
    pub refresh_repository_relationships: Option<bool>,
    /**
     * Display hint for the chosen source project.
     */
    pub project_hint: Option<String>,
    /**
     * Canonical project folder constrained to the configured share.
     */
    pub project_root: Option<String>,
    /**
     * Per-run parallel worker limit; omission retains one worker.
     */
    pub max_concurrent_workers: Option<i32>,
    /// Replaces the implementation budget when supplied.
    pub max_fix_rounds: Option<i32>,
    /**
     * Effective execution mode, or requested standard Flow on intake.
     */
    pub mode: Option<String>,
    /**
     * Selected custom workflow identity, or empty for a standard Flow.
     */
    pub workflow_id: Option<String>,
    /**
     * Supplied ticket details preserved for artifact preview.
     */
    pub ticket_text: Option<String>,
    /**
     * Additional user instructions preserved with the intake.
     */
    pub custom_prompt: Option<String>,
    /**
     * Whether full-flow implementation requires artifact approval.
     */
    pub stop_before_code: Option<bool>,
    /**
     * Mode-specific source comparison and browser context.
     */
    pub check_options: Option<CheckOptions>,
}

/**
 * Stores immutable identity and captured definitions with editable inactive intake.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunRecord {
    /**
     * Immutable server-generated identity, independent of untrusted ticket text.
     */
    pub ticket_key: String,
    /**
     * Jira or manual ticket intake source.
     */
    pub source: String,
    /**
     * Validated source issue or task key shown to the user.
     */
    pub source_ticket_id: String,
    /**
     * Canonical Jira link retaining its source site.
     */
    pub ticket_url: String,
    /**
     * Whether standalone intake generated an optional task identity.
     */
    pub auto_ticket: bool,
    /**
     * Saved repository identity which takes precedence over folder fallback.
     */
    pub repository_id: String,
    /**
     * Saved repository metadata retained independently of later catalog edits.
     */
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub repository_targets: Vec<SavedRepositoryTarget>,
    #[serde(default, skip_serializing_if = "RepositoryPlan::is_empty")]
    pub repository_plan: RepositoryPlan,
    /**
     * Display hint for the chosen source project.
     */
    pub project_hint: String,
    /**
     * Canonical project folder constrained to the configured share.
     */
    pub project_root: String,
    /**
     * Per-run parallel worker limit; omission retains one worker.
     */
    pub max_concurrent_workers: i32,
    /// Absent for old runs; the effective implementation default is three.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_fix_rounds: Option<i32>,
    /**
     * Effective execution mode, or requested standard Flow on intake.
     */
    pub mode: String,
    /**
     * Previous standard Flow restored when custom workflow selection is cleared.
     */
    pub standard_mode: String,
    /**
     * Selected custom workflow identity, or empty for a standard Flow.
     */
    pub workflow_id: String,
    /**
     * Display name captured with the immutable workflow definition.
     */
    pub workflow_name: String,
    /**
     * Captured custom graph retained across unrelated intake edits.
     */
    pub workflow_snapshot: Option<Workflow>,
    /**
     * Captured agent instructions and execution preferences for this run.
     */
    pub agent_snapshot: Vec<AgentConfiguration>,
    /**
     * Supplied ticket details preserved for artifact preview.
     */
    pub ticket_text: String,
    /**
     * Additional user instructions preserved with the intake.
     */
    pub custom_prompt: String,
    /**
     * Whether full-flow implementation requires artifact approval.
     */
    pub stop_before_code: bool,
    /**
     * Mode-specific source comparison and browser context.
     */
    pub check_options: CheckOptions,
    /**
     * Server creation timestamp preserved across intake edits.
     */
    pub created_at: String,
    /**
     * Timestamp of the last committed intake mutation.
     */
    pub updated_at: String,
    /**
     * Bounded history of real intake changes; no synthetic worker output.
     */
    pub events: Vec<RunEvent>,
    /**
     * Durable owned simulation attempts; old intake catalogs deserialize without attempts.
     */
    #[serde(default)]
    pub executions: Vec<crate::runner::ExecutionAttempt>,
    /**
     * Independent monotonic artifact-review mutation version.
     */
    #[serde(default)]
    pub review_version: u64,
    /**
     * Catalog-published immutable review history and historical artifact acknowledgements.
     */
    #[serde(default)]
    pub review_revisions: Vec<crate::revisions::ReviewRevision>,
}

/**
 * Records actual intake mutations without inventing agent execution output.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunEvent {
    /**
     * Time at which the intake event was committed.
     */
    pub timestamp: String,
    /**
     * Description of the actual intake mutation.
     */
    pub message: String,
}

impl RunPatch {
    /**
     * Applies only supplied properties and retains ticket links and prior standard Flow.
     */
    pub fn apply(&self, old: &RunRecord) -> RunInput {
        RunInput {
            source: self
                .source
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| old.source.clone()),
            ticket: self
                .ticket
                .clone()
                .map(|value| {
                    if value.trim().is_empty() {
                        self.ticket_id.clone().unwrap_or(value)
                    } else {
                        value
                    }
                })
                .or_else(|| self.ticket_id.clone())
                .unwrap_or_else(|| {
                    if old.auto_ticket {
                        String::new()
                    } else if old.ticket_url.is_empty() {
                        old.source_ticket_id.clone()
                    } else {
                        old.ticket_url.clone()
                    }
                }),
            ticket_id: String::new(),
            repository_id: self
                .repository_id
                .clone()
                .unwrap_or_else(|| old.repository_id.clone()),
            repository_targets: self.repository_targets.clone().unwrap_or_else(|| {
                old.repository_targets.iter().map(|saved| saved.target.clone()).collect()
            }),
            repository_plan: self.repository_plan.clone().unwrap_or_else(|| {
                if self.workflow_id.as_ref().is_some_and(|id| id.trim() != old.workflow_id) {
                    RepositoryPlan::default()
                } else {
                    old.repository_plan.clone()
                }
            }),
            refresh_repository_relationships: self.refresh_repository_relationships.unwrap_or(false),
            project_hint: self
                .project_hint
                .clone()
                .unwrap_or_else(|| old.project_hint.clone()),
            project_root: self
                .project_root
                .clone()
                .unwrap_or_else(|| old.project_root.clone()),
            max_concurrent_workers: self
                .max_concurrent_workers
                .unwrap_or(old.max_concurrent_workers),
            max_fix_rounds: self.max_fix_rounds.or(old.max_fix_rounds),
            mode: self
                .mode
                .clone()
                .filter(|value| !value.is_empty())
                .unwrap_or_else(|| old.standard_mode.clone()),
            workflow_id: self
                .workflow_id
                .clone()
                .unwrap_or_else(|| old.workflow_id.clone()),
            ticket_text: self
                .ticket_text
                .clone()
                .unwrap_or_else(|| old.ticket_text.clone()),
            custom_prompt: self
                .custom_prompt
                .clone()
                .unwrap_or_else(|| old.custom_prompt.clone()),
            stop_before_code: self.stop_before_code.unwrap_or(old.stop_before_code),
            check_options: self
                .check_options
                .clone()
                .unwrap_or_else(|| old.check_options.clone()),
        }
    }
}

/**
 * Identifies standalone reporting flows whose ticket context is optional.
 */
pub fn standalone(mode: &str) -> bool {
    matches!(mode, "ReviewOnly" | "VerifyOnly")
}

/**
 * Validates an HTTP(S) location without making network requests or accepting user information.
 */
pub fn http_uri(value: &str) -> Result<Uri, String> {
    if value.len() > MAX_TICKET {
        return Err("The URL is too long.".into());
    }
    let without_fragment = value.split('#').next().unwrap_or_default();
    let uri: Uri = without_fragment
        .parse()
        .map_err(|_| "Enter an HTTP(S) URL without embedded credentials.")?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || uri.host().is_none()
        || uri
            .authority()
            .is_none_or(|authority| authority.as_str().contains('@'))
    {
        return Err("Enter an HTTP(S) URL without embedded credentials.".into());
    }
    Ok(uri)
}

/**
 * Derives a stable Jira-site comparison key without putting ticket text into a path.
 */
pub fn site_key(url: &str) -> String {
    http_uri(url)
        .ok()
        .map(|uri| {
            let scheme = uri.scheme_str().unwrap_or_default();
            let host = uri.host().unwrap_or_default().to_ascii_lowercase();
            match uri.port_u16() {
                Some(port)
                    if !((scheme == "http" && port == 80)
                        || (scheme == "https" && port == 443)) =>
                {
                    format!("{scheme}://{host}:{port}")
                }
                _ => format!("{scheme}://{host}"),
            }
        })
        .unwrap_or_default()
}

/**
 * Accepts the existing Jira project-key grammar without a new regular-expression dependency.
 */
fn jira_key(value: &str) -> bool {
    let Some((project, number)) = value.rsplit_once('-') else {
        return false;
    };
    project
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && project
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        && !number.is_empty()
        && number.bytes().all(|byte| byte.is_ascii_digit())
}

/**
 * Retains Jira browse/selectedIssue links and manual identifiers as intake data only.
 */
pub fn ticket(source: &str, value: &str) -> Result<(String, String), String> {
    let value = value.trim();
    if value.encode_utf16().count() > MAX_TICKET {
        return Err("Ticket must contain at most 2048 characters.".into());
    }
    if source == "Jira" && value.contains("://") {
        let uri = http_uri(value)?;
        let path = uri.path().trim_end_matches('/');
        let browse = path.to_ascii_lowercase().rfind("/browse/");
        let candidate = if let Some(index) = browse {
            &path[index + "/browse/".len()..]
        } else {
            let entries: Vec<_> = uri
                .query()
                .unwrap_or_default()
                .split('&')
                .filter_map(|pair| pair.split_once('='))
                .filter(|(key, _)| *key == "selectedIssue")
                .collect();
            if entries.len() != 1 {
                return Err(
                    "Use a Jira link containing /browse/APP-123 or selectedIssue=APP-123.".into(),
                );
            }
            entries[0].1
        };
        let key = candidate.to_ascii_uppercase();
        if key.len() > MAX_TICKET_ID || !jira_key(&key) {
            return Err("Enter a valid Jira issue key.".into());
        }
        let prefix = format!(
            "{}://{}",
            uri.scheme_str().unwrap_or_default(),
            uri.authority().unwrap()
        );
        let canonical = if let Some(index) = browse {
            format!("{prefix}{}/browse/{key}", &path[..index])
        } else {
            format!("{prefix}{}?selectedIssue={key}", uri.path())
        };
        return Ok((key, canonical));
    }
    let key = if source == "Jira" {
        value.to_ascii_uppercase()
    } else {
        value.to_owned()
    };
    if key.is_empty()
        || key.len() > MAX_TICKET_ID
        || (source == "Jira" && !jira_key(&key))
        || (source == "Manual"
            && (!key.as_bytes()[0].is_ascii_alphanumeric()
                || !key
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || b"._-".contains(&byte))))
    {
        return Err("Enter a valid Jira issue key or a manual task ID containing at most 120 letters, numbers, periods, underscores or hyphens.".into());
    }
    Ok((key, String::new()))
}

impl CheckOptions {
    /**
     * Applies the original mode-dependent comparison/browser requirements before persistence.
     */
    pub fn normalize(mut self, mode: &str) -> Result<Self, String> {
        if !standalone(mode) {
            return Ok(Self::default());
        }
        self.change_source = self.change_source.trim().into();
        self.qa_kind = if mode == "ReviewOnly" {
            "Code".into()
        } else {
            self.qa_kind.trim().into()
        };
        self.base_ref = self.base_ref.trim().into();
        self.pull_request_url = self.pull_request_url.trim().into();
        self.app_url = self.app_url.trim().into();
        self.environment = self.environment.trim().into();
        self.scenarios = self.scenarios.trim().into();
        self.allowed_actions = self.allowed_actions.trim().into();
        if !matches!(
            self.change_source.as_str(),
            "WorkingTree" | "Branch" | "PullRequest"
        ) || !matches!(self.qa_kind.as_str(), "Code" | "Browser" | "Both")
        {
            return Err("Choose a supported change source and QA check type.".into());
        }
        if !self.browser_only(mode) {
            if self.change_source == "Branch"
                && (self.base_ref.is_empty()
                    || self.base_ref.len() > MAX_REFERENCE
                    || self.base_ref.starts_with('-')
                    || self.base_ref.chars().any(char::is_whitespace))
            {
                return Err("Enter a locally available base branch or commit.".into());
            }
            if self.change_source == "PullRequest" {
                let uri = http_uri(&self.pull_request_url)?;
                let parts: Vec<_> = uri.path().trim_matches('/').split('/').collect();
                if uri.scheme_str() != Some("https")
                    || uri.host() != Some("github.com")
                    || parts.len() != 4
                    || parts[0].is_empty()
                    || parts[1].is_empty()
                    || parts[2] != "pull"
                    || !parts[3].starts_with(|character: char| matches!(character, '1'..='9'))
                    || !parts[3].bytes().all(|byte| byte.is_ascii_digit())
                {
                    return Err("Enter a github.com pull request URL, such as https://github.com/team/repo/pull/123.".into());
                }
            }
        }
        if mode == "VerifyOnly" && matches!(self.qa_kind.as_str(), "Browser" | "Both") {
            http_uri(&self.app_url)?;
            if self.environment.is_empty()
                || self.environment.encode_utf16().count() > MAX_REFERENCE
                || self.scenarios.is_empty()
                || self.scenarios.encode_utf16().count() > MAX_SCENARIO_TEXT
                || self
                    .scenarios
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .count()
                    > MAX_SCENARIOS
                || self.allowed_actions.is_empty()
                || self.allowed_actions.encode_utf16().count() > MAX_ACTIONS
            {
                return Err("Provide the target environment, up to 20 scenarios with expected results, and allowed browser actions.".into());
            }
        }
        Ok(self)
    }

    /**
     * Permits browser-only QA intake without a source repository.
     */
    pub fn browser_only(&self, mode: &str) -> bool {
        mode == "VerifyOnly" && self.qa_kind == "Browser"
    }
}

/**
 * Validates a bounded planned ref without resolving a branch, tag, or checkout.
 */
fn valid_repository_reference(value: &str) -> bool {
    !value.is_empty()
        && value.encode_utf16().count() <= MAX_REFERENCE
        && !value.starts_with('-')
        && !value.chars().any(|character| character.is_control() || character.is_whitespace())
}

/**
 * Validates portable intake and computes effective mode; the store resolves shared catalogs.
 */
pub fn normalize(mut input: RunInput) -> Result<RunInput, String> {
    input.source = match input.source.trim().to_ascii_lowercase().as_str() {
        "jira" => "Jira".into(),
        "manual" => "Manual".into(),
        _ => return Err("Choose Jira or Manual as the ticket source.".into()),
    };
    if !matches!(
        input.mode.as_str(),
        "FullFlow" | "AnalyzeOnly" | "ReviewOnly" | "VerifyOnly"
    ) {
        return Err("Choose a supported Flow.".into());
    }
    if !(1..=MAX_WORKERS).contains(&input.max_concurrent_workers) {
        return Err("Choose between 1 and 3 workers per run.".into());
    }
    if input.max_fix_rounds.is_some_and(|limit| !(2..=5).contains(&limit)) {
        return Err("Choose between 2 and 5 automatic fix rounds.".into());
    }
    if input.ticket_text.encode_utf16().count() > MAX_TEXT
        || input.custom_prompt.encode_utf16().count() > MAX_PROMPT
        || input.project_hint.encode_utf16().count() > MAX_REFERENCE
    {
        return Err("Run text exceeds the supported intake limits.".into());
    }
    input.workflow_id = input.workflow_id.trim().into();
    input.repository_id = input.repository_id.trim().into();
    input.project_root = input.project_root.trim().into();
    if !input.repository_targets.is_empty() && (!input.repository_id.is_empty() || !input.project_root.is_empty()) {
        return Err("Choose repository targets or a single project folder for this run.".into());
    }
    if input.repository_targets.len() > crate::repositories::MAX_REPOSITORIES {
        return Err("The run exceeds the repository catalog limit.".into());
    }
    let mut repository_ids = std::collections::BTreeSet::new();
    for target in &mut input.repository_targets {
        target.repository_id = target.repository_id.trim().into();
        target.branch = target.branch.trim().into();
        target.starting_revision = target.starting_revision.trim().into();
        if !crate::domain::valid_id(&target.repository_id) || !repository_ids.insert(target.repository_id.clone()) {
            return Err("Choose each registered repository at most once.".into());
        }
        if !valid_repository_reference(&target.branch) || !valid_repository_reference(&target.starting_revision) {
            return Err("Enter a branch and starting revision for each repository, without spaces or a leading hyphen.".into());
        }
    }
    if input.ticket.trim().is_empty() {
        input.ticket = input.ticket_id.trim().into();
    }
    let effective = if input.workflow_id.is_empty() {
        &input.mode
    } else {
        "AnalyzeOnly"
    };
    input.check_options = input.check_options.normalize(effective)?;
    if input.source == "Manual"
        && !standalone(effective)
        && input.ticket_text.trim().is_empty()
        && input.custom_prompt.trim().is_empty()
    {
        return Err("Provide manual ticket details or a custom prompt.".into());
    }
    input.stop_before_code = effective != "FullFlow" || input.stop_before_code;
    Ok(input)
}
