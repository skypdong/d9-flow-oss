import { describe, expect, it } from 'vitest'
import { defaultChecks, getAnalysisReviewState, preferRunSnapshot } from './run-model'
import { acknowledgeReviewRequest, getReviewActionState, hasReviewState, reviewRequest } from './review-model'
import type { ReviewRevisionDetail, RunDetail, RunExecution } from '../../lib/runs'

/**
 * Supplies exact generated artifact metadata for card availability assertions.
 * @param relativePath Listed artifact path whose exact identity is under test.
 * @returns Detached metadata without reading or creating a real artifact.
 */
const metadata = (relativePath: string) => ({ relativePath, length: 34, lastWriteUtc: '2026-11-19T00:00:01Z' })

/**
 * Provides detached generated review metadata without enabling any runner action.
 * @returns A supported standard run with no captured attempt.
 */
function run(): RunDetail {
  return { ticketKey: 'run-review', source: 'Manual', sourceTicketId: 'REVIEW-1', ticketUrl: '', autoTicket: false,
    repositoryId: '', projectRoot: '/generated/project', projectHint: 'Generated review', mode: 'AnalyzeOnly', standardMode: 'AnalyzeOnly',
    workflowId: '', workflowName: '', maxConcurrentWorkers: 1, stopBeforeCode: true, checkOptions: defaultChecks(),
    status: 'not-started', phase: 'intake', isActive: false, executionAvailable: false, executionMessage: '',
    createdAt: '2026-11-19T00:00:00Z', updatedAt: '2026-11-19T00:00:00Z', artifactCount: 0,
    ticketText: 'Generated task', customPrompt: '', workflowSnapshot: null, agentSnapshot: [], artifacts: [], logs: [], requests: [], execution: null }
}

/**
 * Captures a recognized result separately from the mere existence of documents.
 * @param changes Selected attempt fields for lifecycle/outcome cases.
 * @returns An independent run carrying both exact fixed artifacts.
 */
function captured(changes: Partial<RunExecution> = {}): RunDetail {
  return { ...run(), artifacts: [metadata('analysis/requirements.md'), metadata('analysis/specification.md')],
    execution: { executionId: 'exec-review', kind: 'analysis', dryRun: false, state: 'completed',
      startedAt: '2026-11-19T00:00:00Z', endedAt: '2026-11-19T00:00:01Z', exitCode: 0, diagnostic: '', analysisOutcome: 'ready', ...changes } }
}

describe('read-only analysis review cards', () => {
  it('uses exact listed paths and rejects plausible nearby or differently-cased names', () => {
    const state = getAnalysisReviewState({ ...captured(), artifacts: [metadata('analysis/requirements-old.md'), metadata('analysis/Requirements.md'), metadata('reports/specification.md')] })
    expect(state.cards.map(card => card.path)).toEqual(['analysis/requirements.md', 'analysis/specification.md'])
    expect(state.cards.every(card => !card.available && card.file === null)).toBe(true)
    const exact = getAnalysisReviewState(captured())
    expect(exact.cards.every(card => card.available && card.file?.relativePath === card.path)).toBe(true)
  })

  it('distinguishes real validated review from simulation samples', () => {
    expect(getAnalysisReviewState(captured())).toMatchObject({ visible: true, kind: 'analysis', executionId: 'exec-review', sample: false, outcome: 'ready', label: 'Analysis ready for review' })
    const sample = getAnalysisReviewState(captured({ kind: 'simulation', dryRun: true, analysisOutcome: 'ready' }))
    expect(sample).toMatchObject({ sample: true, kind: 'simulation', outcome: null, label: 'Simulation completed' })
    expect(sample.cards.every(card => card.available)).toBe(true)
  })

  it.each(['running', 'failed', 'cancelled', 'interrupted'] as const)('keeps existing %s artifacts available without implying approval or validated readiness', state => {
    const review = getAnalysisReviewState(captured({ state, analysisOutcome: null }))
    expect(review.cards.every(card => card.available)).toBe(true)
    expect(review.outcome).toBeNull()
    expect(review.label.toLowerCase()).not.toContain('ready')
  })

  it('shows a validated blocked result without hiding partial documents', () => {
    const review = getAnalysisReviewState(captured({ analysisOutcome: 'blocked' }))
    expect(review).toMatchObject({ outcome: 'blocked', label: 'Analysis blocked' })
    expect(review.cards.every(card => card.available)).toBe(true)
  })

  it('does not infer readiness from zero exit or a missing, inconsistent, or empty attempt identity', () => {
    const noAttempt = getAnalysisReviewState({ ...run(), artifacts: captured().artifacts })
    expect(noAttempt).toMatchObject({ executionId: '', kind: null, outcome: null, label: 'No captured attempt' })
    expect(noAttempt.cards.every(card => !card.available)).toBe(true)
    for (const changes of [{ kind: 'analysis' as const, dryRun: true }, { executionId: '' }]) {
      expect(getAnalysisReviewState(captured(changes)).cards.every(card => !card.available)).toBe(true)
    }
    expect(getAnalysisReviewState(captured({ analysisOutcome: null, exitCode: 0 })).outcome).toBeNull()
  })

  it('retains the stale-intake warning and hides analysis cards for custom, review, and QA flows', () => {
    expect(getAnalysisReviewState({ ...captured(), outputsStale: true }).stale).toBe(true)
    for (const override of [{ workflowId: 'custom-flow' }, { mode: 'ReviewOnly' }, { mode: 'VerifyOnly' }]) {
      expect(getAnalysisReviewState({ ...captured(), ...override }).visible).toBe(false)
    }
  })
})

