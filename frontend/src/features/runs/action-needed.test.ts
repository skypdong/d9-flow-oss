import { describe, expect, it } from 'vitest'
import type { RunSummary } from '../../lib/runs'
import { actionNeeded } from './action-needed'

describe('action-needed summaries', () => {
  it('labels server-projected review and input requests', () => {
    expect(actionNeeded({ actionNeeded: 'simulation-review' } as RunSummary)?.label).toBe('Simulation review needed')
    expect(actionNeeded({ actionNeeded: 'analysis-input' } as RunSummary)?.label).toBe('Input needed')
  })
  it('does not show stale, unknown, or missing requests', () => {
    expect(actionNeeded({ actionNeeded: 'analysis-input', outputsStale: true } as RunSummary)).toBeNull()
    expect(actionNeeded({ actionNeeded: 'unexpected' } as unknown as RunSummary)).toBeNull()
    expect(actionNeeded({} as RunSummary)).toBeNull()
  })
})
