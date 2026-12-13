import { request } from './api'
import type { Workflow } from '../features/workflows/graph'
import type { AgentConfiguration } from './catalogs'

/**
 * Original standalone source-comparison and browser-test settings.
 */
export type CheckOptions = {
  changeSource: string; baseRef: string; pullRequestUrl: string; qaKind: string
  appUrl: string; environment: string; scenarios: string; allowedActions: string
}

/**
 * Planned repository identity and refs supplied by the user.
 */
export type RepositoryTarget = { repositoryId: string; branch: string; startingRevision: string }
/**
 * Planned refs with the display name captured by the server.
 */
export type SavedRepositoryTarget = RepositoryTarget & { repositoryName: string; dependsOn?: { repositoryId: string; description: string }[] }

/**
 * Planning choices attached to existing workflow steps and connections.
 */
export type StepRepository = { stepId: string; repositoryId: string }
export type RepositoryHandoffCondition = 'after-verification' | 'after-deployment'
export type RepositoryHandoff = { from: string; to: string; condition: RepositoryHandoffCondition; environment?: string }
export type RepositoryPlan = { assignments: StepRepository[]; handoffs: RepositoryHandoff[] }

/**
 * Intake contract shared by create and update; saving never starts execution.
 */
export type RunInput = {
  source: string; ticket: string; repositoryId: string; projectRoot: string; projectHint: string
  repositoryTargets: RepositoryTarget[]; repositoryPlan: RepositoryPlan
  refreshRepositoryRelationships?: boolean
  mode: string; workflowId: string; maxConcurrentWorkers: number; maxFixRounds?: number; stopBeforeCode: boolean
  ticketText: string; customPrompt: string; checkOptions: CheckOptions
}

/**
 * Explicit runtime readiness; missing responses never authorize execution.
 */
export type RuntimeCapabilities = {
  platform: string; configured: boolean; dryRunAvailable: boolean; liveExecutionAvailable: boolean
  supportsCancellation: boolean; maxConcurrentRuns: number; effectiveWorkerLimit: number; bundleVersion: string; reason: string
  analysisAvailable?: boolean; analysisReason?: string; implementationAvailable?: false
  analysisConfigured?: boolean; analysisAuthStatus?: 'configured' | 'unavailable' | 'unknown'; analysisCliVersion?: string
  workflowSimulationAvailable?: boolean
  executor?: RunExecutor; broker?: { ready: boolean; reason: string; profileVersion: 1; profileHash: string }
}

/**
 * Server-derived action gates remain authoritative for each saved run.
 */
export type RunCapabilities = {
  canSimulate: boolean; canAnalyze?: boolean; analyzeReason?: string; canStart: boolean
  canCancel: boolean; canEdit: boolean; canDelete: boolean; reason: string; canConfirmDeployment?: boolean; canApproveWorkflowReview?: boolean
}

/**
 * Captures one supervised attempt without exposing process IDs as identities.
 */
export type RunExecutionState = 'starting' | 'running' | 'cancelling' | 'waiting-deployment' | 'completed' | 'failed' | 'cancelled' | 'interrupted'
export type RunExecutionKind = 'analysis' | 'simulation'
export type RunExecutor = 'native' | 'docker-broker' | 'offline-workflow'
export type AnalysisOutcome = 'ready' | 'blocked' | 'needs-user-input' | 'no-action-needed' | 'failed'
export type RunActionNeeded = 'simulation-review' | 'simulation-deployment' | 'simulation-plan' | 'simulation-human-review' | 'analysis-input' | 'analysis-review'
export type RunExecution = {
  executionId: string; kind?: RunExecutionKind | null; dryRun: boolean; state: RunExecutionState; startedAt: string; endedAt: string | null
  exitCode: number | null; diagnostic: string; analysisOutcome?: AnalysisOutcome | null; analysisMessage?: string
  executor?: RunExecutor; cleanupPending?: boolean
}

/**
 * Server-owned identity and captured intake summary.
 */
export type RunSummary = {
  ticketKey: string; source: string; sourceTicketId: string; ticketUrl: string; autoTicket: boolean
  repositoryId: string; projectRoot: string; projectHint: string; mode: string; standardMode: string
  repositoryTargets?: SavedRepositoryTarget[]
  workflowId: string; workflowName: string; maxConcurrentWorkers: number; maxFixRounds?: number; stopBeforeCode: boolean
  checkOptions: CheckOptions; status: string; phase: string; isActive: boolean
  capabilities?: RunCapabilities; execution?: RunExecution | null
  outputsStale?: boolean; outputIntakeUpdatedAt?: string; reviewVersion?: number
  actionNeeded?: RunActionNeeded; actionNeededId?: string
  executionAvailable: boolean; executionMessage: string; createdAt: string; updatedAt: string; artifactCount: number
}

/**
 * Safe run-relative file metadata and bounded text or QA screenshot preview.
 */
export type RunFile = { relativePath: string; length: number; lastWriteUtc: string }
export type FileContent = RunFile & { ticketKey: string; executionId: string; readable: boolean; truncated: boolean; content: string; message: string; imageDataUrl?: string }

