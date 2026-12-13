//! Deterministic workflow planning and SAMPLE artifacts for explicitly enabled dry runs.

use crate::{
    domain::{Step, Workflow},
    runner,
    runs::{MAX_REFERENCE, RepositoryHandoffCondition, RunRecord},
    storage::StoreError,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, VecDeque},
    fs, io,
    path::Path,
};

pub(crate) const EXECUTOR: &str = "offline-workflow";
pub(crate) const REPORT_PATH: &str = "analysis/workflow-summary.json";
pub(crate) const INTERRUPTED_REPORT_MARKER: &str = ".d9-workflow-result-published";
pub(crate) const PREVIOUS_INTERRUPTED_REPORT_MARKER: &str = ".phoenix-workflow-result-published";
pub(crate) const READY: &str =
    "Offline workflow simulation is available. No agents or external services will run.";
pub(crate) const DISABLED: &str = "Offline workflow simulation is disabled.";
pub(crate) const REAL_UNAVAILABLE: &str = "Custom workflows support offline simulation only.";
pub(crate) const DEPLOYMENT_PENDING: &str = "waiting-deployment";
pub(crate) const DEPLOYMENT_STALE: &str = "This deployment confirmation belongs to an obsolete simulation or revision. Refresh Run Details.";
const SAMPLE_DIRECTORY: &str = "analysis/workflow";

/**
 * Recorded workflow and step outcomes in the persisted attempt report.
 */
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Status {
    NotStarted,
    Complete,
    WaitingReview,
    WaitingDeployment,
    Skipped,
    Failed,
    Cancelled,
    Blocked,
}

/**
 * Captures one completed simulator attempt, including an optional human review pause.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Report {
    pub(crate) execution_id: String,
    pub(crate) status: Status,
    steps: Vec<StepResult>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) handoffs: Vec<Handoff>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub(crate) updated_at: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    approvals: Vec<ReviewApproval>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ReviewApproval { step_id: String, recorded_at: String }

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct ReviewRequest {
    pub(crate) execution_id: String,
    step_id: String,
    expected_updated_at: String,
}

/**
 * Describes the simulated scheduling batch and sample output for one captured node.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct StepResult {
    step_id: String,
    name: String,
    status: Status,
    batch: Option<usize>,
    artifact_path: Option<String>,
}

/**
 * Records the attempt-bound upstream sample revision and evidence for a saved connection.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Handoff {
    from: String,
    to: String,
    condition: RepositoryHandoffCondition,
    repository_id: String,
    repository_name: String,
    environment: String,
    revision: String,
    verification_passed: bool,
    deployment: Option<DeploymentReceipt>,
}

/**
 * Records a manually observed deployment result for the displayed gate.
 */
#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
enum DeploymentResult {
    Succeeded,
    Failed,
    Cancelled,
}

/**
 * Accepts a result and literal reference pinned to an attempt, connection and sample revision.
 */
#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct DeploymentConfirmation {
    pub(crate) execution_id: String,
    from: String,
    to: String,
    environment: String,
    revision: String,
    reference: String,
    result: DeploymentResult,
}

/**
 * Preserves the first recorded deployment decision and its server timestamp.
 */
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct DeploymentReceipt {
    reference: String,
    result: DeploymentResult,
    recorded_at: String,
}

impl Handoff {
    /**
     * Tests whether evidence already permits traversing this connection.
     */
    fn released(&self) -> bool {
        self.verification_passed && (self.condition == RepositoryHandoffCondition::AfterVerification
            || self.deployment.as_ref().is_some_and(|receipt| receipt.result == DeploymentResult::Succeeded))
    }

    /**
     * Identifies manual gates whose upstream simulation completed.
     */
    pub(crate) fn awaiting_deployment(&self) -> bool {
        self.condition == RepositoryHandoffCondition::AfterDeployment
            && self.verification_passed && self.deployment.is_none()
    }
}

impl Report {
    pub(crate) fn awaiting_review(&self) -> bool {
        self.status == Status::WaitingReview && self.steps.iter().filter(|s| s.status == Status::WaitingReview).count() == 1
    }

