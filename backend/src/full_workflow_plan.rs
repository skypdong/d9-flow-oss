//! Model-free B3 preflight and plan approval for the standard Full workflow.

use crate::workflow_simulation::Status as TaskStatus;
use crate::{context_routing, run_files, runs::RunRecord, storage::StoreError, workflow_simulation};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{self, Write},
    path::Path,
};

pub(crate) const MODE: &str = "FullFlow";
const REPORT_PATH: &str = "analysis/b3-planning.json";
const PREFLIGHT_PATH: &str = "analysis/b3-preflight.md";
const PLAN_PATH: &str = "analysis/master-plan.md";
const APPROVAL_PATH: &str = "analysis/b3-plan-approval.json";
const HUMAN_REVIEW_PATH: &str = "analysis/b3-human-review.json";
const MAX_REVIEW_NOTES: usize = 2_000;
const STALE_HUMAN_REVIEW: &str =
    "The attempt or plan revision changed. Reopen the current run before reviewing.";
const HUMAN_REVIEW_NOT_READY: &str =
    "Human review requires a current run that is Ready for review.";
const HUMAN_REVIEW_RECORDED: &str = "A human review decision is already recorded for this attempt.";
const MISSING_REQUIREMENTS: &str = "Supply ticket details or a custom prompt, then simulate again. Offline preflight cannot fetch Jira.";
const MISSING_PLAN: &str =
    "The saved master plan is missing or changed. Simulate again to generate a new plan.";
const STALE: &str = "The plan or its inputs changed. Reopen the current plan before approving.";
const TASK_BUNDLE_VERSION: &str = "b3-task-plan-v1";
const CONTRACT_TASK: &str = "T001";
const GENERATOR_TASK: &str = "T002";
const PREVIEW_TASK: &str = "T003";
const FIXTURE_TASK: &str = "T004";
const VERIFICATION_TASK: &str = "T005";
const GENERATED_FAILURE_ACTION: &str = "b3-sample-failure";
const GENERATED_CANCELLATION_ACTION: &str = "b3-sample-cancellation";
const GENERATED_OUT_OF_SCOPE_ACTION: &str = "b3-sample-out-of-scope";
const GENERATED_FRONTEND_ONLY_ACTION: &str = "b3-sample-fe-only";
const GENERATED_CONTEXT_ROUTING_ACTION: &str = "b3-sample-context-routing";
const GENERATED_INTERRUPTION_HEADING: &str = "\n## Simulated interruption\n";
const CONTRACT_FILE: &str = "src/report_contract.rs";
const GENERATOR_FILE: &str = "src/report.rs";
const PREVIEW_FILE: &str = "src/report_preview.rs";
const FIXTURE_FILE: &str = "tests/fixtures/report.json";
const VERIFICATION_FILE: &str = "tests/report_workflow.rs";
const FRONTEND_FILE: &str = "frontend/src/Report.tsx";
const FRONTEND_TEST_FILE: &str = "frontend/src/Report.test.tsx";
const STALE_REVIEW_INTAKE: &str = "Run inputs changed. Simulate again before review.";
const VERIFY_INCOMPLETE: &str = "Final verification did not complete.";
const INVALID_REVIEW_RECEIPTS: &str = "Current verification receipts are missing or inconsistent.";
const PLAN_INTRO: &str = "# SAMPLE · B3 master plan

This generated plan uses example repository-relative paths. It does not assess the repository.

## Goal and scope
";
const DEFAULT_GOAL: &str =
    "Define a report contract, then implement and verify a report generator and preview.";
const FRONTEND_GOAL: &str = "Update the report UI using the existing API contract and schema.";
const PLAN_INVARIANTS: &str = "

## Invariants
A task may write only its owned files. Read-only files provide context.
Tasks that share a write target use separate batches. A blocking question stops implementation.

## Tasks and dependencies

";
const PLAN_CHECKS: &str = "## Acceptance criteria and verification
- AC1 — Generator and preview both follow the report contract. Review their checks against the shared contract.
- AC2 — Integration verification covers both outputs and the shared fixture. Confirm the final task depends on all three.
- Repository-specific checks await repository discovery. No checks were run.
";
const FRONTEND_CHECKS: &str = "## Acceptance criteria and verification
- AC1 — The report UI change uses the existing API response and data contract.
- AC2 — Final verification depends on the selected FE implementation step.
- The listed command is a simulated check. No repository checks were run.
";

#[derive(Clone, Copy, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum Status {
    Blocked,
    AwaitingApproval,
    Ready,
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Report {
    execution_id: String,
    status: Status,
    content_hash: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    tasks: Option<Vec<PlanTask>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    review_changes: Option<Vec<ReviewChange>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    verification_receipts: Vec<VerificationReceipt>,
}

/**
 * Separates prerequisite tasks from the files this task may write or read.
 */
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PlanTask {
    id: String,
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent_plan: Option<AgentDecision>,
    depends_on: Vec<String>,
    owned_files: Vec<String>,
    read_only_files: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    verification_commands: Vec<String>,
}

/**
 * Captures a planned implementation role and its justification in the approved bundle.
 */
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct AgentDecision {
    agent_id: String,
    required: bool,
    reason: String,
}

impl PlanTask {
    /**
     * Only an explicitly omitted implementation role is skipped.
     */
    fn is_skipped(&self) -> bool {
        self.agent_plan
            .as_ref()
            .is_some_and(|decision| !decision.required)
    }
}

/**
 * Builds an example fan-out and join with one intentionally shared write target.
 */
