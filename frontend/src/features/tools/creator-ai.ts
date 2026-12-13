import { request } from '../../lib/api'
import { graphLimits } from '../workflows/graph'
import { catalogLimits } from '../../lib/catalogs'

type AgentSuggestions = { responsibilities: string; boundaries: string }
export type SuggestedStep = { name: string; instructions: string }

function object(value: unknown): value is Record<string, unknown> {
  return typeof value === 'object' && value !== null && !Array.isArray(value)
}
function text(value: unknown, limit: number): value is string {
  return typeof value === 'string' && Boolean(value.trim()) && value.length <= limit
}
function parse(raw: string): unknown {
  try { return JSON.parse(raw) } catch { throw new Error('AI returned an invalid draft. Your inputs are unchanged; try again or turn AI off.') }
}
export function parseAgentSuggestions(raw: string): AgentSuggestions {
  const value = parse(raw)
  if (!object(value) || Object.keys(value).sort().join(',') !== 'boundaries,responsibilities' || !text(value.responsibilities, catalogLimits.text) || !text(value.boundaries, catalogLimits.text)) throw new Error('AI returned an invalid agent draft. Your inputs are unchanged; try again or turn AI off.')
  return { responsibilities: value.responsibilities.trim(), boundaries: value.boundaries.trim() }
}
export function parseWorkflowSuggestions(raw: string): SuggestedStep[] {
  const value = parse(raw)
  if (!object(value) || Object.keys(value).join(',') !== 'steps' || !Array.isArray(value.steps) || value.steps.length < 2 || value.steps.length > 5) throw new Error('AI returned an invalid workflow draft. Your inputs are unchanged; try again or turn AI off.')
  return value.steps.map((step: unknown) => {
    if (!object(step) || Object.keys(step).sort().join(',') !== 'instructions,name' || !text(step.name, graphLimits.name) || !text(step.instructions, graphLimits.instructions)) throw new Error('AI returned an invalid workflow step. Your inputs are unchanged; try again or turn AI off.')
    return { name: step.name.trim(), instructions: step.instructions.trim() }
  })
}
export async function improveCreator(kind: 'agent-create' | 'workflow-create', input: string, configurationId: string): Promise<string> {
  const result = await request<{ prompt: string }>('/api/tools/prompt/improve-bound', {
    method: 'POST', headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify({ request: input, workType: kind, consent: true, configurationId }),
  })
  if (typeof result.prompt !== 'string' || !result.prompt.trim()) throw new Error('AI returned an empty draft. Your inputs are unchanged; try again or turn AI off.')
  return result.prompt
}
