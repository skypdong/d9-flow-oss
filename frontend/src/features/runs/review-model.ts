import type { ReviewCaptureRequest, ReviewRevisionDetail, ReviewRevisionSummary, RunDetail } from '../../lib/runs'
import { getRunExecutionKind } from './run-model'

export const reviewMessages = {
  unavailable: 'Review revisions are unavailable on this server. Refresh run details to check again.',
  pending: 'A run action is awaiting its server response.',
  inactive: 'Wait for the active execution to stop before reviewing approval.',
  captureUnavailable: 'This attempt is not eligible for a review revision.',
  approvalUnavailable: 'This revision is not eligible for artifact approval.',
  refresh: 'Review state changed. Refresh run details and inspect the revision again.',
  identity: 'The review response identity is unavailable or changed. Refresh run details and try again.',
  storageUnavailable: 'Session storage is required to retain a safe review retry identity. Enable it and try again.',
  invalidIdentity: 'The saved review request identity is invalid. Reload this tab before trying again.',
  retainedIdentity: 'The action succeeded, but its retry identity could not be cleared. Refresh before another action.',
  captured: 'Review revision created. Select it from history to inspect the immutable artifacts.',
  approved: 'Artifact approval recorded. Implementation remains disabled.',
}
export const reviewArtifactPaths = ['analysis/requirements.md', 'analysis/specification.md']
const reviewRequestPrefix = 'd9-review-request:'
const reviewHashPattern = /^[a-f0-9]{64}$/
const supportedReviewModes = ['AnalyzeOnly', 'FullFlow']
const activeReviewStates = ['starting', 'running', 'cancelling']

/**
 * Rejects unknown or contradictory identities before a snapshot is selected or used in a request.
 * @param revision Lightweight server summary, possibly absent on older servers.
 * @returns Whether the captured revision has a supported hash and a consistent execution kind.
 */
export function validReviewRevision(revision: ReviewRevisionSummary | null | undefined): revision is ReviewRevisionSummary {
  return Boolean(revision && typeof revision.revisionId === 'string' && revision.revisionId &&
    typeof revision.executionId === 'string' && revision.executionId && revision.hashVersion === 1 && reviewHashPattern.test(revision.contentHash) &&
    ((revision.kind === 'analysis' && revision.dryRun === false) || (revision.kind === 'simulation' && revision.dryRun === true)))
}

/**
 * Detects additive review support without treating absent legacy fields as authority.
 * @param run Current server-owned detail.
 * @returns Whether the review transaction version, summaries and capture gate are present.
 */
export function hasReviewState(run: RunDetail): boolean {
  return Number.isSafeInteger(run.reviewVersion) && run.reviewVersion! >= 0 && Array.isArray(run.reviewRevisions) &&
    (run.currentReviewRevisionId === null || typeof run.currentReviewRevisionId === 'string') && typeof run.reviewCapabilities?.canCapture === 'boolean'
}

/**
 * Derives conservative review controls independently of runtime model availability.
 * @param run Current committed detail.
 * @param revision Selected freshly inspected immutable revision, or null.
 * @param pending Whether a shared run mutation is awaiting acknowledgment.
 * @returns Action gates and explanations without granting worker or implementation authority.
 */
