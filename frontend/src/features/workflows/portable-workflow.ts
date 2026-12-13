import { blankWorkflow, graphLimits, stepKinds } from './graph'
import type { Workflow } from './graph'
import type { AgentConfiguration } from '../../lib/catalogs'
import type { Skill } from '../skills/SkillsPage'

export const maxWorkflowBytes = 4 * 1024 * 1024
type Ref = { id: string; name: string }
type PortableStep = { id: string; type: string; name: string; instructions: string; x: number; y: number; agent: Ref | null; skills: Ref[] }
export type PortableWorkflow = { name: string; steps: PortableStep[]; connections: { from: string; to: string }[] }

function object(value: unknown, keys: string[], label: string): Record<string, unknown> {
  if (!value || typeof value !== 'object' || Array.isArray(value) || Object.keys(value).some(key => !keys.includes(key))) throw new Error(`${label} has unsupported or missing content.`)
  return value as Record<string, unknown>
}
function text(value: unknown, limit: number, label: string, required = false): string {
  if (typeof value !== 'string' || value.length > limit || (required && !value.trim()) || /[\u0000-\u0008\u000b-\u001f\u007f]/.test(value)) throw new Error(`${label} is invalid or exceeds ${limit} characters.`)
  return value
}
function reference(value: unknown): Ref {
  const ref = object(value, ['id', 'name'], 'Reference')
  const id = text(ref.id, 100, 'Reference ID'), name = text(ref.name, 120, 'Reference name')
  if (!id && !name.trim()) throw new Error('A reference must contain an ID or name.')
  return { id, name }
}

export function exportWorkflow(workflow: Workflow, agents: AgentConfiguration[], skills: Skill[]): string {
  const steps: PortableStep[] = workflow.steps.map(step => ({
    id: step.id, type: step.type, name: step.name, instructions: step.instructions, x: step.x, y: step.y,
    agent: step.agentId || step.agentRole ? { id: step.agentId, name: agents.find(item => item.agent.id === step.agentId)?.agent.name || step.agentRole || '' } : null,
    skills: (step.skillIds ?? []).map(id => ({ id, name: skills.find(skill => skill.id === id)?.name || '' })),
  }))
  const data: PortableWorkflow = { name: workflow.name, steps, connections: workflow.connections.map(({ from, to }) => ({ from, to })) }
  const result = JSON.stringify({ format: 'd9-flow-workflow', version: 1, data }, null, 2) + '\n'
  if (new TextEncoder().encode(result).length > maxWorkflowBytes) throw new Error('Workflow export exceeds the 4 MB import limit.')
  return result
}

export function parseWorkflow(content: string): PortableWorkflow {
  if (new TextEncoder().encode(content).length > maxWorkflowBytes) throw new Error('The workflow file exceeds 4 MB.')
  let raw: unknown
  try { raw = JSON.parse(content) } catch { throw new Error('Choose a valid d9 Flow workflow JSON file.') }
  const envelope = object(raw, ['format', 'version', 'data'], 'Workflow file')
  if (envelope.format !== 'd9-flow-workflow' || envelope.version !== 1) throw new Error('Choose a supported d9 Flow workflow JSON export (version 1).')
  const data = object(envelope.data, ['name', 'steps', 'connections'], 'Workflow')
  const name = text(data.name, graphLimits.name, 'Workflow name', true)
  if (!Array.isArray(data.steps) || !data.steps.length || data.steps.length > graphLimits.steps || !Array.isArray(data.connections) || data.connections.length > graphLimits.connections) throw new Error('Workflow step or connection count is invalid.')
  const ids = new Set<string>()
  const steps: PortableStep[] = data.steps.map((item: unknown) => {
    const step = object(item, ['id', 'type', 'name', 'instructions', 'x', 'y', 'agent', 'skills'], 'Step')
    const id = text(step.id, 100, 'Step ID', true)
    if (!/^[a-z0-9][a-z0-9_-]*$/i.test(id) || ids.has(id)) throw new Error('Step IDs must be valid and unique.')
    ids.add(id)
    const type = text(step.type, 20, 'Step type', true)
    if (!stepKinds.some(kind => kind.type === type)) throw new Error('A step has an unsupported type.')
    if (typeof step.x !== 'number' || !Number.isFinite(step.x) || Math.abs(step.x) > graphLimits.coordinate || typeof step.y !== 'number' || !Number.isFinite(step.y) || Math.abs(step.y) > graphLimits.coordinate) throw new Error('A step has an invalid position.')
    if (!Array.isArray(step.skills) || step.skills.length > 3) throw new Error('A step has too many skill references.')
    const agent = step.agent === null ? null : reference(step.agent)
    const skills = step.skills.map(reference)
    if ((!['agent', 'custom'].includes(type) && (agent || skills.length)) || new Set(skills.map(item => item.id)).size !== skills.length) throw new Error('A step has invalid agent or skill references.')
    return { id, type, name: text(step.name, graphLimits.name, 'Step name', true), instructions: text(step.instructions, graphLimits.instructions, 'Step instructions'), x: step.x, y: step.y, agent, skills }
  })
  if (steps.reduce((count, step) => count + step.skills.length, 0) > 30) throw new Error('A workflow may reference at most 30 skills.')
  const links = new Set<string>(), outgoing = new Map(steps.map(step => [step.id, [] as string[]])), incoming = new Map(steps.map(step => [step.id, 0]))
  const connections = data.connections.map((item: unknown) => {
    const link = object(item, ['from', 'to'], 'Connection')
    const from = text(link.from, 100, 'Connection source', true), to = text(link.to, 100, 'Connection target', true)
    const source = steps.find(step => step.id === from), target = steps.find(step => step.id === to)
    if (!source || !target || from === to || source.type === 'end' || target.type === 'start' || links.has(`${from}:${to}`)) throw new Error('A connection is invalid or duplicated.')
    links.add(`${from}:${to}`); outgoing.get(from)!.push(to); incoming.set(to, incoming.get(to)! + 1)
    return { from, to }
  })
  const queue = steps.filter(step => incoming.get(step.id) === 0).map(step => step.id)
  for (let i = 0; i < queue.length; i++) for (const target of outgoing.get(queue[i])!) { incoming.set(target, incoming.get(target)! - 1); if (incoming.get(target) === 0) queue.push(target) }
  if (queue.length !== steps.length) throw new Error('Workflow connections cannot contain a cycle.')
  return { name, steps, connections }
}

export function workflowDraft(data: PortableWorkflow, assignments: Record<string, string>, agents: AgentConfiguration[]): Workflow {
  const remap = new Map(data.steps.map(step => [step.id, crypto.randomUUID()]))
  return { ...blankWorkflow(), name: data.name, steps: data.steps.map(step => {
    const agentId = assignments[`${step.id}:agent`] || ''
    return { id: remap.get(step.id)!, type: step.type, name: step.name, instructions: step.instructions, x: step.x, y: step.y, agentId, agentRole: agents.find(item => item.agent.id === agentId)?.agent.name || '', skillIds: step.skills.map((_, i) => assignments[`${step.id}:skill:${i}`]).filter(Boolean) }
  }), connections: data.connections.map(link => ({ from: remap.get(link.from)!, to: remap.get(link.to)! })) }
}