fn sample_tasks() -> Vec<PlanTask> {
    vec![
        PlanTask {
            id: CONTRACT_TASK.into(),
            title: "Define the report contract".into(),
            agent_plan: None,
            depends_on: vec![],
            owned_files: vec![CONTRACT_FILE.into()],
            read_only_files: vec!["docs/report-requirements.md".into()],
            verification_commands: Vec::new(),
        },
        PlanTask {
            id: GENERATOR_TASK.into(),
            title: "Implement the report generator".into(),
            agent_plan: None,
            depends_on: vec![CONTRACT_TASK.into()],
            owned_files: vec![GENERATOR_FILE.into(), FIXTURE_FILE.into()],
            read_only_files: vec![CONTRACT_FILE.into()],
            verification_commands: Vec::new(),
        },
        PlanTask {
            id: PREVIEW_TASK.into(),
            title: "Implement the report preview".into(),
            agent_plan: None,
            depends_on: vec![CONTRACT_TASK.into()],
            owned_files: vec![PREVIEW_FILE.into()],
            read_only_files: vec![CONTRACT_FILE.into()],
            verification_commands: Vec::new(),
        },
        PlanTask {
            id: FIXTURE_TASK.into(),
            title: "Update the shared report fixture".into(),
            agent_plan: None,
            depends_on: vec![CONTRACT_TASK.into()],
            owned_files: vec![FIXTURE_FILE.into()],
            read_only_files: vec![CONTRACT_FILE.into()],
            verification_commands: Vec::new(),
        },
        PlanTask {
            id: VERIFICATION_TASK.into(),
            title: "Verify report integration".into(),
            agent_plan: None,
            depends_on: vec![
                GENERATOR_TASK.into(),
                PREVIEW_TASK.into(),
                FIXTURE_TASK.into(),
            ],
            owned_files: vec![VERIFICATION_FILE.into()],
            read_only_files: vec![
                CONTRACT_FILE.into(),
                GENERATOR_FILE.into(),
                PREVIEW_FILE.into(),
                FIXTURE_FILE.into(),
            ],
            verification_commands: vec![
                "cargo test --locked --test report_workflow report_generator".into(),
                "cargo test --locked --test report_workflow report_preview".into(),
            ],
        },
    ]
}

/**
 * Builds a fixed Orchestrator example with one selected role and two omitted roles.
 */
fn frontend_sample_tasks() -> Vec<PlanTask> {
    let roles = [
        (
            GENERATOR_TASK,
            "FE implementation",
            "fe",
            true,
            "The report UI needs a frontend update.",
        ),
        (
            PREVIEW_TASK,
            "BE implementation",
            "be-db",
            false,
            "The existing API contract already supports the UI change.",
        ),
        (
            FIXTURE_TASK,
            "DB implementation",
            "db",
            false,
            "The change requires no database schema or data changes.",
        ),
    ];
    let mut tasks = vec![PlanTask {
        id: CONTRACT_TASK.into(),
        title: "Confirm frontend scope".into(),
        agent_plan: None,
        depends_on: Vec::new(),
        owned_files: Vec::new(),
        read_only_files: vec!["docs/report-requirements.md".into()],
        verification_commands: Vec::new(),
    }];
    tasks.extend(
        roles.map(|(id, title, agent_id, required, reason)| PlanTask {
            id: id.into(),
            title: title.into(),
            agent_plan: Some(AgentDecision {
                agent_id: agent_id.into(),
                required,
                reason: reason.into(),
            }),
            depends_on: vec![CONTRACT_TASK.into()],
            owned_files: if required {
                vec![FRONTEND_FILE.into()]
            } else {
                Vec::new()
            },
            read_only_files: Vec::new(),
            verification_commands: Vec::new(),
        }),
    );
    tasks.push(PlanTask {
        id: VERIFICATION_TASK.into(),
        title: "Verify frontend change".into(),
        agent_plan: None,
        depends_on: vec![GENERATOR_TASK.into()],
        owned_files: vec![FRONTEND_TEST_FILE.into()],
        read_only_files: vec![FRONTEND_FILE.into()],
        verification_commands: vec![
            "npm --prefix frontend run test -- --run src/Report.test.tsx".into(),
        ],
    });
    tasks
}

/**
 * Describes the simulated batches for the current task plan and worker limit.
 */
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TaskSchedule<'a> {
    worker_limit: usize,
    batches: Vec<Vec<&'a str>>,
    status: TaskStatus,
    task_statuses: BTreeMap<&'a str, TaskStatus>,
}

/**
 * Detects a common repository-relative file using the Windows case comparison for generated paths.
 */
fn overlap(left: &[String], right: &[String]) -> bool {
    left.iter()
        .any(|path| right.iter().any(|other| path.eq_ignore_ascii_case(other)))
}

/**
 * Allows shared reads while excluding simultaneous writes or reads of a file being written.
 */
fn compatible(left: &PlanTask, right: &PlanTask) -> bool {
    !overlap(&left.owned_files, &right.owned_files)
        && !overlap(&left.owned_files, &right.read_only_files)
        && !overlap(&right.owned_files, &left.read_only_files)
}

/**
 * Propagates a failed or cancelled prerequisite through pending descendants.
 */