/**
 * Detail payload retains graph/agent snapshots independently of mutable catalogs.
 */
type WorkflowSimulationOutcome = 'complete' | 'waiting-review' | 'waiting-deployment' | 'failed' | 'cancelled'
export type DeploymentResult = 'succeeded' | 'failed' | 'cancelled'
export type DeploymentConfirmation = {
  executionId: string; from: string; to: string; environment: string; revision: string; reference: string; result: DeploymentResult
}
export type WorkflowHandoffResult = RepositoryHandoff & {
  repositoryId: string; repositoryName: string; revision: string; verificationPassed: boolean
  deployment: { result: DeploymentResult; reference: string; recordedAt: string } | null
}
export type WorkflowSimulation = {
  executionId: string; status: WorkflowSimulationOutcome; updatedAt?: string; handoffs?: WorkflowHandoffResult[]
  approvals?: { stepId: string; recordedAt: string }[]
  steps: { stepId: string; name: string; status: WorkflowSimulationOutcome | 'not-started' | 'blocked' | 'skipped'; batch: number | null; artifactPath: string | null }[]
}

/**
 * Records a human decision for the exact offline B3 attempt and plan revision.
 */
export type B3HumanReview = {
  executionId: string; contentHash: string; decision: 'approved' | 'changes-requested'; notes: string
}

export const b3ReviewNotesLimit = 2_000

/**
 * Reports the built-in Full workflow's planning stage for one offline attempt.
 */
export type FullWorkflowPlan = {
  executionId: string; status: 'blocked' | 'awaiting-approval' | 'ready' | 'approved'
  blocker: string | null; preflightPath: string; planPath: string | null
  contentHash: string | null; canApprove: boolean
  tasks?: {
    id: string; title: string; dependsOn: string[]; ownedFiles: string[]; readOnlyFiles: string[]
    agentPlan?: { agentId: string; required: boolean; reason: string }; verificationCommands?: string[]
  }[]
  schedule?: {
    workerLimit: number; batches: string[][]
    status?: 'complete' | 'failed' | 'cancelled'
    taskStatuses?: Record<string, 'complete' | 'failed' | 'cancelled' | 'blocked' | 'not-started' | 'skipped'>
  } | null
  verificationReceipts?: { taskId: string; command: string; result: 'simulated-pass'; revision: string }[]
  preReview?: { status: 'ready-for-review' | 'blocked'; issues: string[] } | null
  canReview?: boolean
  humanReview?: B3HumanReview | null
}

export type RunDetail = RunSummary & {
  ticketText: string; customPrompt: string; workflowSnapshot: Workflow | null; agentSnapshot: AgentConfiguration[]
  repositoryPlan?: RepositoryPlan
  repositoryPlanIssues?: string[]
  artifacts: RunFile[]; logs: RunFile[]; requests: RunFile[]; workflowSimulation?: WorkflowSimulation
  fullWorkflowPlan?: FullWorkflowPlan
  currentReviewRevisionId?: string | null; reviewRevisions?: ReviewRevisionSummary[]
  reviewCapabilities?: { canCapture: boolean; captureReason: string }
}

/**
 * Identifies one explicitly captured immutable bundle without granting worker authorization.
 */
export type ReviewRevisionSummary = {
  revisionId: string; executionId: string; kind: RunExecutionKind; dryRun: boolean; outcome: string | null
  capturedAt: string; intakeUpdatedAt: string; hashVersion: number; contentHash: string; byteLength: number
  current: boolean; stale: boolean; approved: boolean; approvedAt: string | null; approvalScope: 'artifacts-only' | null
}

/**
 * Carries server-validated snapshot integrity, planned workstreams and artifact-only action availability.
 */
export type ReviewRevisionDetail = ReviewRevisionSummary & {
  ticketKey: string; reviewVersion: number; integrity: 'valid' | 'invalid' | 'unavailable'
  canApprove: boolean; canImplement: false; reason: string; files: RunFile[]
  agentPlan: { agentId: string; required: boolean; reason: string; assignmentPath: string }[]
}

/**
 * Pins an explicit capture to the unchanged intake, execution and review state.
 */
export type ReviewCaptureRequest = {
  expectedExecutionId: string; expectedUpdatedAt: string; expectedReviewVersion: number; requestId: string
}
export type ReviewApprovalRequest = ReviewCaptureRequest & { revisionId: string; contentHash: string }
export type ReviewFileContent = FileContent & { revisionId: string; contentHash: string }

/**
 * Start acknowledgment returns the captured attempt and current server-owned detail.
 */
export type SimulationStartResponse = { executionId: string; ticketKey: string; state: RunExecutionState; kind?: 'simulation'; dryRun: true; run: RunDetail }
export type AnalysisStartResponse = { executionId: string; ticketKey: string; state: RunExecutionState; kind: 'analysis'; dryRun: false; run: RunDetail }

const runRoute = '/api/agents/runs'
const runtimeRoute = '/api/agents/runtime'