export function getReviewActionState(run: RunDetail, revision: ReviewRevisionDetail | null, pending: boolean) {
  const available = hasReviewState(run)
  const kind = getRunExecutionKind(run.execution)
  const supported = !run.workflowId && supportedReviewModes.includes(run.mode)
  const active = run.isActive === true || activeReviewStates.includes(run.execution?.state || '')
  const eligibleAttempt = Boolean(run.execution?.executionId) && run.execution?.state === 'completed' &&
    (kind === 'simulation' || kind === 'analysis' && run.execution.analysisOutcome === 'ready') && run.outputsStale !== true
  const summary = run.reviewRevisions?.find(item => item.revisionId === revision?.revisionId)
  const matching = Boolean(revision && validReviewRevision(revision) && validReviewRevision(summary) &&
    summary.contentHash === revision.contentHash && summary.executionId === revision.executionId && summary.kind === revision.kind && revision.ticketKey === run.ticketKey &&
    revision.reviewVersion === run.reviewVersion && run.currentReviewRevisionId === revision.revisionId && revision.current === true &&
    revision.executionId === run.execution?.executionId && revision.intakeUpdatedAt === run.updatedAt && revision.stale === false)
  return {
    available, visible: supported,
    canCapture: available && supported && eligibleAttempt && !active && !pending && run.reviewCapabilities?.canCapture === true,
    canApprove: available && supported && run.mode === 'FullFlow' && eligibleAttempt && matching && !active && !pending &&
      revision?.kind === 'analysis' && revision.dryRun === false && revision.outcome === 'ready' && revision.integrity === 'valid' &&
      revision.canApprove === true && revision.approved === false && revision.canImplement === false,
    captureReason: pending ? reviewMessages.pending : !available ? reviewMessages.unavailable : active ? reviewMessages.inactive : run.reviewCapabilities?.captureReason || reviewMessages.captureUnavailable,
    approvalReason: pending ? reviewMessages.pending : !available ? reviewMessages.unavailable : active ? reviewMessages.inactive : !matching ? reviewMessages.refresh : revision?.reason || reviewMessages.approvalUnavailable,
  }
}

/**
 * Retains one intent-specific immutable payload identity across ambiguous failures and tab reloads.
 * @param key Captured run identity.
 * @param intent Explicit capture or approval action.
 * @param payload Complete captured concurrency and revision fields without a request ID.
 * @param storage Optional isolated storage for deterministic tests.
 * @returns The unchanged payload with a stable request ID, created only by an explicit action.
 */
export function reviewRequest<T extends Omit<ReviewCaptureRequest, 'requestId'>>(key: string, intent: 'capture' | 'approve', payload: T, storage?: Storage): T & { requestId: string } {
  const storageKey = reviewRequestPrefix + encodeURIComponent(key) + ':' + intent
  let target: Storage
  let saved: string | null
  try { target = storage || window.sessionStorage; saved = target.getItem(storageKey) }
  catch { throw new Error(reviewMessages.storageUnavailable) }
  const fingerprint = JSON.stringify(payload)
  let requestId = ''
  if (saved) {
    let identity: { fingerprint?: unknown; requestId?: unknown }
    try { identity = JSON.parse(saved) }
    catch { throw new Error(reviewMessages.invalidIdentity) }
    if (!identity || typeof identity !== 'object' || typeof identity.fingerprint !== 'string' || typeof identity.requestId !== 'string' || !identity.requestId.trim()) throw new Error(reviewMessages.invalidIdentity)
    if (identity.fingerprint === fingerprint) requestId = identity.requestId
  }
  requestId ||= crypto.randomUUID()
  try { target.setItem(storageKey, JSON.stringify({ fingerprint, requestId })) }
  catch { throw new Error(reviewMessages.storageUnavailable) }
  return { ...payload, requestId }
}

/**
 * Removes only the acknowledged review retry identity, preserving newer explicit requests.
 * @param key Captured run identity.
 * @param intent Explicit operation whose server response was validated.
 * @param requestId Captured durable request identity.
 * @param storage Optional isolated storage for deterministic tests.
 * @returns A visible warning when durable acknowledgment could not be saved.
 */
export function acknowledgeReviewRequest(key: string, intent: 'capture' | 'approve', requestId: string, storage?: Storage): string {
  const storageKey = reviewRequestPrefix + encodeURIComponent(key) + ':' + intent
  try {
    const target = storage || window.sessionStorage
    const saved = target.getItem(storageKey)
    if (saved && JSON.parse(saved).requestId === requestId) target.removeItem(storageKey)
    return ''
  } catch { return reviewMessages.retainedIdentity }
}