fn block_dependents<'a>(tasks: &'a [PlanTask], statuses: &mut BTreeMap<&'a str, TaskStatus>) {
    loop {
        let mut changed = false;
        for task in tasks {
            if statuses[task.id.as_str()] == TaskStatus::NotStarted
                && task.depends_on.iter().any(|parent| {
                    matches!(
                        statuses[parent.as_str()],
                        TaskStatus::Failed | TaskStatus::Cancelled | TaskStatus::Blocked
                    )
                })
            {
                statuses.insert(&task.id, TaskStatus::Blocked);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

/**
 * Admits batches only after every prerequisite has succeeded.
 * An interruption finishes the admitted batch, blocks descendants, and stops later dispatch.
 */
fn task_schedule(
    tasks: &[PlanTask],
    worker_limit: usize,
    mut evaluate: impl FnMut(&str) -> TaskStatus,
) -> Option<TaskSchedule<'_>> {
    if !(1..=crate::domain::MAX_STEPS).contains(&tasks.len())
        || !(1..=crate::runs::MAX_WORKERS as usize).contains(&worker_limit)
    {
        return None;
    }
    let mut task_statuses: BTreeMap<_, _> = tasks
        .iter()
        .map(|task| {
            let status = if task.is_skipped() {
                TaskStatus::Skipped
            } else {
                TaskStatus::NotStarted
            };
            (task.id.as_str(), status)
        })
        .collect();
    if task_statuses.len() != tasks.len()
        || tasks.iter().any(|task| {
            task.depends_on.iter().any(|parent| {
                task_statuses
                    .get(parent.as_str())
                    .is_none_or(|status| !task.is_skipped() && *status == TaskStatus::Skipped)
            })
        })
    {
        return None;
    }

    let mut remaining = task_statuses
        .values()
        .filter(|&&status| status == TaskStatus::NotStarted)
        .count();
    let mut batches = Vec::new();
    let mut status = TaskStatus::Complete;
    while remaining > 0 {
        let ready = tasks.iter().enumerate().filter_map(|(index, task)| {
            (task_statuses[task.id.as_str()] == TaskStatus::NotStarted
                && task
                    .depends_on
                    .iter()
                    .all(|parent| task_statuses[parent.as_str()] == TaskStatus::Complete))
            .then_some(index)
        });
        let batch = workflow_simulation::select_batch(ready, worker_limit, |left, right| {
            compatible(&tasks[left], &tasks[right])
        });
        if batch.is_empty() {
            return None;
        }
        let mut ids = Vec::with_capacity(batch.len());
        for index in batch {
            let id = tasks[index].id.as_str();
            let result = evaluate(id);
            match result {
                TaskStatus::Complete => {}
                TaskStatus::Failed => status = TaskStatus::Failed,
                TaskStatus::Cancelled => {
                    if status == TaskStatus::Complete {
                        status = TaskStatus::Cancelled;
                    }
                }
                _ => return None,
            }
            task_statuses.insert(id, result);
            ids.push(id);
        }
        remaining -= ids.len();
        batches.push(ids);
        if status != TaskStatus::Complete {
            block_dependents(tasks, &mut task_statuses);
            break;
        }
    }
    Some(TaskSchedule {
        worker_limit,
        batches,
        status,
        task_statuses,
    })
}

/**
 * Formats literal identifiers or repo-relative paths for the plan preview.
 */
fn plan_items(items: &[String]) -> String {
    if items.is_empty() {
        return "None".into();
    }
    items
        .iter()
        .map(|item| format!("`{item}`"))
        .collect::<Vec<_>>()
        .join(", ")
}

/**
 * Renders the same task data that is stored in the attempt report.
 */
fn render_plan(tasks: &[PlanTask], frontend_only: bool) -> String {
    let mut plan = PLAN_INTRO.to_owned();
    plan.push_str(if frontend_only {
        FRONTEND_GOAL
    } else {
        DEFAULT_GOAL
    });
    plan.push_str(PLAN_INVARIANTS);
    for task in tasks {
        plan.push_str(&format!(
            "### {} · {}\n- Depends on {}\n- Owned files (write) {}\n- Read-only files {}\n\n",
            task.id,
            task.title,
            plan_items(&task.depends_on),
            plan_items(&task.owned_files),
            plan_items(&task.read_only_files),
        ));
        if let Some(decision) = &task.agent_plan {
            let status = if decision.required {
                "Required"
            } else {
                "Skipped"
            };
            plan.push_str(&format!(
                "Orchestrator decision · `{}` · {status}\n\n{}\n\n",
                decision.agent_id, decision.reason
            ));
        }
        if !task.verification_commands.is_empty() {
            plan.push_str(&format!(
                "Example verification commands (simulated only) {}\n\n",
                plan_items(&task.verification_commands),
            ));
        }
    }
    plan.push_str(if frontend_only {
        FRONTEND_CHECKS
    } else {
        PLAN_CHECKS
    });
    plan
}

/**
 * Binds new approvals to the preview and stored task data. Earlier plans keep their text-only digest.
 */
fn plan_digest(markdown: &str, tasks: Option<&[PlanTask]>) -> serde_json::Result<String> {
    let bytes = tasks
        .map(|tasks| serde_json::to_vec(&(TASK_BUNDLE_VERSION, markdown, tasks)))
        .transpose()?;
    Ok(crate::revisions::digest(
        bytes.as_deref().unwrap_or(markdown.as_bytes()),
    ))
}

/**
 * Binds a user's approval to the exact attempt and reviewed plan bundle.
 */
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ApprovalRequest {
    execution_id: String,
    content_hash: String,
}

/**
 * Saves the approval and any verification evidence in a single immutable artifact.
 */
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ApprovalReceipt {
    execution_id: String,
    content_hash: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    verification_receipts: Vec<VerificationReceipt>,
}

#[derive(Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum VerificationResult {
    SimulatedPass,
}

/**
 * Records one simulated command on the exact plan bundle identified by its SHA-256.
 */
#[derive(Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
struct VerificationReceipt {
    task_id: String,
    command: String,
    result: VerificationResult,
    revision: String,
}

/**
 * Records evidence only for verification commands whose task completed.
 */
fn completed_receipts(
    tasks: &[PlanTask],
    schedule: &TaskSchedule<'_>,
    revision: &str,
) -> Vec<VerificationReceipt> {
    tasks
        .iter()
        .filter(|task| schedule.task_statuses.get(task.id.as_str()) == Some(&TaskStatus::Complete))
        .flat_map(|task| {
            task.verification_commands
                .iter()
                .map(|command| VerificationReceipt {
                    task_id: task.id.clone(),
                    command: command.clone(),
                    result: VerificationResult::SimulatedPass,
                    revision: revision.into(),
                })
        })
        .collect()
}

/**
 * Describes one fixed generated result. No task ID or outcome comes from the request body.
 */
struct GeneratedInterruption {
    task_id: &'static str,
    outcome: TaskStatus,
    note: &'static str,
}

/**
 * Recognizes only the two supported offline interruption examples.
 */
fn generated_interruption(action: &str) -> Option<GeneratedInterruption> {
    match action {
        GENERATED_FAILURE_ACTION => Some(GeneratedInterruption {
            task_id: GENERATOR_TASK,
            outcome: TaskStatus::Failed,
            note: "T002 is set to fail in this generated sample.",
        }),
        GENERATED_CANCELLATION_ACTION => Some(GeneratedInterruption {
            task_id: PREVIEW_TASK,
            outcome: TaskStatus::Cancelled,
            note: "T003 is set to be cancelled in this generated sample.",
        }),
        _ => None,
    }
}

/**
 * Allows only fixed offline samples through the existing manual Full workflow boundary.
 */
pub(crate) fn is_generated_sample(action: &str) -> bool {
    generated_interruption(action).is_some()
        || matches!(
            action,
            GENERATED_OUT_OF_SCOPE_ACTION | GENERATED_FRONTEND_ONLY_ACTION | GENERATED_CONTEXT_ROUTING_ACTION
        )
}

/**
 * Chooses the fixed frontend-only fixture using the captured start action.
 */
fn frontend_only(record: &RunRecord) -> bool {
    record
        .executions
        .last()
        .is_some_and(|attempt| attempt.request.action == GENERATED_FRONTEND_ONLY_ACTION)
}

/**
 * Reads the immutable sample choice from the captured attempt.
 */
fn interruption_for_run(record: &RunRecord) -> Option<GeneratedInterruption> {
    generated_interruption(&record.executions.last()?.request.action)
}

/**
 * Associates an observed sample path with the task that changed it.
 */
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ReviewChange {
    task_id: String,
    path: String,
}

#[derive(PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum PreReviewStatus {
    ReadyForReview,
    Blocked,
}