export const runsApi = {
  /**
   * Loads saved intake records, never substituting browser-local state.
   */
  list: (signal?: AbortSignal) => request<RunSummary[]>(runRoute, { signal }),
  /**
   * Reads runtime readiness without starting a worker or contacting a model provider.
   */
  runtime: (signal?: AbortSignal) => request<RuntimeCapabilities>(runtimeRoute, { signal }),
  /**
   * Reads one run and its file metadata through an encoded stable identity.
   */
  get: (key: string, signal?: AbortSignal) => request<RunDetail>(runRoute + '/' + encodeURIComponent(key), { signal }),
  /**
   * Explicitly starts only the approved analysis simulation with a stable retry identity.
   */
  simulate: (key: string, expectedUpdatedAt: string, requestId: string) => request<SimulationStartResponse>(
    runRoute + '/' + encodeURIComponent(key) + '/start',
    { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action: 'analyze', dryRun: true, confirmCodeChanges: false, expectedUpdatedAt, requestId }) }),
  /**
   * Explicitly starts only analysis with immutable intake and a stable retry identity.
   */
  analyze: (key: string, expectedUpdatedAt: string, requestId: string) => request<AnalysisStartResponse>(
    runRoute + '/' + encodeURIComponent(key) + '/start',
    { method: 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ action: 'analyze', dryRun: false, confirmCodeChanges: false, expectedUpdatedAt, requestId }) }),
  /**
   * Confirms one deployment in the captured simulation and returns the updated checkpoint.
   */
  confirmDeployment: (key: string, body: DeploymentConfirmation) => request<RunDetail>(
    runRoute + '/' + encodeURIComponent(key) + '/deployment-confirmation',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  approveWorkflowReview: (key: string, body: { executionId: string; stepId: string; expectedUpdatedAt: string }) => request<RunDetail>(
    runRoute + '/' + encodeURIComponent(key) + '/workflow-review',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  /**
   * Requests cancellation of one captured attempt and returns authoritative server detail.
   */
  cancel: (key: string, executionId: string) => request<RunDetail>(runRoute + '/' + encodeURIComponent(key) + '/cancel',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ executionId }) }),
  /**
   * Saves complete intake with an optional stale-editor guard for updates.
   */
  save: (input: RunInput, key?: string, expectedUpdatedAt?: string) => request<RunDetail>(
    runRoute + (key ? '/' + encodeURIComponent(key) : ''),
    { method: key ? 'PUT' : 'POST', headers: { 'Content-Type': 'application/json' },
      body: JSON.stringify({ ...input, ...(key ? { expectedUpdatedAt } : {}) }) }),
  /**
   * Removes only run metadata, leaving source and output folders intact.
   */
  remove: (key: string) => request<{ deleted: boolean }>(runRoute + '/' + encodeURIComponent(key), { method: 'DELETE' }),
  /**
   * Captures only the explicitly requested completed attempt; never starts a worker.
   */
  captureRevision: (key: string, body: ReviewCaptureRequest) => request<RunDetail>(runRoute + '/' + encodeURIComponent(key) + '/revisions',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  /**
   * Reads one immutable review revision and freshly computed artifact-only eligibility.
   */
  revision: (key: string, revisionId: string, signal?: AbortSignal) => request<ReviewRevisionDetail>(
    runRoute + '/' + encodeURIComponent(key) + '/revisions/' + encodeURIComponent(revisionId), { signal }),
  /**
   * Reads literal bytes pinned to the selected immutable revision hash.
   */
  revisionFile: (key: string, revisionId: string, path: string, contentHash: string, signal?: AbortSignal) => request<ReviewFileContent>(
    runRoute + '/' + encodeURIComponent(key) + '/revisions/' + encodeURIComponent(revisionId) + '/file?path=' + encodeURIComponent(path) +
      '&expectedContentHash=' + encodeURIComponent(contentHash), { signal }),
  /**
   * Records approval of the captured unchanged bundle without authorizing or starting implementation.
   */
  approveRevision: (key: string, body: ReviewApprovalRequest) => request<RunDetail>(runRoute + '/' + encodeURIComponent(key) + '/approve',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  /**
   * Records approval of the exact offline Full workflow plan without starting implementation.
   */
  approvePlan: (key: string, executionId: string, contentHash: string) => request<RunDetail>(
    runRoute + '/' + encodeURIComponent(key) + '/plan-approval',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify({ executionId, contentHash }) }),
  /**
   * Saves a human decision without starting work or changing the current attempt.
   */
  recordB3Review: (key: string, body: B3HumanReview) => request<RunDetail>(
    runRoute + '/' + encodeURIComponent(key) + '/b3-review',
    { method: 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(body) }),
  /**
   * Reads a literal bounded preview, optionally pinned to a captured attempt or an unstarted run.
   */
  file: (key: string, path: string, signal?: AbortSignal, expectedExecutionId?: string) => request<FileContent>(
    runRoute + '/' + encodeURIComponent(key) + '/file?path=' + encodeURIComponent(path) +
      (expectedExecutionId !== undefined ? '&expectedExecutionId=' + encodeURIComponent(expectedExecutionId) : ''), { signal }),
}
