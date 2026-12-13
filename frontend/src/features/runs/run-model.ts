import type { AnalysisOutcome, CheckOptions, RepositoryPlan, StepRepository, RunDetail, RunExecution, RunExecutionState, RunFile, RunInput, RunSummary, RuntimeCapabilities } from '../../lib/runs'
import type { Repository } from '../../lib/catalogs'

export const runLimits = { workers: 3, root: 4096, ticket: 2048, text: 100000, prompt: 40000, reference: 200, scenarios: 20000, actions: 2000 }
export const repositoryHandoffLabels = {
  'after-verification': 'After verification', 'after-deployment': 'After deployment',
}
export const runWorkerCounts = Array.from({ length: runLimits.workers }, (_, index) => index + 1)
export const fixRoundOptions = [2, 3, 4, 5]
export const flowOptions = [
  { id: 'FullFlow', name: 'Full workflow' }, { id: 'AnalyzeOnly', name: 'Analyze' },
  { id: 'ReviewOnly', name: 'Code review' }, { id: 'VerifyOnly', name: 'QA / Verify' },
]
const defaultActions = 'Navigation, inspection and non-destructive interactions using test data.'
const runDefaultsKey = 'd9.run-defaults.v1'
const previousRunDefaultsKey = 'phoenix.run-defaults.v1'
const defaultRunPreferences: RunPreferences = { maxConcurrentWorkers: 1, maxFixRounds: 3, stopBeforeCode: true }

export type RunPreferences = Pick<RunInput, 'maxConcurrentWorkers' | 'stopBeforeCode'> & { maxFixRounds: number }

/**
 * Opens the ordinary run editor with a choice made in another workspace tool.
 */
export type NewRunPreset = { workflowId?: string; customPrompt?: string }

/**
 * Reads saved new-run preferences with safe fallbacks for invalid or inaccessible storage.
 * @returns The defaults to use for a new draft in this browser.
 */
export function readRunPreferences(): RunPreferences {
  try {
    const current = window.localStorage.getItem(runDefaultsKey)
    const previous = current === null ? window.localStorage.getItem(previousRunDefaultsKey) : null
    const value = current ?? previous
    const stored: Partial<RunPreferences> | null = value ? JSON.parse(value) : null
    const workers = stored?.maxConcurrentWorkers
    const rounds = stored?.maxFixRounds
    const preferences = {
      maxConcurrentWorkers: typeof workers === 'number' && runWorkerCounts.includes(workers)
        ? workers : defaultRunPreferences.maxConcurrentWorkers,
      maxFixRounds: typeof rounds === 'number' && fixRoundOptions.includes(rounds)
        ? rounds : defaultRunPreferences.maxFixRounds,
      stopBeforeCode: typeof stored?.stopBeforeCode === 'boolean' ? stored.stopBeforeCode : defaultRunPreferences.stopBeforeCode,
    }
    // Move valid, normalized preferences to the d9 key without deleting the old copy.
    if (current === null && previous !== null && stored && typeof stored === 'object' && !Array.isArray(stored)) {
      try { window.localStorage.setItem(runDefaultsKey, JSON.stringify(preferences)) } catch { /* Reading still works if storage is read-only. */ }
    }
    return preferences
  } catch {
    return { ...defaultRunPreferences }
  }
}

/**
 * Saves a new-run preference while keeping the latest value of the other option.
 * @param changes Defaults explicitly changed by the user.
 * @returns The preferences saved in this browser.
 */
export function saveRunPreferences(changes: Partial<RunPreferences>): RunPreferences {
  const preferences = { ...readRunPreferences(), ...changes }
  window.localStorage.setItem(runDefaultsKey, JSON.stringify(preferences))
  return preferences
}

/**
 * Creates independent check defaults so drafts cannot mutate each other's browser scope.
 * @returns A new check-options object.
 */
export function defaultChecks(): CheckOptions {
  return { changeSource: 'WorkingTree', baseRef: '', pullRequestUrl: '', qaKind: 'Code',
    appUrl: '', environment: '', scenarios: '', allowedActions: defaultActions }
}

/**
 * Starts new intake with the chosen defaults and the available selected repository.
 * @param repositories Server catalog and saved selection.
 * @param preferences Optional new-run settings from this browser.
 * @returns A detached new-run draft.
 */