/**
 * Summarizes the file ownership and verification evidence checks for a sample.
 */
#[derive(Serialize)]
struct PreReview {
    status: PreReviewStatus,
    issues: Vec<String>,
}

impl PreReview {
    /**
     * Explains why an attempt cannot advance when a prerequisite is absent.
     */
    fn blocked(issue: &str) -> Self {
        Self {
            status: PreReviewStatus::Blocked,
            issues: vec![issue.into()],
        }
    }
}

/**
 * Records the generated candidate diff independently of the approved write scopes.
 */
fn sample_review_changes(record: &RunRecord) -> Vec<ReviewChange> {
    let mut changes = if frontend_only(record) {
        vec![
            (GENERATOR_TASK, FRONTEND_FILE),
            (VERIFICATION_TASK, FRONTEND_TEST_FILE),
        ]
    } else {
        vec![
            (CONTRACT_TASK, CONTRACT_FILE),
            (GENERATOR_TASK, GENERATOR_FILE),
            (PREVIEW_TASK, PREVIEW_FILE),
            (FIXTURE_TASK, FIXTURE_FILE),
            (VERIFICATION_TASK, VERIFICATION_FILE),
        ]
    };
    if record
        .executions
        .last()
        .is_some_and(|attempt| attempt.request.action == GENERATED_OUT_OF_SCOPE_ACTION)
    {
        changes.push((GENERATOR_TASK, PREVIEW_FILE));
    }
    changes
        .into_iter()
        .map(|(task_id, path)| ReviewChange {
            task_id: task_id.into(),
            path: path.into(),
        })
        .collect()
}

/**
 * Requires final verification, per-task write ownership, and receipts for the current revision.
 */
fn check_pre_review(
    tasks: &[PlanTask],
    changes: &[ReviewChange],
    schedule: &TaskSchedule<'_>,
    revision: &str,
    stored: &[VerificationReceipt],
    expected: &[VerificationReceipt],
) -> PreReview {
    if schedule.task_statuses.get(VERIFICATION_TASK) != Some(&TaskStatus::Complete) {
        return PreReview::blocked(VERIFY_INCOMPLETE);
    }
    let mut issues: Vec<_> = changes
        .iter()
        .filter(|change| {
            !tasks.iter().any(|task| {
                task.id == change.task_id
                    && overlap(std::slice::from_ref(&change.path), &task.owned_files)
            })
        })
        .map(|change| {
            format!(
                "{} changed {} outside its approved write scope.",
                change.task_id, change.path
            )
        })
        .collect();
    if let Some(stale) = stored.iter().find(|receipt| receipt.revision != revision) {
        issues.push(format!(
            "Receipt for {} belongs to a different plan revision.",
            stale.command
        ));
    } else if expected.is_empty() || stored != expected {
        issues.push(INVALID_REVIEW_RECEIPTS.into());
    }
    let status = if issues.is_empty() {
        PreReviewStatus::ReadyForReview
    } else {
        PreReviewStatus::Blocked
    };
    PreReview { status, issues }
}

/**
 * Selects the standard Full workflow without taking over saved custom workflows.
 */
pub(crate) fn selected(run: &RunRecord) -> bool {
    run.workflow_id.is_empty() && run.mode == MODE
}

/**
 * Generates bounded, labelled samples without reading source files or invoking tools.
 */
pub(crate) fn run(data: &Path, record: &RunRecord, execution_id: &str) -> io::Result<&'static str> {
    let blocked = record.ticket_text.trim().is_empty() && record.custom_prompt.trim().is_empty();
    let status = if blocked {
        Status::Blocked
    } else if record.stop_before_code {
        Status::AwaitingApproval
    } else {
        Status::Ready
    };
    let input = if blocked {
        MISSING_REQUIREMENTS
    } else {
        "Saved requirements or a custom prompt are available."
    };
    let frontend = frontend_only(record);
    let context_routing_sample = !blocked
        && record
            .executions
            .last()
            .is_some_and(|attempt| attempt.request.action == GENERATED_CONTEXT_ROUTING_ACTION);
    let tasks = (!blocked).then(|| {
        if frontend {
            frontend_sample_tasks()
        } else {
            sample_tasks()
        }
    });
    let plan = tasks.as_deref().map(|tasks| {
        let mut plan = render_plan(tasks, frontend);
        if let Some(sample) = interruption_for_run(record) {
            plan.push_str(GENERATED_INTERRUPTION_HEADING);
            plan.push_str(sample.note);
            plan.push('\n');
        }
        plan
    });
    let content_hash = plan
        .as_deref()
        .map(|plan| plan_digest(plan, tasks.as_deref()))
        .transpose()?;
    let verification_receipts = match (status, tasks.as_deref(), content_hash.as_deref()) {
        (Status::Ready, Some(tasks), Some(revision)) => simulated_receipts(record, tasks, revision),
        _ => Vec::new(),
    };
    let report = Report {
        execution_id: execution_id.into(),
        status,
        content_hash,
        tasks,
        review_changes: (!blocked).then(|| sample_review_changes(record)),
        verification_receipts,
    };
    workflow_simulation::publish(data, record, execution_id, |folder| {
        fs::create_dir(folder.join("analysis"))?;
        fs::write(
            folder.join(PREFLIGHT_PATH),
            format!(
                "# SAMPLE · B3 Preflight\n\n{input}\n\nRepository revision, worktree status, and project checks were not inspected in this offline simulation.\n"
            ),
        )?;
        if let Some(plan) = &plan {
            fs::write(folder.join(PLAN_PATH), plan)?;
        }
        if context_routing_sample {
            fs::write(
                folder.join(context_routing::ARTIFACT_PATH),
                context_routing::sample_artifact(execution_id)?,
            )?;
        }
        fs::write(
            folder.join(REPORT_PATH),
            serde_json::to_vec_pretty(&report)?,
        )
    })?;
    Ok(match status {
        Status::Blocked => {
            "Full workflow paused at B3 Preflight. Resolve the blocker in Run Details."
        }
        Status::AwaitingApproval => {
            "Full workflow paused for B3 plan approval. No implementation ran."
        }
        Status::Ready => "B3 plan sample is ready. No implementation ran.",
    })
}