    pub(crate) fn approve_review(&mut self, request: &ReviewRequest) -> Result<bool, StoreError> {
        let stale = || StoreError::Conflict("This review belongs to an obsolete simulation or checkpoint. Refresh Run Details.".into());
        if self.execution_id != request.execution_id { return Err(stale()); }
        if self.approvals.iter().any(|approval| approval.step_id == request.step_id) { return Ok(false); }
        if !self.awaiting_review() || self.updated_at != request.expected_updated_at { return Err(stale()); }
        let step = self.steps.iter_mut().find(|step| step.step_id == request.step_id && step.status == Status::WaitingReview).ok_or_else(stale)?;
        step.status = Status::Complete;
        self.approvals.push(ReviewApproval { step_id: request.step_id.clone(), recorded_at: chrono::Utc::now().to_rfc3339() });
        for gate in self.handoffs.iter_mut().filter(|gate| gate.from == request.step_id) { gate.verification_passed = true; }
        Ok(true)
    }
    /**
     * Records a decision once and identifies exact retries without rescheduling.
     */
    pub(crate) fn confirm(&mut self, request: &DeploymentConfirmation) -> Result<bool, StoreError> {
        let gate = self.handoffs.iter_mut().find(|gate| gate.from == request.from && gate.to == request.to
            && gate.condition == RepositoryHandoffCondition::AfterDeployment)
            .ok_or_else(|| StoreError::Conflict(DEPLOYMENT_STALE.into()))?;
        if request.execution_id != self.execution_id || request.environment.trim() != gate.environment
            || request.revision.trim() != gate.revision
        {
            return Err(StoreError::Conflict(DEPLOYMENT_STALE.into()));
        }
        let reference = request.reference.trim();
        if reference.is_empty() || reference.encode_utf16().count() > MAX_REFERENCE || reference.chars().any(char::is_control) {
            return Err(StoreError::Invalid("Enter a short deployment reference, such as a build number or pipeline URL.".into()));
        }
        if let Some(saved) = &gate.deployment {
            return if saved.result == request.result && saved.reference == reference {
                Ok(false)
            } else {
                Err(StoreError::Conflict("A deployment result is already recorded for this connection.".into()))
            };
        }
        if self.status != Status::WaitingDeployment || !gate.awaiting_deployment() {
            return Err(StoreError::Conflict("This handoff is not waiting for deployment.".into()));
        }
        gate.deployment = Some(DeploymentReceipt {
            reference: reference.into(), result: request.result, recorded_at: chrono::Utc::now().to_rfc3339(),
        });
        Ok(true)
    }

    /**
     * Projects sample artifacts from the exact checkpoint committed with the attempt.
     */
    pub(crate) fn artifacts(&self) -> impl Iterator<Item = (String, String)> + '_ {
        let summary = (REPORT_PATH.into(), serde_json::to_string_pretty(self).expect("serializable workflow report"));
        std::iter::once(summary).chain(self.steps.iter().filter_map(|step| {
            step.artifact_path.as_ref().map(|path| (path.clone(), sample_text(step)))
        }))
    }
}

/**
 * Admits ready steps in snapshot order, up to the worker limit.
 * Compatibility is checked against each step already admitted to the batch.
 */
pub(crate) fn select_batch(
    ready: impl IntoIterator<Item = usize>,
    limit: usize,
    compatible: impl Fn(usize, usize) -> bool,
) -> Vec<usize> {
    let mut batch = Vec::with_capacity(limit);
    for candidate in ready {
        if batch.len() == limit {
            break;
        }
        if batch.iter().all(|&member| compatible(candidate, member)) {
            batch.push(candidate);
        }
    }
    batch
}

/**
 * Plans stable, bounded batches using the snapshot order to break ties.
 * A batch reads only earlier successful results. Human review pauses the simulation.
 */
fn plan(
    workflow: &Workflow,
    limit: usize,
    execution_id: &str,
    evaluate: impl FnMut(&Step) -> Status,
) -> io::Result<Report> {
    advance(workflow, limit, new_report(workflow, execution_id, Vec::new()), evaluate)
}

/**
 * Initializes an attempt before any step or handoff has passed.
 */
fn new_report(workflow: &Workflow, execution_id: &str, handoffs: Vec<Handoff>) -> Report {
    let steps = workflow
        .steps
        .iter()
        .map(|step| StepResult { step_id: step.id.clone(), name: step.name.clone(),
            status: Status::NotStarted, batch: None, artifact_path: None })
        .collect();
    Report { execution_id: execution_id.into(), status: Status::NotStarted, steps, handoffs, updated_at: String::new(), approvals: Vec::new() }
}

/**
 * Advances only unscheduled steps whose parents and incoming gates have passed.
 */