export function blankRun(repositories: Repository[], preferences: RunPreferences = defaultRunPreferences): RunInput {
  const repository = repositories.find(item => item.selected && item.available)
  return { source: 'Jira', ticket: '', repositoryId: repository?.id || '', projectRoot: repository?.path || '',
    repositoryTargets: [], repositoryPlan: blankRepositoryPlan(), projectHint: '', mode: 'FullFlow', workflowId: '', ...preferences,
    ticketText: '', customPrompt: '', checkOptions: defaultChecks() }
}

/**
 * Restores the remembered standard Flow while retaining the effective custom-flow identity.
 * @param run Saved server record with captured definitions.
 * @returns An editor draft that does not start or change the run.
 */
export function editRun(run: RunDetail): RunInput {
  return { source: run.source, ticket: run.autoTicket ? '' : run.ticketUrl || run.sourceTicketId,
    repositoryId: run.repositoryId, projectRoot: run.projectRoot, projectHint: run.projectHint,
    repositoryTargets: (run.repositoryTargets || []).map(({ repositoryId, branch, startingRevision }) => ({ repositoryId, branch, startingRevision })),
    repositoryPlan: run.repositoryPlan ? structuredClone(run.repositoryPlan) : blankRepositoryPlan(),
    mode: run.standardMode || run.mode, workflowId: run.workflowId, maxConcurrentWorkers: run.maxConcurrentWorkers,
    maxFixRounds: run.maxFixRounds, stopBeforeCode: run.stopBeforeCode, ticketText: run.ticketText, customPrompt: run.customPrompt,
    checkOptions: structuredClone(run.checkOptions) }
}

/**
 * Creates independent plan drafts with no explicit assignments or handoffs.
 */
export function blankRepositoryPlan(): RepositoryPlan {
  return { assignments: [], handoffs: [] }
}

/**
 * Keeps only handoffs whose two repository assignments retain the same meaning.
 */
export function replaceRepositoryAssignments(plan: RepositoryPlan, assignments: StepRepository[]): RepositoryPlan {
  const previous = new Map(plan.assignments.map(item => [item.stepId, item.repositoryId]))
  const current = new Map(assignments.map(item => [item.stepId, item.repositoryId]))
  return { assignments, handoffs: plan.handoffs.filter(link =>
    current.has(link.from) && current.has(link.to) &&
    current.get(link.from) === previous.get(link.from) && current.get(link.to) === previous.get(link.to)) }
}

/**
 * Custom workflows determine their own steps; the remembered standard Flow is kept separately.
 * @param input Current detached intake.
 * @returns Effective mode used by conditional controls and the server.
 */
export function effectiveMode(input: RunInput): string { return input.workflowId ? 'AnalyzeOnly' : input.mode }

/**
 * Identifies report-only flows with optional ticket context.
 * @param mode Effective standard Flow.
 * @returns Whether review or QA context replaces implementation intake requirements.
 */
export function standalone(mode: string): boolean { return ['ReviewOnly', 'VerifyOnly'].includes(mode) }

export const simulationLimits = { pollMs: 2000, effectiveWorkers: 1 }

const executorLabels = {
  native: 'Native Windows', docker: 'Docker worker via host broker', unknown: 'Executor unavailable',
}

/**
 * Displays captured provenance without mistaking a missing legacy executor for Docker execution.
 * @param execution Current server-owned attempt, including older native records.
 * @returns A label only for recognized executor metadata; unknown values remain explicit.
 */
export function getRunExecutorLabel(execution: RunExecution): string {
  if (execution.executor === undefined || execution.executor === 'native') return executorLabels.native
  if (execution.executor === 'docker-broker') return executorLabels.docker
  return executorLabels.unknown
}

/**
 * Allows a folder-free saved intake only for explicitly configured Docker SAMPLE simulations.
 * @param input Detached intake whose source and standard flow remain user controlled.
 * @param runtime Latest explicit server configuration, independently of broker connectivity.
 * @returns Whether omitting a project folder is supported; supplied folders still require server validation.
 */
export function allowsPathlessSimulation(input: RunInput, runtime: RuntimeCapabilities | null): boolean {
  if (input.workflowId) return runtime?.workflowSimulationAvailable === true
  if (input.mode === 'FullFlow' && runtime?.workflowSimulationAvailable === true) return true
  return runtime?.configured === true && runtime.executor === 'docker-broker' && input.source === 'Manual' &&
    analysisFlows.includes(input.mode)
}
const activeExecutionStates = ['starting', 'running', 'cancelling']
const analysisFlows = ['AnalyzeOnly', 'FullFlow']

/**
 * Identifies the simulator available for the selected workflow or standard Flow.
 * @param input Workflow selection and remembered standard Flow.
 * @param runtime Reported runtime capabilities.
 * @returns The simulator kind if the runtime supports this selection.
 */