/**
 * Reads a bounded, attempt-scoped text artifact through the existing preview rules.
 */
fn contents(data: &Path, record: &RunRecord, path: &str) -> Option<String> {
    let file = run_files::read(data, record, path).ok()?;
    (file.readable && !file.truncated).then_some(file.content)
}

/**
 * Loads planning metadata only for the most recent, completed offline attempt.
 */
fn report(data: &Path, record: &RunRecord) -> Option<Report> {
    let attempt = record.executions.last()?;
    if !attempt.execution.is_workflow_simulation() || attempt.execution.state != "completed" {
        return None;
    }
    let report: Report = serde_json::from_str(&contents(data, record, REPORT_PATH)?).ok()?;
    (report.execution_id == attempt.execution.execution_id).then_some(report)
}

/**
 * Checks that the intake still matches the completed attempt.
 */
fn current(record: &RunRecord) -> bool {
    selected(record)
        && record
            .executions
            .last()
            .is_some_and(|attempt| attempt.request.expected_updated_at == record.updated_at)
}

/**
 * Checks the approval digest against the bounded preview and its captured task data.
 */
fn plan_hash<'a>(data: &Path, record: &RunRecord, report: &'a Report) -> Option<&'a str> {
    let expected = report.content_hash.as_deref()?;
    let markup = contents(data, record, PLAN_PATH)?;
    let preview_note = markup
        .rsplit_once(GENERATED_INTERRUPTION_HEADING)
        .map(|(_, note)| note.trim_end());
    if preview_note != interruption_for_run(record).map(|sample| sample.note) {
        return None;
    }
    let actual = plan_digest(&markup, report.tasks.as_deref()).ok()?;
    (expected == actual).then_some(expected)
}

/**
 * Provides the captured generated outcome for both scheduling and receipt generation.
 */
fn simulated_outcome(record: &RunRecord) -> impl FnMut(&str) -> TaskStatus {
    let sample = interruption_for_run(record);
    move |id| {
        sample
            .as_ref()
            .filter(|sample| sample.task_id == id)
            .map_or(TaskStatus::Complete, |sample| sample.outcome)
    }
}

/**
 * Builds durable evidence for an eligible sample without invoking its example commands.
 */
fn simulated_receipts(
    record: &RunRecord,
    tasks: &[PlanTask],
    revision: &str,
) -> Vec<VerificationReceipt> {
    task_schedule(
        tasks,
        record.max_concurrent_workers as usize,
        simulated_outcome(record),
    )
    .map_or_else(Vec::new, |schedule| {
        completed_receipts(tasks, &schedule, revision)
    })
}

/**
 * Exposes the blocker, current approval status, and eligible simulated schedule in Run Details.
 */
pub(crate) fn projection(data: &Path, record: &RunRecord) -> Option<Value> {
    project_schedule(data, record, simulated_outcome(record))
}

/**
 * Keeps plan evidence and review eligibility together for reads and decision writes.
 */
struct PlanAssessment<'a> {
    hash: Option<&'a str>,
    current: bool,
    approved: bool,
    schedule: Option<TaskSchedule<'a>>,
    receipts: Vec<VerificationReceipt>,
    pre_review: Option<PreReview>,
}

impl PlanAssessment<'_> {
    /**
     * Reports whether the current attempt may receive a human review decision.
     */
    fn ready_for_review(&self) -> bool {
        self.pre_review
            .as_ref()
            .is_some_and(|gate| gate.status == PreReviewStatus::ReadyForReview)
    }
}

/**
 * Applies simulated outcomes only to a current sample plan that cleared its approval policy.
 */
fn assess_plan<'a>(
    data: &Path,
    record: &RunRecord,
    report: &'a Report,
    evaluate: impl FnMut(&str) -> TaskStatus,
) -> PlanAssessment<'a> {
    let hash = plan_hash(data, record, report);
    let current = current(record);
    let approval = contents(data, record, APPROVAL_PATH)
        .and_then(|value| serde_json::from_str::<ApprovalReceipt>(&value).ok())
        .filter(|receipt| {
            current
                && receipt.execution_id == report.execution_id
                && Some(receipt.content_hash.as_str()) == hash
        });
    let approved = approval.is_some();
    let tasks = hash.and(report.tasks.as_deref());
    let schedule = if current && (approved || report.status == Status::Ready) {
        tasks.and_then(|tasks| {
            task_schedule(tasks, record.max_concurrent_workers as usize, evaluate)
        })
    } else {
        None
    };
    let stored_receipts = approval
        .as_ref()
        .map_or(&report.verification_receipts, |receipt| {
            &receipt.verification_receipts
        });
    let expected_receipts = match (tasks, schedule.as_ref(), hash) {
        (Some(tasks), Some(schedule), Some(revision)) => {
            completed_receipts(tasks, schedule, revision)
        }
        _ => Vec::new(),
    };
    let pre_review = report.review_changes.as_deref().and_then(|changes| {
        if !current {
            return Some(PreReview::blocked(STALE_REVIEW_INTAKE));
        }
        let Some(revision) = hash else {
            return Some(PreReview::blocked(MISSING_PLAN));
        };
        Some(check_pre_review(
            tasks?,
            changes,
            schedule.as_ref()?,
            revision,
            stored_receipts,
            &expected_receipts,
        ))
    });
    let receipts = if *stored_receipts == expected_receipts {
        expected_receipts
    } else {
        Vec::new()
    };
    PlanAssessment {
        hash,
        current,
        approved,
        schedule,
        receipts,
        pre_review,
    }
}