fn advance(
    workflow: &Workflow,
    limit: usize,
    mut report: Report,
    mut evaluate: impl FnMut(&Step) -> Status,
) -> io::Result<Report> {
    let indices: HashMap<_, _> = workflow
        .steps
        .iter()
        .enumerate()
        .map(|(index, step)| (step.id.as_str(), index))
        .collect();
    let mut incoming = vec![Vec::new(); workflow.steps.len()];
    let mut outgoing = vec![Vec::new(); workflow.steps.len()];
    for connection in &workflow.connections {
        let from = indices[connection.from.as_str()];
        let to = indices[connection.to.as_str()];
        incoming[to].push(from);
        outgoing[from].push(to);
    }
    let mut incoming_gates = vec![Vec::new(); workflow.steps.len()];
    let mut outgoing_gates = vec![Vec::new(); workflow.steps.len()];
    for (index, gate) in report.handoffs.iter().enumerate() {
        let from = *indices.get(gate.from.as_str()).ok_or_else(|| io::Error::other("Invalid handoff source."))?;
        let to = *indices.get(gate.to.as_str()).ok_or_else(|| io::Error::other("Invalid handoff destination."))?;
        incoming_gates[to].push(index);
        outgoing_gates[from].push(index);
    }
    if report.steps.len() != workflow.steps.len() || report.steps.iter().zip(&workflow.steps).any(|(saved, step)| saved.step_id != step.id) {
        return Err(io::Error::other("The simulation checkpoint does not match the saved workflow."));
    }
    let steps = &mut report.steps;
    for step in steps.iter_mut().filter(|step| step.status == Status::WaitingDeployment) {
        step.status = Status::NotStarted;
    }
    if let Some((gate, receipt)) = report.handoffs.iter().filter_map(|gate| {
        gate.deployment.as_ref().map(|receipt| (gate, receipt))
    }).find(|(_, receipt)| receipt.result != DeploymentResult::Succeeded) {
        block_steps(steps, &outgoing, VecDeque::from([indices[gate.to.as_str()]]));
        report.status = if receipt.result == DeploymentResult::Failed { Status::Failed } else { Status::Cancelled };
        return Ok(report);
    }
    let mut remaining = steps.iter().filter(|step| step.status == Status::NotStarted).count();
    let mut batch = steps.iter().filter_map(|step| step.batch).max().unwrap_or(0);
    let mut status = Status::Complete;
    while remaining > 0 {
        let candidates: Vec<_> = steps
            .iter()
            .enumerate()
            .filter_map(|(index, step)| {
                (step.status == Status::NotStarted
                    && incoming[index]
                        .iter()
                        .all(|&parent| steps[parent].status == Status::Complete))
                .then_some(index)
            })
            .collect();
        let ready: Vec<_> = candidates.iter().copied()
            .filter(|&index| incoming_gates[index].iter().all(|&gate| report.handoffs[gate].released()))
            .collect();
        if ready.is_empty() {
            for index in candidates {
                if incoming_gates[index].iter().any(|&gate| report.handoffs[gate].awaiting_deployment()) {
                    steps[index].status = Status::WaitingDeployment;
                    status = Status::WaitingDeployment;
                }
            }
            if status != Status::WaitingDeployment {
                return Err(io::Error::other("Workflow simulation has no ready steps."));
            }
            break;
        }
        batch += 1;
        if let Some(&index) = ready
            .iter()
            .find(|&&index| workflow.steps[index].kind == "review")
        {
            steps[index].batch = Some(batch);
            steps[index].status = Status::WaitingReview;
            status = Status::WaitingReview;
            break;
        }
        let mut interrupted = VecDeque::new();
        for index in select_batch(ready, limit, |_, _| true) {
            let outcome = evaluate(&workflow.steps[index]);
            steps[index].batch = Some(batch);
            steps[index].status = outcome;
            match outcome {
                Status::Complete => {
                    steps[index].artifact_path =
                        Some(format!("{SAMPLE_DIRECTORY}/step-{:03}.md", index + 1));
                    for &gate in &outgoing_gates[index] {
                        report.handoffs[gate].verification_passed = true;
                    }
                }
                Status::Failed | Status::Cancelled => {
                    if status == Status::Complete || outcome == Status::Failed {
                        status = outcome;
                    }
                    interrupted.push_back(index);
                }
                _ => return Err(io::Error::other("Invalid simulated worker outcome.")),
            }
            remaining -= 1;
        }
        if !interrupted.is_empty() {
            let descendants = interrupted.into_iter().flat_map(|index| outgoing[index].iter().copied()).collect();
            block_steps(steps, &outgoing, descendants);
            break;
        }
    }
    report.status = status;
    Ok(report)
}

/**
 * Blocks only unscheduled descendants of an unsuccessful dependency.
 */