export function runSimulationKind(input: Pick<RunInput, 'mode' | 'workflowId'>, runtime: RuntimeCapabilities | null) {
  if (runtime?.workflowSimulationAvailable === true && (input.workflowId || input.mode === 'FullFlow')) return 'workflow'
  if (!input.workflowId && analysisFlows.includes(input.mode) && runtime?.configured === true && runtime.dryRunAvailable === true) return 'dry-run'
  return null
}

const executionMessages = {
  pending: 'An execution request is being processed.',
  cancelling: 'Stop requested. Waiting for the owned process tree to finish.',
  active: 'A run is active. Intake editing is locked until it stops.',
  missingCapabilities: 'Run capabilities are unavailable. Refresh before using run controls.',
  unknownExecution: 'The execution kind is unavailable. Refresh before starting another run.',
  unavailable: 'Runtime readiness is unavailable. Refresh to check again.',
  unsupported: 'Only standard Analyze and Full workflow runs support analysis in this release.',
  simulationNotReady: 'Simulation is not available for this run.',
  analysisNotReady: 'Real analysis is not available for this run.',
}
/**
 * Formats a saved catalog status for display and search.
 * @param status Server-owned run status.
 * @returns The status in sentence case with spaces between words.
 */
export function getRunStatusLabel(status: string): string {
  return status.charAt(0).toUpperCase() + status.slice(1).replaceAll('-', ' ')
}

const simulationLabels: Record<RunExecutionState, string> = {
  starting: 'Simulation starting', running: 'Simulation running', cancelling: 'Simulation cancelling',
  'waiting-deployment': 'Waiting for deployment', completed: 'Simulation completed', failed: 'Simulation failed', cancelled: 'Simulation cancelled', interrupted: 'Simulation interrupted',
}
const analysisLabels: Record<RunExecutionState, string> = {
  starting: 'Analysis starting', running: 'Analysis running', cancelling: 'Analysis stopping',
  'waiting-deployment': 'Waiting for deployment', completed: 'Analysis process completed', failed: 'Analysis failed', cancelled: 'Analysis cancelled', interrupted: 'Analysis interrupted',
}
const outcomeLabels: Record<AnalysisOutcome, string> = {
  ready: 'Analysis ready for review', blocked: 'Analysis blocked', 'needs-user-input': 'Analysis needs input',
  'no-action-needed': 'No analysis action needed', failed: 'Analysis failed',
}
const analysisReviewMessages = {
  noAttempt: 'No captured attempt',
  missingIdentity: 'Attempt identity unavailable',
  unrecognized: 'No recognized analysis or simulation attempt is available. Refresh run details before reviewing generated artifacts.',
  sample: 'SAMPLE: These artifacts were generated by simulation.',
  available: 'Files reflect the latest observed analysis attempt. File availability does not indicate approval.',
}

/**
 * Recognizes historical simulations without treating unknown or contradictory metadata as real analysis.
 * @param execution Current server-owned attempt, including historical records without a kind.
 * @returns A proven execution kind, unknown for inconsistent data, or null when no attempt exists.
 */
export function getRunExecutionKind(execution: RunExecution | null | undefined): 'analysis' | 'simulation' | 'unknown' | null {
  if (!execution) return null
  if (execution.dryRun === true && (execution.kind === undefined || execution.kind === null || execution.kind === 'simulation')) return 'simulation'
  if (execution.dryRun === false && execution.kind === 'analysis') return 'analysis'
  return 'unknown'
}

/**
 * Keeps process completion separate from the server-validated analysis outcome.
 * @param execution Current server-owned attempt.
 * @returns A truthful display label without promoting an exit code to artifact readiness.
 */
export function getRunExecutionLabel(execution: RunExecution): string {
  const kind = getRunExecutionKind(execution)
  if (kind === 'simulation') return simulationLabels[execution.state] || 'Simulation state unavailable'
  if (kind !== 'analysis') return 'Execution state unavailable'
  if (execution.state === 'completed' && execution.analysisOutcome) return outcomeLabels[execution.analysisOutcome] || analysisLabels.completed
  return analysisLabels[execution.state] || 'Analysis state unavailable'
}

/**
 * Describes the two fixed review artifacts without inferring approval from file existence.
 */
export type AnalysisReviewState = {
  visible: boolean; executionId: string; kind: 'analysis' | 'simulation' | 'unknown' | null
  sample: boolean; label: string; outcome: AnalysisOutcome | null; message: string; stale: boolean
  cards: { path: string; title: string; description: string; file: RunFile | null; available: boolean }[]
}