/**
 * Exposes the schedule and only the decision for the currently eligible attempt and plan.
 */
fn project_schedule(
    data: &Path,
    record: &RunRecord,
    evaluate: impl FnMut(&str) -> TaskStatus,
) -> Option<Value> {
    let report = report(data, record)?;
    let assessment = assess_plan(data, record, &report, evaluate);
    let saved_review = assessment
        .ready_for_review()
        .then(|| contents(data, record, HUMAN_REVIEW_PATH))
        .flatten();
    let human_review = saved_review
        .as_deref()
        .and_then(|value| serde_json::from_str::<HumanReviewRequest>(value).ok())
        .filter(|review| {
            review.execution_id == report.execution_id
                && Some(review.content_hash.as_str()) == assessment.hash
        });
    let blocker = if report.status == Status::Blocked {
        Some(MISSING_REQUIREMENTS)
    } else {
        assessment.hash.is_none().then_some(MISSING_PLAN)
    };
    let status = if blocker.is_some() {
        json!(Status::Blocked)
    } else if assessment.approved {
        json!("approved")
    } else {
        json!(report.status)
    };
    Some(json!({
        "executionId": report.execution_id,
        "status": status,
        "blocker": blocker,
        "preflightPath": PREFLIGHT_PATH,
        "planPath": assessment.hash.map(|_| PLAN_PATH),
        "contentHash": assessment.hash,
        "tasks": assessment.hash.and(report.tasks.as_deref()).unwrap_or_default(),
        "schedule": assessment.schedule,
        "verificationReceipts": assessment.receipts,
        "preReview": assessment.pre_review,
        "canApprove": assessment.current && !assessment.approved && report.status == Status::AwaitingApproval && assessment.hash.is_some(),
        "humanReview": human_review,
        "canReview": assessment.ready_for_review() && saved_review.is_none()
    }))
}

/**
 * Publishes an idempotent receipt for the unchanged plan. This conveys no execution authority.
 */
pub(crate) fn approve(
    data: &Path,
    record: &RunRecord,
    request: ApprovalRequest,
) -> Result<(), StoreError> {
    let conflict = || StoreError::Conflict(STALE.into());
    let report = report(data, record).ok_or_else(conflict)?;
    if !current(record)
        || report.execution_id != request.execution_id
        || report.status != Status::AwaitingApproval
        || plan_hash(data, record, &report) != Some(request.content_hash.as_str())
    {
        return Err(conflict());
    }
    if let Some(value) = contents(data, record, APPROVAL_PATH) {
        return if serde_json::from_str::<ApprovalReceipt>(&value).is_ok_and(|receipt| {
            receipt.execution_id == request.execution_id
                && receipt.content_hash == request.content_hash
        }) {
            Ok(())
        } else {
            Err(conflict())
        };
    }
    let root = run_files::output_root(data, record).ok_or_else(conflict)?;
    let verification_receipts = simulated_receipts(
        record,
        report.tasks.as_deref().unwrap_or_default(),
        &request.content_hash,
    );
    let receipt = ApprovalReceipt {
        execution_id: request.execution_id,
        content_hash: request.content_hash,
        verification_receipts,
    };
    write_receipt(&root, APPROVAL_PATH, &receipt, STALE)
}

#[derive(Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum HumanReviewDecision {
    Approved,
    ChangesRequested,
}

/**
 * Captures one human decision for the exact completed attempt and plan digest.
 */
#[derive(Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct HumanReviewRequest {
    execution_id: String,
    content_hash: String,
    decision: HumanReviewDecision,
    #[serde(default)]
    notes: String,
}

/**
 * Rechecks the pre-review gate under the run catalog lock before saving an offline decision.
 */
pub(crate) fn record_human_review(
    data: &Path,
    record: &RunRecord,
    request: HumanReviewRequest,
) -> Result<(), StoreError> {
    if request.notes.encode_utf16().count() > MAX_REVIEW_NOTES {
        return Err(StoreError::Invalid(format!(
            "Review notes are limited to {MAX_REVIEW_NOTES} characters."
        )));
    }
    let stale = || StoreError::Conflict(STALE_HUMAN_REVIEW.into());
    let report = report(data, record).ok_or_else(stale)?;
    if report.execution_id != request.execution_id || !current(record) {
        return Err(stale());
    }
    let assessment = assess_plan(data, record, &report, simulated_outcome(record));
    if assessment.hash != Some(request.content_hash.as_str()) {
        return Err(stale());
    }
    if !assessment.ready_for_review() {
        return Err(StoreError::Conflict(HUMAN_REVIEW_NOT_READY.into()));
    }
    if let Some(value) = contents(data, record, HUMAN_REVIEW_PATH) {
        return if serde_json::from_str::<HumanReviewRequest>(&value)
            .is_ok_and(|saved| saved == request)
        {
            Ok(())
        } else {
            Err(StoreError::Conflict(HUMAN_REVIEW_RECORDED.into()))
        };
    }
    let root = run_files::output_root(data, record).ok_or_else(stale)?;
    write_receipt(&root, HUMAN_REVIEW_PATH, &request, HUMAN_REVIEW_RECORDED)
}

/**
 * Publishes a single immutable JSON receipt in its attempt directory.
 */