fn block_steps(steps: &mut [StepResult], outgoing: &[Vec<usize>], mut pending: VecDeque<usize>) {
    while let Some(index) = pending.pop_front() {
        if matches!(steps[index].status, Status::NotStarted | Status::WaitingDeployment) {
            steps[index].status = Status::Blocked;
            pending.extend(outgoing[index].iter().copied());
        }
    }
}

/**
 * Starts a handoff simulation with immutable sample revisions derived from the attempt and upstream step.
 */
pub(crate) fn checkpoint(
    record: &RunRecord,
    execution_id: &str,
    evaluate: impl FnMut(&Step) -> Status,
) -> io::Result<Report> {
    let workflow = captured_workflow(record)?;
    let plan = record.repository_plan.clone().validate(&record.repository_targets, Some(&workflow)).map_err(io::Error::other)?;
    let assignments: HashMap<_, _> = plan.assignments.iter().map(|item| (item.step_id.as_str(), item.repository_id.as_str())).collect();
    let handoffs = plan.handoffs.into_iter().map(|gate| {
        let repository_id = assignments[gate.from.as_str()];
        let upstream = record.repository_targets.iter().find(|item| item.target.repository_id == repository_id)
            .expect("validated repository assignment");
        let revision = format!("sample-{execution_id}-{}", gate.from);
        Handoff { from: gate.from, to: gate.to, condition: gate.condition, repository_id: repository_id.into(),
            repository_name: upstream.repository_name.clone(), environment: gate.environment, revision,
            verification_passed: false, deployment: None }
    }).collect();
    advance(&workflow, record.max_concurrent_workers as usize, new_report(&workflow, execution_id, handoffs), evaluate)
}

/**
 * Continues an existing bounded model-free attempt after recording a deployment decision.
 */
pub(crate) fn resume(record: &RunRecord, report: Report) -> io::Result<Report> {
    let workflow = captured_workflow(record)?;
    advance(&workflow, record.max_concurrent_workers as usize, report, |_| Status::Complete)
}

/**
 * Loads the captured graph and checks the original worker bound.
 */
fn captured_workflow(record: &RunRecord) -> io::Result<Workflow> {
    let snapshot = record.workflow_snapshot.clone()
        .filter(|workflow| workflow.id == record.workflow_id)
        .ok_or_else(|| io::Error::other("The captured workflow is missing."))?;
    if !(1..=crate::runs::MAX_WORKERS).contains(&record.max_concurrent_workers) {
        return Err(io::Error::other("The captured concurrency limit is invalid."));
    }
    crate::domain::validate(snapshot).map_err(io::Error::other)
}

/**
 * Renders the existing literal SAMPLE step preview.
 */
fn sample_text(step: &StepResult) -> String {
    format!("# SAMPLE · {}\n\nSimulated workflow result for batch {}.\n",
        step.name, step.batch.expect("scheduled sample"))
}

/**
 * Runs the bounded planner and publishes only generated files in a fresh attempt folder.
 */
pub(crate) fn run(
    data: &Path,
    record: &RunRecord,
    execution_id: &str,
    evaluate: impl FnMut(&Step) -> Status,
) -> io::Result<Status> {
    let workflow = captured_workflow(record)?;
    let report = plan(
        &workflow,
        record.max_concurrent_workers as usize,
        execution_id,
        evaluate,
    )?;
    publish(data, record, execution_id, |folder| {
        fs::create_dir_all(folder.join(SAMPLE_DIRECTORY))?;
        for step in &report.steps {
            if let Some(path) = &step.artifact_path {
                fs::write(folder.join(path), sample_text(step))?;
            }
        }
        fs::write(
            folder.join(REPORT_PATH),
            serde_json::to_vec_pretty(&report)?,
        )?;
        if matches!(report.status, Status::Failed | Status::Cancelled) {
            fs::File::create(folder.join(INTERRUPTED_REPORT_MARKER))?;
        }
        Ok(())
    })?;
    Ok(report.status)
}

/**
 * Publishes all generated outputs together in the attempt's normal preview root.
 */
pub(crate) fn publish(
    data: &Path,
    record: &RunRecord,
    execution_id: &str,
    write_outputs: impl FnOnce(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let attempt = runner::create_attempt(data, &record.ticket_key, execution_id)?;
    let parent = attempt.join("squad/runs");
    fs::create_dir_all(&parent)?;
    let pending = tempfile::tempdir_in(&parent)?;
    write_outputs(pending.path())?;
    fs::rename(pending.path(), parent.join(&record.ticket_key))
}

#[cfg(test)]
#[path = "workflow_simulation_tests.rs"]
mod tests;
