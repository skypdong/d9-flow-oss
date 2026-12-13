import { describe, expect, it } from 'vitest'
import { defaultChecks, getRunActionState, getRunExecutionKind, getRunExecutionLabel, preferRunSnapshot } from './run-model'
import type { RunSummary, RuntimeCapabilities } from '../../lib/runs'

/**
 * Builds a detached intake whose saved worker preference exceeds this release's effective limit.
 * @returns A server-shaped standard-flow summary with explicit simulation capabilities.
 */
function savedRun(): RunSummary {
  return { ticketKey: 'run-simulation', source: 'Manual', sourceTicketId: 'SIMULATION-1', ticketUrl: '', autoTicket: false,
    repositoryId: '', projectRoot: '/generated/project', projectHint: 'Generated fixture', mode: 'AnalyzeOnly', standardMode: 'AnalyzeOnly',
    workflowId: '', workflowName: '', maxConcurrentWorkers: 3, stopBeforeCode: true, checkOptions: defaultChecks(),
    status: 'not-started', phase: 'intake', isActive: false, executionAvailable: false, executionMessage: 'Simulation only',
    createdAt: '2026-11-19T00:00:00Z', updatedAt: '2026-11-19T00:00:00Z', artifactCount: 0,
    execution: null, capabilities: { canSimulate: true, canStart: false, canCancel: false, canEdit: true, canDelete: true, reason: '' } }
}

/**
 * Advertises only the frozen single-worker simulation contract.
 * @returns Runtime metadata without live execution permission.
 */
function runtime(): RuntimeCapabilities {
  return { platform: 'windows', configured: true, dryRunAvailable: true, liveExecutionAvailable: false,
    supportsCancellation: true, maxConcurrentRuns: 1, effectiveWorkerLimit: 1, bundleVersion: 'fixture', reason: '' }
}

/**
 * Captures a current attempt independently of the catalog's legacy activity flag.
 * @param state Execution state returned by the server.
 * @returns A detached run with matching cancellation capability.
 */
function attempt(state: NonNullable<RunSummary['execution']>['state']): RunSummary {
  const run = savedRun()
  return { ...run, capabilities: { ...run.capabilities!, canSimulate: false, canCancel: true },
    execution: { executionId: 'attempt-1', dryRun: true, state, startedAt: run.updatedAt, endedAt: null, exitCode: null, diagnostic: '' } }
}

describe('simulation action capabilities', () => {
  it('fails closed when runtime metadata or server capabilities are absent', () => {
    expect(getRunActionState(savedRun(), null, false)).toMatchObject({ canSimulate: false, canCancel: false })
    expect(getRunActionState({ ...savedRun(), capabilities: undefined }, runtime(), false)).toMatchObject({
      canSimulate: false, canCancel: false, canEdit: false, canDelete: false })
    expect(getRunActionState(savedRun(), { ...runtime(), dryRunAvailable: false }, false).canSimulate).toBe(false)
  })

  it('preserves the saved preference while enforcing one effective simulation worker', () => {
    const run = savedRun()
    const before = structuredClone(run)
    expect(getRunActionState(run, runtime(), false)).toMatchObject({
      canSimulate: true, canCancel: false, canEdit: true, canDelete: true, isActive: false, isSimulation: false, effectiveWorkerLimit: 1 })
    expect(run).toEqual(before)
  })

  it('blocks every mutation while a request is pending', () => {
    expect(getRunActionState(savedRun(), runtime(), true)).toMatchObject({
      canSimulate: false, canCancel: false, canEdit: false, canDelete: false })
    expect(getRunActionState(attempt('running'), runtime(), true).canCancel).toBe(false)
  })

  it.each(['starting', 'running', 'cancelling'] as const)('derives active execution from %s even when the legacy flag is false', state => {
    expect(getRunActionState(attempt(state), runtime(), false)).toMatchObject({
      isActive: true, isSimulation: true, canSimulate: false, canEdit: false, canDelete: false })
  })

  it.each(['completed', 'failed', 'cancelled', 'interrupted'] as const)('allows only explicitly advertised actions after %s', state => {
    const run = { ...attempt(state), capabilities: savedRun().capabilities }
    expect(getRunActionState(run, runtime(), false)).toMatchObject({ isActive: false, canSimulate: true, canCancel: false, canEdit: true, canDelete: true })
  })

  it('requires runtime cancellation support as well as the per-run capability', () => {
    expect(getRunActionState(attempt('running'), { ...runtime(), supportsCancellation: false }, false).canCancel).toBe(false)
    expect(getRunActionState({ ...attempt('running'), capabilities: savedRun().capabilities }, runtime(), false).canCancel).toBe(false)
  })
})


describe('real analysis capability separation', () => {
  it('enables real analysis only with explicit per-run and runtime readiness', () => {
    const run = { ...savedRun(), capabilities: { ...savedRun().capabilities!, canAnalyze: true, analyzeReason: '' } }
    const ready: RuntimeCapabilities = { ...runtime(), analysisAvailable: true, analysisReason: '', implementationAvailable: false, liveExecutionAvailable: true }
    expect(getRunActionState(run, ready, false)).toMatchObject({ canAnalyze: true, canSimulate: true })
    expect(getRunActionState(run, { ...ready, analysisAvailable: false }, false)).toMatchObject({ canAnalyze: false, canSimulate: true })
    expect(getRunActionState(run, { ...ready, analysisAvailable: undefined }, false).canAnalyze).toBe(false)
    expect(getRunActionState({ ...run, capabilities: { ...run.capabilities, canAnalyze: undefined } }, ready, false).canAnalyze).toBe(false)
    expect(getRunActionState(run, ready, true)).toMatchObject({ canAnalyze: false, canSimulate: false, canCancel: false, canEdit: false, canDelete: false })
  })

  it('keeps an active real attempt separate from simulation and locks both start intents', () => {
    const run = { ...attempt('running'), execution: { ...attempt('running').execution!, kind: 'analysis' as const, dryRun: false } }
    const state = getRunActionState(run, { ...runtime(), analysisAvailable: true }, false)
    expect(state).toMatchObject({ isActive: true, isAnalysis: true, isSimulation: false, canAnalyze: false, canSimulate: false, canEdit: false, canDelete: false })
  })
})