/**
 * Builds an integrity-validated real snapshot whose approval is independent of worker availability.
 * @returns A detached current artifact-only revision with fixed review identity.
 */
function reviewRevision(): ReviewRevisionDetail {
  return { ticketKey: 'run-review', revisionId: 'review-one', executionId: 'exec-review', kind: 'analysis', dryRun: false,
    outcome: 'ready', capturedAt: '2026-11-20T00:00:00Z', intakeUpdatedAt: run().updatedAt, hashVersion: 1,
    contentHash: 'a'.repeat(64), byteLength: 100, current: true, stale: false, approved: false, approvedAt: null,
    approvalScope: null, reviewVersion: 2, integrity: 'valid', canApprove: true, canImplement: false, reason: '',
    files: captured().artifacts, agentPlan: [{ agentId: 'fe', required: true, reason: 'Frontend work', assignmentPath: 'assignments/fe.md' }] }
}

/**
 * Adds explicit review support to a saved completed standard FullFlow run.
 * @returns Current run detail without granting execution or implementation availability.
 */
function reviewRun(): RunDetail {
  return { ...captured(), mode: 'FullFlow', standardMode: 'FullFlow', reviewVersion: 2,
    currentReviewRevisionId: 'review-one', reviewRevisions: [reviewRevision()],
    reviewCapabilities: { canCapture: true, captureReason: '' } }
}

/**
 * Supplies isolated session storage for retry identity tests without browser state or HTTP requests.
 * @returns A detached Storage-compatible in-memory key store.
 */
function reviewStorage(): Storage {
  const values = new Map<string, string>()
  return {
    /**
     * Reports stored identities in this isolated fixture.
     */
    get length() { return values.size },
    /**
     * Reads a captured value without changing it.
     */
    getItem(key) { return values.get(key) ?? null },
    /**
     * Saves exactly one serialized retry identity.
     */
    setItem(key, value) { values.set(key, value) },
    /**
     * Removes only the requested identity.
     */
    removeItem(key) { values.delete(key) },
    /**
     * Clears this isolated test store.
     */
    clear() { values.clear() },
    /**
     * Returns an existing key by index.
     */
    key(index) { return [...values.keys()][index] ?? null },
  }
}