const analysisReviewArtifacts = [
  { path: 'analysis/requirements.md', title: 'Requirements', description: 'Expected behavior, acceptance criteria, scope, and open questions.' },
  { path: 'analysis/specification.md', title: 'Specification', description: 'Proposed solution, agent tasks, dependencies, and validation.' },
]

/**
 * Binds review availability to exact metadata in the latest recognized standard analysis attempt.
 * @param run Current saved intake and the server-observed attempt and file metadata.
 * @returns Truthful attempt labels and fixed cards; file existence does not confer approval.
 */
export function getAnalysisReviewState(run: RunDetail): AnalysisReviewState {
  const execution = run.execution
  const kind = getRunExecutionKind(execution)
  const recognized = Boolean(execution?.executionId) && (kind === 'analysis' || kind === 'simulation')
  const outcome = recognized && kind === 'analysis' && execution?.state === 'completed' && execution.analysisOutcome &&
    Object.hasOwn(outcomeLabels, execution.analysisOutcome) ? execution.analysisOutcome : null
  const sample = kind === 'simulation'
  const message = !recognized ? analysisReviewMessages.unrecognized
    : sample ? analysisReviewMessages.sample
    : execution?.analysisMessage || analysisReviewMessages.available
  return {
    visible: !run.workflowId && analysisFlows.includes(run.mode), executionId: execution?.executionId || '', kind, sample,
    label: !execution ? analysisReviewMessages.noAttempt : !execution.executionId ? analysisReviewMessages.missingIdentity : getRunExecutionLabel({ ...execution, analysisOutcome: outcome }),
    outcome, message, stale: run.outputsStale === true,
    cards: analysisReviewArtifacts.map(artifact => {
      const file = run.artifacts.find(item => item.relativePath === artifact.path) || null
      return { ...artifact, file, available: recognized && file !== null }
    }),
  }
}

/**
 * Describes UI affordances without creating authority beyond server-derived gates.
 */
export type RunActionState = {
  canSimulate: boolean; canAnalyze: boolean; canCancel: boolean; canEdit: boolean; canDelete: boolean
  isActive: boolean; isSimulation: boolean; isAnalysis: boolean; reason: string; analysisReason: string; simulationReason: string; effectiveWorkerLimit: number
}

/**
 * Fails closed for old servers and keeps saved worker preferences separate from effective capacity.
 * @param run Current server-owned run summary or detail.
 * @param runtime Latest runtime readiness, or null when unavailable.
 * @param pending Whether an explicit mutation is already awaiting its server response.
 * @returns Permitted actions and independent real-analysis and simulation explanations.
 */
export function getRunActionState(run: RunSummary, runtime: RuntimeCapabilities | null, pending: boolean): RunActionState {
  const capabilities = run.capabilities
  const kind = getRunExecutionKind(run.execution)
  const isSimulation = kind === 'simulation'
  const isAnalysis = kind === 'analysis'
  const isActive = run.isActive === true || Boolean(run.execution && activeExecutionStates.includes(run.execution.state))
  const custom = Boolean(run.workflowId)
  const supported = !custom && analysisFlows.includes(run.mode)
  const simulationReady = runSimulationKind(run, runtime) !== null
  const cancelling = run.execution?.state === 'cancelling'
  let simulationReason = capabilities?.reason || runtime?.reason || run.executionMessage || executionMessages.simulationNotReady
  let analysisReason = capabilities?.analyzeReason || runtime?.analysisReason || executionMessages.analysisNotReady
  if (!runtime) simulationReason = analysisReason = executionMessages.unavailable
  else if (!capabilities) simulationReason = analysisReason = executionMessages.missingCapabilities
  else if (!supported) {
    simulationReason = capabilities.reason || executionMessages.unsupported
    analysisReason = capabilities.analyzeReason || executionMessages.unsupported
  }
  if (kind === 'unknown') simulationReason = analysisReason = executionMessages.unknownExecution
  if (isActive) simulationReason = analysisReason = cancelling ? executionMessages.cancelling : executionMessages.active
  if (pending) simulationReason = analysisReason = executionMessages.pending
  return {
    canSimulate: !pending && !isActive && kind !== 'unknown' && simulationReady && capabilities?.canSimulate === true,
    canAnalyze: !pending && !isActive && kind !== 'unknown' && supported && runtime?.configured === true && runtime.analysisAvailable === true && capabilities?.canAnalyze === true,
    canCancel: !pending && isActive && !cancelling && (isSimulation || isAnalysis) && Boolean(run.execution?.executionId) && runtime?.supportsCancellation === true && capabilities?.canCancel === true,
    canEdit: !pending && !isActive && capabilities?.canEdit === true,
    canDelete: !pending && !isActive && capabilities?.canDelete === true,
    isActive, isSimulation, isAnalysis, reason: isAnalysis ? analysisReason : simulationReason, analysisReason, simulationReason,
    effectiveWorkerLimit: custom ? run.maxConcurrentWorkers : simulationLimits.effectiveWorkers,
  }
}

