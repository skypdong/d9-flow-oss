import { afterEach, describe, expect, it, vi } from 'vitest'
import { blankRun, defaultChecks, editRun, effectiveMode, readRunPreferences } from './run-model'
import type { RunDetail } from '../../lib/runs'
import type { Repository } from '../../lib/catalogs'

/**
 * Builds a server-shaped intake fixture including effective and remembered modes.
 * @returns A detached browser-QA run record.
 */
function savedRun(): RunDetail {
  return { ticketKey: 'run-123', source: 'Manual', sourceTicketId: 'CHECK-123', ticketUrl: '', autoTicket: true,
    repositoryId: '', projectRoot: '', projectHint: 'Browser QA', mode: 'VerifyOnly', standardMode: 'VerifyOnly',
    workflowId: '', workflowName: '', maxConcurrentWorkers: 1, stopBeforeCode: true, checkOptions: defaultChecks(),
    status: 'not-started', phase: 'intake', isActive: false, executionAvailable: false, executionMessage: 'Not started',
    createdAt: '2026-11-18T00:00:00Z', updatedAt: '2026-11-18T00:00:00Z', artifactCount: 0,
    ticketText: '', customPrompt: '', workflowSnapshot: null, agentSnapshot: [], artifacts: [], logs: [], requests: [] }
}

describe('run intake contracts', () => {
  afterEach(() => vi.unstubAllGlobals())

  it('copies legacy preferences to the d9 key without deleting the previous value', () => {
    const entries = new Map([['phoenix.run-defaults.v1', JSON.stringify({ maxConcurrentWorkers: 2, stopBeforeCode: false })]])
    vi.stubGlobal('window', { localStorage: { getItem: (key: string) => entries.get(key) ?? null, setItem: (key: string, value: string) => entries.set(key, value) } })
    expect(readRunPreferences()).toEqual({ maxConcurrentWorkers: 2, maxFixRounds: 3, stopBeforeCode: false })
    expect(JSON.parse(entries.get('d9.run-defaults.v1')!)).toEqual({ maxConcurrentWorkers: 2, maxFixRounds: 3, stopBeforeCode: false })
    expect(entries.has('phoenix.run-defaults.v1')).toBe(true)
  })

  it('prefers d9 preferences and preserves readable legacy values when migration cannot write', () => {
    const entries = new Map([['phoenix.run-defaults.v1', JSON.stringify({ maxConcurrentWorkers: 2 })],
      ['d9.run-defaults.v1', JSON.stringify({ maxConcurrentWorkers: 3 })]])
    vi.stubGlobal('window', { localStorage: { getItem: (key: string) => entries.get(key) ?? null, setItem: () => { throw new Error('read-only') } } })
    expect(readRunPreferences().maxConcurrentWorkers).toBe(3)
    entries.delete('d9.run-defaults.v1')
    expect(readRunPreferences().maxConcurrentWorkers).toBe(2)
  })

  it('uses only an available selected repository and keeps one worker plus approval', () => {
    const repository: Repository = { id: 'repo', name: 'Project', path: '/shared/project', createdAt: '', updatedAt: '', selected: true, available: false }
    expect(blankRun([repository]).repositoryId).toBe('')
    const draft = blankRun([{ ...repository, available: true }])
    expect(draft).toMatchObject({ repositoryId: 'repo', projectRoot: '/shared/project', maxConcurrentWorkers: 1, stopBeforeCode: true })
  })

  it('restores the standard Flow after reopening and clearing a captured custom workflow', () => {
    const saved = { ...savedRun(), mode: 'AnalyzeOnly', standardMode: 'ReviewOnly', workflowId: 'captured', workflowName: 'Requirements' }
    const draft = editRun(saved)
    expect(effectiveMode(draft)).toBe('AnalyzeOnly')
    draft.workflowId = ''
    expect(effectiveMode(draft)).toBe('ReviewOnly')
    expect(saved.workflowId).toBe('captured')
  })

  it('keeps browser scope separate between drafts and preserves site-bearing Jira links', () => {
    const first = blankRun([])
    first.checkOptions.allowedActions = 'Inspect settings only'
    expect(blankRun([]).checkOptions.allowedActions).not.toBe(first.checkOptions.allowedActions)
    const saved = savedRun()
    saved.autoTicket = false; saved.source = 'Jira'; saved.sourceTicketId = 'APP-1'
    saved.ticketUrl = 'https://example.invalid/browse/APP-1'
    const draft = editRun(saved)
    draft.checkOptions.scenarios = 'New unsaved scenario'
    expect(draft.ticket).toBe(saved.ticketUrl)
    expect(saved.checkOptions.scenarios).toBe('')
    expect(editRun(savedRun()).ticket).toBe('')
  })
})