describe('execution kind and validated analysis outcomes', () => {
  it('recognizes legacy simulation only from dryRun true and fails closed for inconsistent records', () => {
    const execution = attempt('running').execution!
    expect(getRunExecutionKind(undefined)).toBeNull()
    expect(getRunExecutionKind(execution)).toBe('simulation')
    expect(getRunExecutionKind({ ...execution, kind: null })).toBe('simulation')
    expect(getRunExecutionKind({ ...execution, kind: 'analysis', dryRun: false })).toBe('analysis')
    expect(getRunExecutionKind({ ...execution, kind: 'analysis', dryRun: true })).toBe('unknown')
    expect(getRunExecutionKind({ ...execution, kind: 'simulation', dryRun: false })).toBe('unknown')
    expect(getRunExecutionKind({ ...execution, dryRun: false })).toBe('unknown')
  })

  it.each([
    ['ready', 'Analysis ready for review'], ['blocked', 'Analysis blocked'],
    ['needs-user-input', 'Analysis needs input'], ['no-action-needed', 'No analysis action needed'], ['failed', 'Analysis failed'],
  ] as const)('labels a completed process using its validated %s outcome', (analysisOutcome, label) => {
    const execution = { ...attempt('completed').execution!, kind: 'analysis' as const, dryRun: false, analysisOutcome }
    expect(getRunExecutionLabel(execution)).toBe(label)
  })

  it('does not infer analysis readiness from exit zero without a validated outcome', () => {
    expect(getRunExecutionLabel({ ...attempt('completed').execution!, kind: 'analysis', dryRun: false, exitCode: 0 })).toBe('Analysis process completed')
  })
})


describe('unknown execution authority', () => {
  it('disables both starts for unknown terminal attempts while preserving advertised metadata actions', () => {
    const run = { ...savedRun(), capabilities: { ...savedRun().capabilities!, canAnalyze: true },
      execution: { ...attempt('completed').execution!, dryRun: false, kind: undefined } }
    const ready = { ...runtime(), analysisAvailable: true, liveExecutionAvailable: true }
    expect(getRunActionState(run, ready, false)).toMatchObject({
      isActive: false, isAnalysis: false, isSimulation: false, canAnalyze: false, canSimulate: false, canEdit: true, canDelete: true })
    expect(getRunActionState({ ...run, execution: { ...run.execution, state: 'running' } }, ready, false)).toMatchObject({
      isActive: true, canAnalyze: false, canSimulate: false, canCancel: false, canEdit: false, canDelete: false })
  })
})


describe('authoritative snapshot freshness', () => {
  it('retains a completed validated outcome when a delayed running acknowledgment arrives', () => {
    const current = { ...attempt('completed'), execution: { ...attempt('completed').execution!, kind: 'analysis' as const, dryRun: false, analysisOutcome: 'ready' as const } }
    const incoming = { ...attempt('running'), execution: { ...current.execution, state: 'running' as const, analysisOutcome: null } }
    expect(preferRunSnapshot<RunSummary>(current, incoming).execution).toMatchObject({ state: 'completed', analysisOutcome: 'ready' })
  })

  it('retains cancelled state when its older cancelling acknowledgment arrives', () => {
    expect(preferRunSnapshot<RunSummary>(attempt('cancelled'), attempt('cancelling')).execution?.state).toBe('cancelled')
  })

  it('compares attempt nanoseconds before accepting a late response from an older attempt', () => {
    const current = { ...attempt('running'), execution: { ...attempt('running').execution!, executionId: 'new-attempt', startedAt: '2026-11-19T00:00:00.100000001Z' } }
    const incoming = { ...attempt('completed'), execution: { ...attempt('completed').execution!, executionId: 'old-attempt', startedAt: '2026-11-19T00:00:00.100Z' } }
    expect(preferRunSnapshot<RunSummary>(current, incoming).execution?.executionId).toBe('new-attempt')
  })

  it('refreshes equal-progress capabilities and accepts genuinely newer intake timestamps', () => {
    const current = savedRun()
    const incoming = { ...current, capabilities: { ...current.capabilities!, canSimulate: false, reason: 'Probe changed' } }
    expect(preferRunSnapshot<RunSummary>(current, incoming).capabilities?.canSimulate).toBe(false)
    expect(preferRunSnapshot<RunSummary>({ ...current, updatedAt: '2026-11-19T00:00:00.100Z' },
      { ...incoming, updatedAt: '2026-11-19T00:00:00.100000001Z', projectHint: 'Newer intake' }).projectHint).toBe('Newer intake')
  })

  it('does not retain execution authority when a stale snapshot no longer advertises capabilities', () => {
    const current = attempt('completed')
    const retained = preferRunSnapshot<RunSummary>(current, { ...attempt('running'), capabilities: undefined })
    expect(retained.execution?.state).toBe('completed')
    expect(retained.capabilities).toBeUndefined()
    expect(getRunActionState(retained, { ...runtime(), analysisAvailable: true }, false)).toMatchObject({ canAnalyze: false, canSimulate: false, canEdit: false, canDelete: false })
  })
})