const executionStateOrder: Record<RunExecutionState, number> = { starting: 0, running: 1, cancelling: 2, 'waiting-deployment': 3, completed: 4, failed: 4, cancelled: 4, interrupted: 4 }
const fractionalTimestamp = /\.(\d+)(?:Z|[+-]\d{2}:\d{2})$/
const timestampFractionDigits = 9

/**
 * Compares server timestamps without discarding their sub-millisecond precision.
 * @param left Current server timestamp.
 * @param right Incoming server timestamp.
 * @returns Ordering for valid timestamps, or equality when either value cannot establish freshness.
 */
function compareSnapshotTime(left: string, right: string): number {
  const leftTime = Date.parse(left)
  const rightTime = Date.parse(right)
  if (!Number.isFinite(leftTime) || !Number.isFinite(rightTime)) return 0
  if (leftTime !== rightTime) return leftTime - rightTime
  const leftFraction = (left.match(fractionalTimestamp)?.[1] || '').padEnd(timestampFractionDigits, '0').slice(0, timestampFractionDigits)
  const rightFraction = (right.match(fractionalTimestamp)?.[1] || '').padEnd(timestampFractionDigits, '0').slice(0, timestampFractionDigits)
  return leftFraction.localeCompare(rightFraction)
}

/**
 * Retains proven progress while preventing stale or absent capabilities from enabling new actions.
 * @param current Snapshot whose progress is newer.
 * @param incoming Older snapshot that must not broaden action permissions.
 * @returns Current progress with conservative capability gates until the next fresh observation.
 */
function retainRunProgress<T extends RunSummary>(current: T, incoming: T): T {
  const previous = current.capabilities
  const next = incoming.capabilities
  return { ...current, capabilities: previous && next ? { ...previous,
    canSimulate: previous.canSimulate && next.canSimulate,
    canConfirmDeployment: previous.canConfirmDeployment === true && next.canConfirmDeployment === true,
    canAnalyze: previous.canAnalyze === true && next.canAnalyze === true,
    canStart: previous.canStart && next.canStart,
    canCancel: previous.canCancel && next.canCancel,
    canEdit: previous.canEdit && next.canEdit,
    canDelete: previous.canDelete && next.canDelete,
  } : undefined }
}

/**
 * Keeps a delayed acknowledgment from replacing newer polled intake, attempts or terminal state.
 * @param current Latest detail or summary already observed for this identity.
 * @param incoming Detail or summary returned by the current request.
 * @returns The freshest proven snapshot, while allowing equal-state capability and diagnostic refreshes.
 */
export function preferRunSnapshot<T extends RunSummary>(current: T | null | undefined, incoming: T): T {
  if (!current || current.ticketKey !== incoming.ticketKey) return incoming
  const previousReview = current.reviewVersion
  const nextReview = incoming.reviewVersion
  if (Number.isSafeInteger(previousReview) && Number.isSafeInteger(nextReview) && previousReview !== nextReview) {
    return previousReview! > nextReview! ? retainRunProgress(current, incoming) : incoming
  }
  const intakeOrder = compareSnapshotTime(current.updatedAt, incoming.updatedAt)
  if (intakeOrder !== 0) return intakeOrder > 0 ? retainRunProgress(current, incoming) : incoming
  const previous = current.execution
  const next = incoming.execution
  if (previous && !next) return retainRunProgress(current, incoming)
  if (!previous || !next) return incoming
  if (previous.executionId !== next.executionId) return compareSnapshotTime(previous.startedAt, next.startedAt) > 0 ? retainRunProgress(current, incoming) : incoming
  if ((executionStateOrder[previous.state] ?? -1) > (executionStateOrder[next.state] ?? -1)) return retainRunProgress(current, incoming)
  if (previous.endedAt && next.endedAt && compareSnapshotTime(previous.endedAt, next.endedAt) > 0) return retainRunProgress(current, incoming)
  if (previous.analysisOutcome && !next.analysisOutcome && previous.state === next.state) return retainRunProgress(current, incoming)
  return incoming
}