fn write_receipt(
    root: &Path,
    path: &str,
    receipt: &impl Serialize,
    conflict: &str,
) -> Result<(), StoreError> {
    let mut pending = tempfile::NamedTempFile::new_in(root).map_err(|_| StoreError::Unavailable)?;
    serde_json::to_writer(&mut pending, receipt).map_err(|_| StoreError::Unavailable)?;
    pending
        .write_all(b"\n")
        .map_err(|_| StoreError::Unavailable)?;
    pending
        .as_file()
        .sync_all()
        .map_err(|_| StoreError::Unavailable)?;
    pending
        .persist_noclobber(root.join(path))
        .map_err(|error| {
            if error.error.kind() == io::ErrorKind::AlreadyExists {
                StoreError::Conflict(conflict.into())
            } else {
                StoreError::Unavailable
            }
        })?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /**
     * A task marked Skipped cannot satisfy a required task's prerequisite.
     */
    #[test]
    fn schedule_rejects_a_skipped_required_prerequisite() {
        let mut tasks = frontend_sample_tasks();
        let verification = tasks
            .iter_mut()
            .find(|task| task.id == VERIFICATION_TASK)
            .unwrap();
        verification.depends_on.push(PREVIEW_TASK.into());
        assert!(task_schedule(&tasks, 3, |_| TaskStatus::Complete).is_none());
    }

    /**
     * Conflicting paths serialize even when a worker slot is free, and read/read can share a batch.
     */
    #[test]
    fn schedule_defers_writes_and_waits_for_the_join() {
        let mut tasks = sample_tasks();
        tasks[3].owned_files[0] = FIXTURE_FILE.to_ascii_uppercase();
        let schedule = task_schedule(&tasks, 3, |_| TaskStatus::Complete).unwrap();
        assert_eq!(
            schedule.batches,
            [
                vec!["T001"],
                vec!["T002", "T003"],
                vec!["T004"],
                vec!["T005"]
            ]
        );

        tasks[1].owned_files.pop();
        tasks[1].read_only_files.push(FIXTURE_FILE.into());
        assert_eq!(
            task_schedule(&tasks, 3, |_| TaskStatus::Complete)
                .unwrap()
                .batches,
            [
                vec!["T001"],
                vec!["T002", "T003"],
                vec!["T004"],
                vec!["T005"]
            ]
        );

        tasks[0].depends_on.push(VERIFICATION_TASK.into());
        assert!(task_schedule(&tasks, 3, |_| TaskStatus::Complete).is_none());
        tasks[0].depends_on[0] = "missing".into();
        assert!(task_schedule(&tasks, 3, |_| TaskStatus::Complete).is_none());
    }

    /**
     * Uses ordinary generated and approved Full workflow attempts to exercise synthetic interruptions.
     */
    #[test]
    fn generated_runs_block_dependents_after_failure_or_cancellation() {
        use crate::{
            api::AppState,
            config::Config,
            runner::{RunnerSettings, RunnerSupervisor, StartRequest},
            storage::Store,
        };
        use std::sync::Arc;

        let data = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(data.path()).unwrap());
        let runner = RunnerSupervisor::new(
            store.clone(),
            RunnerSettings {
                workflow_simulation_enabled: true,
                ..RunnerSettings::default()
            },
        );
        let _app = AppState::new(
            Config {
                api_port: crate::config::DEFAULT_API_PORT,
                frontend_port: crate::config::DEFAULT_FRONTEND_PORT,
                data_dir: data.path().into(),
                repository_root: None,
            },
            store.clone(),
        )
        .with_runner(runner.clone());
        let runtime = runner.runtime();
        assert_eq!(runtime["analysisAvailable"], false);
        assert_eq!(runtime["implementationAvailable"], false);
        assert_eq!(runtime["liveExecutionAvailable"], false);

        for (name, result) in [
            ("FAILED", TaskStatus::Failed),
            ("CANCELLED", TaskStatus::Cancelled),
        ] {
            for interrupted in [CONTRACT_TASK, GENERATOR_TASK, PREVIEW_TASK] {
                let ticket = format!("B3-{name}-{interrupted}");
                let created = store.create_run(serde_json::from_value(json!({
                    "source": "Manual", "ticket": ticket, "ticketText": "Generated B3 interruption fixture",
                    "mode": MODE, "maxConcurrentWorkers": 3, "stopBeforeCode": true,
                })).unwrap()).unwrap();
                let key = created["ticketKey"].as_str().unwrap();
                let started = runner
                    .start(
                        key,
                        StartRequest {
                            action: "analyze".into(),
                            dry_run: true,
                            confirm_code_changes: false,
                            expected_updated_at: created["updatedAt"].as_str().unwrap().into(),
                            request_id: format!("generated-{ticket}"),
                        },
                    )
                    .unwrap();
                let execution_id = started["executionId"].as_str().unwrap();
                assert_eq!(started["dryRun"], true);
                let plan = &started["run"]["fullWorkflowPlan"];
                let record = store.run_record(key).unwrap();
                let waiting = project_schedule(data.path(), &record, |_| {
                    panic!("Plan still requires approval")
                })
                .unwrap();
                assert!(waiting["schedule"].is_null());
                store
                    .approve_workflow_plan(
                        key,
                        ApprovalRequest {
                            execution_id: execution_id.into(),
                            content_hash: plan["contentHash"].as_str().unwrap().into(),
                        },
                    )
                    .unwrap();

                let record = store.run_record(key).unwrap();
                let completed = project_schedule(data.path(), &record, |id| {
                    assert_ne!(
                        id, VERIFICATION_TASK,
                        "Final verification must never be admitted"
                    );
                    if id == interrupted {
                        result
                    } else {
                        TaskStatus::Complete
                    }
                })
                .unwrap();
                assert_eq!(completed["status"], "approved");
                let schedule = &completed["schedule"];
                assert_eq!(schedule["status"], json!(result));
                let statuses = &schedule["taskStatuses"];
                assert_eq!(statuses[interrupted], json!(result));
                assert_eq!(statuses[VERIFICATION_TASK], "blocked");
                if interrupted == CONTRACT_TASK {
                    assert_eq!(schedule["batches"], json!([[CONTRACT_TASK]]));
                    for id in [GENERATOR_TASK, PREVIEW_TASK, FIXTURE_TASK] {
                        assert_eq!(statuses[id], "blocked");
                    }
                } else {
                    assert_eq!(
                        schedule["batches"],
                        json!([[CONTRACT_TASK], [GENERATOR_TASK, PREVIEW_TASK]])
                    );
                    let peer = if interrupted == GENERATOR_TASK {
                        PREVIEW_TASK
                    } else {
                        GENERATOR_TASK
                    };
                    assert_eq!(statuses[peer], "complete");
                    assert_eq!(statuses[FIXTURE_TASK], "not-started");
                }
                println!(
                    "B3_INTERRUPTION {ticket} task={} outcome={name} verification=blocked batches={}",
                    interrupted, schedule["batches"]
                );
            }
        }
    }

    /**
     * An approved generated run cannot reuse successful receipts from a different plan bundle.
     */
    #[test]
    fn pre_review_blocks_receipts_from_an_earlier_plan_revision() {
        use crate::{
            api::AppState,
            config::Config,
            runner::{RunnerSettings, RunnerSupervisor, StartRequest},
            storage::Store,
        };
        use std::sync::Arc;

        let data = tempfile::tempdir().unwrap();
        let store = Arc::new(Store::open(data.path()).unwrap());
        let runner = RunnerSupervisor::new(
            store.clone(),
            RunnerSettings {
                workflow_simulation_enabled: true,
                ..RunnerSettings::default()
            },
        );
        let _app = AppState::new(
            Config {
                api_port: crate::config::DEFAULT_API_PORT,
                frontend_port: crate::config::DEFAULT_FRONTEND_PORT,
                data_dir: data.path().into(),
                repository_root: None,
            },
            store.clone(),
        )
        .with_runner(runner.clone());
        let created = store.create_run(serde_json::from_value(json!({
            "source": "Manual", "ticket": "B3-STALE-RECEIPTS", "ticketText": "Generated pre-review fixture.",
            "mode": MODE, "maxConcurrentWorkers": 3, "stopBeforeCode": true,
        })).unwrap()).unwrap();
        let key = created["ticketKey"].as_str().unwrap();
        let started = runner
            .start(
                key,
                StartRequest {
                    action: "analyze".into(),
                    dry_run: true,
                    confirm_code_changes: false,
                    expected_updated_at: created["updatedAt"].as_str().unwrap().into(),
                    request_id: "generated-stale-receipts".into(),
                },
            )
            .unwrap();
        let execution_id = started["executionId"].as_str().unwrap();
        let revision = started["run"]["fullWorkflowPlan"]["contentHash"]
            .as_str()
            .unwrap();
        store
            .approve_workflow_plan(
                key,
                ApprovalRequest {
                    execution_id: execution_id.into(),
                    content_hash: revision.into(),
                },
            )
            .unwrap();
        let record = store.run_record(key).unwrap();
        let ready = projection(data.path(), &record).unwrap();
        assert_eq!(
            ready["preReview"],
            json!({"status": "ready-for-review", "issues": []})
        );

        let mut earlier_tasks = sample_tasks();
        earlier_tasks[0]
            .read_only_files
            .push("docs/earlier-requirements.md".into());
        let earlier_revision =
            plan_digest(&render_plan(&earlier_tasks, false), Some(&earlier_tasks)).unwrap();
        assert_ne!(earlier_revision, revision);
        let earlier_schedule = task_schedule(&earlier_tasks, 3, |_| TaskStatus::Complete).unwrap();
        let approval_path = run_files::output_root(data.path(), &record)
            .unwrap()
            .join(APPROVAL_PATH);
        let mut approval: ApprovalReceipt =
            serde_json::from_slice(&fs::read(&approval_path).unwrap()).unwrap();
        approval.verification_receipts =
            completed_receipts(&earlier_tasks, &earlier_schedule, &earlier_revision);
        let stale_command = approval.verification_receipts[0].command.clone();
        fs::write(approval_path, serde_json::to_vec(&approval).unwrap()).unwrap();

        let blocked = projection(data.path(), &record).unwrap();
        assert_eq!(blocked["status"], "approved");
        assert_eq!(blocked["contentHash"], revision);
        assert_eq!(
            blocked["schedule"]["taskStatuses"][VERIFICATION_TASK],
            "complete"
        );
        assert_eq!(blocked["verificationReceipts"], json!([]));
        assert_eq!(
            blocked["preReview"],
            json!({
                "status": "blocked",
                "issues": [format!("Receipt for {stale_command} belongs to a different plan revision.")]
            })
        );
        assert_eq!(blocked["canReview"], false);
        assert!(matches!(
            record_human_review(data.path(), &record, HumanReviewRequest {
                execution_id: execution_id.into(),
                content_hash: revision.into(),
                decision: HumanReviewDecision::Approved,
                notes: String::new(),
            }),
            Err(StoreError::Conflict(message)) if message == HUMAN_REVIEW_NOT_READY
        ));
        println!("B3_HUMAN_REVIEW stale-receipts decision=refused");
        println!("B3_PRE_REVIEW stale-receipts status=blocked approved=true verification=complete");
    }

    /**
     * A dependency or ownership edit changes the approval digest even when the preview is unchanged.
     * Earlier reports without task data still validate using their original text digest.
     */
    #[test]
    fn approval_binds_task_dependencies_and_ownership() {
        let mut tasks = sample_tasks();
        let preview = render_plan(&tasks, false);
        let original = plan_digest(&preview, Some(&tasks)).unwrap();
        tasks[4].depends_on.pop();
        assert_ne!(plan_digest(&preview, Some(&tasks)).unwrap(), original);
        tasks[4].depends_on.push(FIXTURE_TASK.into());
        assert_eq!(plan_digest(&preview, Some(&tasks)).unwrap(), original);
        tasks[2].owned_files[0] = "src/changed.rs".into();
        assert_ne!(plan_digest(&preview, Some(&tasks)).unwrap(), original);

        let legacy_text = "# Previously generated sample plan";
        let legacy_hash = crate::revisions::digest(legacy_text.as_bytes());
        let report: Report = serde_json::from_value(json!({
            "executionId": "exec-fixture",
            "status": "awaiting-approval",
            "contentHash": legacy_hash,
        }))
        .unwrap();
        assert!(report.tasks.is_none());
        assert!(report.review_changes.is_none());
        assert!(report.verification_receipts.is_empty());
        let approval: ApprovalReceipt = serde_json::from_value(json!({
            "executionId": "exec-fixture",
            "contentHash": legacy_hash,
        }))
        .unwrap();
        assert!(approval.verification_receipts.is_empty());
        assert_eq!(
            plan_digest(legacy_text, report.tasks.as_deref()).unwrap(),
            legacy_hash
        );
    }
}
