import { describe, expect, it } from 'vitest'
import type { RunExecution, RuntimeCapabilities } from '../../lib/runs'
import { allowsPathlessSimulation, blankRun, getRunExecutorLabel } from './run-model'

/**
 * Builds a detached SAMPLE attempt for executor provenance checks.
 * @returns A legacy-compatible attempt without invented broker metadata.
 */
function execution(): RunExecution {
  return { executionId: 'exec-fixture', kind: 'simulation', dryRun: true, state: 'completed',
    startedAt: '2026-11-20T00:00:00Z', endedAt: '2026-11-20T00:00:01Z', exitCode: 0, diagnostic: 'SAMPLE only' }
}

describe('captured executor provenance', () => {
  it('keeps legacy and explicit native attempts separate from the Docker broker', () => {
    expect(getRunExecutorLabel(execution())).toBe('Native Windows')
    expect(getRunExecutorLabel({ ...execution(), executor: 'native' })).toBe('Native Windows')
    expect(getRunExecutorLabel({ ...execution(), executor: 'docker-broker' })).toBe('Docker worker via host broker')
  })

  it('does not label unknown future or malformed executor metadata as a known worker', () => {
    expect(getRunExecutorLabel({ ...execution(), executor: 'future-worker' as RunExecution['executor'] })).toBe('Executor unavailable')
    expect(getRunExecutorLabel({ ...execution(), executor: null } as unknown as RunExecution)).toBe('Executor unavailable')
  })
})

describe('pathless Docker SAMPLE intake', () => {
  const configured: RuntimeCapabilities = { platform: 'linux', executor: 'docker-broker', configured: true,
    dryRunAvailable: false, liveExecutionAvailable: false, supportsCancellation: true, maxConcurrentRuns: 1,
    effectiveWorkerLimit: 1, bundleVersion: 'fixture', reason: 'Broker offline',
    broker: { ready: false, reason: 'Broker offline', profileVersion: 1, profileHash: 'a'.repeat(64) } }

  it('allows Manual standard simulation intake while the explicitly configured broker is offline', () => {
    const input = { ...blankRun([]), source: 'Manual' }
    expect(allowsPathlessSimulation(input, configured)).toBe(true)
    expect(allowsPathlessSimulation({ ...input, mode: 'AnalyzeOnly' }, configured)).toBe(true)
    expect(input.projectRoot).toBe('')
  })

  it('preserves folder requirements for native, unknown, unavailable and unsupported intake', () => {
    const input = { ...blankRun([]), source: 'Manual' }
    expect(allowsPathlessSimulation(input, null)).toBe(false)
    expect(allowsPathlessSimulation(input, { ...configured, configured: false })).toBe(false)
    expect(allowsPathlessSimulation(input, { ...configured, executor: 'native' })).toBe(false)
    expect(allowsPathlessSimulation(input, { ...configured, executor: undefined })).toBe(false)
    expect(allowsPathlessSimulation({ ...input, source: 'Jira' }, configured)).toBe(false)
    expect(allowsPathlessSimulation({ ...input, workflowId: 'custom-flow' }, configured)).toBe(false)
    expect(allowsPathlessSimulation({ ...input, workflowId: 'custom-flow' }, { ...configured, configured: false, workflowSimulationAvailable: true })).toBe(true)
    expect(allowsPathlessSimulation({ ...input, mode: 'ReviewOnly' }, configured)).toBe(false)
    expect(allowsPathlessSimulation({ ...input, mode: 'VerifyOnly' }, configured)).toBe(false)
  })
})