describe('immutable review revision actions', () => {
  it('keeps legacy servers read-only without implying review authority', () => {
    expect(hasReviewState(captured())).toBe(false)
    expect(getReviewActionState(captured(), null, false)).toMatchObject({ available: false, canCapture: false, canApprove: false })
  })

  it('permits current real-ready artifact approval without a model-readiness dependency', () => {
    const state = getReviewActionState(reviewRun(), reviewRevision(), false)
    expect(state.canApprove).toBe(true)
    expect(reviewRun().executionAvailable).toBe(false)
    expect(reviewRevision().canImplement).toBe(false)
  })

  it.each([
    { current: false }, { stale: true }, { integrity: 'invalid' as const }, { canApprove: false },
    { reviewVersion: 1 }, { revisionId: 'another-revision' }, { executionId: 'another-attempt' },
    { intakeUpdatedAt: '2026-11-18T00:00:00Z' }, { contentHash: 'invalid' }, { contentHash: 'b'.repeat(64) }, { outcome: 'blocked' },
    { kind: 'simulation' as const, dryRun: true }, { approved: true },
  ])('fails closed for historical, sample, altered or stale revision identity %j', override => {
    expect(getReviewActionState(reviewRun(), { ...reviewRevision(), ...override }, false).canApprove).toBe(false)
  })

  it('reserves capture for fresh completed recognized ready attempts and server authority', () => {
    expect(getReviewActionState(reviewRun(), null, false).canCapture).toBe(true)
    for (const execution of [captured({ state: 'running' }).execution, captured({ state: 'failed' }).execution,
      captured({ analysisOutcome: 'needs-user-input' }).execution, captured({ analysisOutcome: 'no-action-needed' }).execution,
      captured({ kind: 'analysis', dryRun: true }).execution, null]) {
      expect(getReviewActionState({ ...reviewRun(), execution }, null, false).canCapture).toBe(false)
    }
    expect(getReviewActionState({ ...reviewRun(), outputsStale: true }, null, false).canCapture).toBe(false)
    expect(getReviewActionState({ ...reviewRun(), reviewCapabilities: { canCapture: false, captureReason: 'Quota reached' } }, null, false)).toMatchObject({ canCapture: false, captureReason: 'Quota reached' })
  })

  it('allows sample capture while keeping approval disabled and all mutations locked during another action', () => {
    const sample = { ...reviewRun(), execution: captured({ kind: 'simulation', dryRun: true, analysisOutcome: null }).execution }
    expect(getReviewActionState(sample, null, false).canCapture).toBe(true)
    expect(getReviewActionState(sample, { ...reviewRevision(), kind: 'simulation', dryRun: true }, false).canApprove).toBe(false)
    expect(getReviewActionState(reviewRun(), reviewRevision(), true)).toMatchObject({ canCapture: false, canApprove: false })
    expect(getReviewActionState({ ...reviewRun(), workflowId: 'custom' }, reviewRevision(), false)).toMatchObject({ visible: false, canCapture: false, canApprove: false })
  })

  it('preserves newer review authority against delayed equal-attempt polls', () => {
    const approved = { ...reviewRun(), reviewVersion: 3, reviewCapabilities: { canCapture: false, captureReason: 'Already captured' },
      reviewRevisions: [{ ...reviewRevision(), approved: true, approvedAt: '2026-11-20T00:00:02Z', approvalScope: 'artifacts-only' as const }] }
    const retained = preferRunSnapshot<RunDetail>(approved, reviewRun())
    expect(retained.reviewVersion).toBe(3)
    expect(retained.reviewRevisions?.[0].approved).toBe(true)
    expect(retained.reviewCapabilities?.canCapture).toBe(false)
    expect(preferRunSnapshot<RunDetail>(reviewRun(), approved).reviewVersion).toBe(3)
  })

  it('retains retry identity across reconstructed requests and separates intent and changed guards', () => {
    const storage = reviewStorage()
    const guards = { expectedExecutionId: 'exec-review', expectedUpdatedAt: run().updatedAt, expectedReviewVersion: 2 }
    const first = reviewRequest('run-review', 'capture', guards, storage)
    expect(reviewRequest('run-review', 'capture', { ...guards }, storage).requestId).toBe(first.requestId)
    const approval = reviewRequest('run-review', 'approve', { ...guards, revisionId: 'review-one', contentHash: 'a'.repeat(64) }, storage)
    expect(approval.requestId).not.toBe(first.requestId)
    const changed = reviewRequest('run-review', 'capture', { ...guards, expectedReviewVersion: 3 }, storage)
    expect(changed.requestId).not.toBe(first.requestId)
    acknowledgeReviewRequest('run-review', 'capture', first.requestId, storage)
    expect(reviewRequest('run-review', 'capture', { ...guards, expectedReviewVersion: 3 }, storage).requestId).toBe(changed.requestId)
    acknowledgeReviewRequest('run-review', 'capture', changed.requestId, storage)
    expect(reviewRequest('run-review', 'capture', { ...guards, expectedReviewVersion: 3 }, storage).requestId).not.toBe(changed.requestId)
    expect(reviewRequest('run-review', 'approve', { ...guards, revisionId: 'review-one', contentHash: 'a'.repeat(64) }, storage).requestId).toBe(approval.requestId)
  })
})
