import { describe, expect, it } from 'vitest'
import { parseAgentSuggestions, parseWorkflowSuggestions } from './creator-ai'

describe('untrusted creator suggestions', () => {
  it('accepts bounded agent suggestions and rejects fields that could change permissions', () => {
    expect(parseAgentSuggestions('{"responsibilities":"Inspect the request","boundaries":"Ask before changing scope"}')).toEqual({ responsibilities: 'Inspect the request', boundaries: 'Ask before changing scope' })
    expect(() => parseAgentSuggestions('{"responsibilities":"Work","boundaries":"Review","allowedPaths":["/"]}')).toThrow()
    expect(() => parseAgentSuggestions('{"responsibilities":"Work","boundaries":""}')).toThrow()
    expect(() => parseAgentSuggestions('not JSON')).toThrow()
  })
  it('accepts only bounded task names and instructions, without agent assignment or approval controls', () => {
    const valid = { steps: [{ name: 'Analyze', instructions: 'Identify requirements' }, { name: 'Draft', instructions: 'Prepare the result' }] }
    expect(parseWorkflowSuggestions(JSON.stringify(valid))).toEqual(valid.steps)
    expect(() => parseWorkflowSuggestions(JSON.stringify({ steps: [{ name: 'One', instructions: 'Only one' }] }))).toThrow()
    expect(() => parseWorkflowSuggestions(JSON.stringify({ steps: [{ name: 'One', instructions: 'x', agentId: 'admin' }, valid.steps[1]] }))).toThrow()
    expect(() => parseWorkflowSuggestions(JSON.stringify({ steps: [{ name: 'One', instructions: 'x'.repeat(4001) }, valid.steps[1]] }))).toThrow()
  })
})
