import { describe, expect, it } from 'vitest'
import { exportWorkflow, parseWorkflow, workflowDraft, maxWorkflowBytes } from './portable-workflow'
import type { Workflow } from './graph'
import type { AgentConfiguration } from '../../lib/catalogs'
import type { Skill } from '../skills/SkillsPage'

const agents: AgentConfiguration[] = [{ agent: { id: 'a', name: 'Reviewer', description: '', context: '', scope: '', mustDo: '', mustNotDo: '', allowedPaths: ['private/path'], isBuiltIn: false }, model: '', reasoningEffort: '' }]
const skills: Skill[] = [{ id: 's', name: 'Test skill', description: '', instructions: 'Private guidance', expectedOutput: '', suggestedRoles: '', active: true, version: 1, isBuiltIn: false }]
const flow: Workflow = { id: 'private-workflow-id', name: 'Review flow', createdAt: 'old', updatedAt: 'old', steps: [{ id: 'one', name: 'Review', type: 'agent', instructions: 'Inspect changes', agentId: 'a', agentRole: 'Reviewer', skillIds: ['s'], x: 42, y: 10 }, { id: 'two', name: 'Approve', type: 'review', instructions: '', agentId: '', agentRole: '', x: 300, y: 10 }], connections: [{ from: 'one', to: 'two' }] }

describe('workflow import and export', () => {
  it('exports graph and references without identity, timestamps, or catalog definitions', () => {
    const json = exportWorkflow(flow, agents, skills)
    expect(json).not.toContain('private-workflow-id')
    expect(json).not.toContain('private/path')
    expect(json).not.toContain('Private guidance')
    const parsed = parseWorkflow(json)
    expect(parsed.steps[0].agent).toEqual({ id: 'a', name: 'Reviewer' })
    expect(parsed.steps[0].skills).toEqual([{ id: 's', name: 'Test skill' }])
    const draft = workflowDraft(parsed, { 'one:agent': 'a', 'one:skill:0': 's' }, agents)
    expect(draft.id).not.toBe(flow.id)
    expect(draft.steps[0].id).not.toBe('one')
    expect(draft.steps[0]).toMatchObject({ agentId: 'a', skillIds: ['s'], instructions: 'Inspect changes', x: 42 })
    expect(draft.connections).toEqual([{ from: draft.steps[0].id, to: draft.steps[1].id }])
  })
  it('does not resolve assignments without explicit choices', () => {
    const draft = workflowDraft(parseWorkflow(exportWorkflow(flow, agents, skills)), {}, agents)
    expect(draft.steps[0]).toMatchObject({ agentId: '', agentRole: '', skillIds: [] })
  })
  it('rejects invalid fields, excessive size, dangling links, and cycles', () => {
    const envelope = JSON.parse(exportWorkflow(flow, agents, skills))
    expect(() => parseWorkflow('x'.repeat(maxWorkflowBytes + 1))).toThrow('4 MB')
    envelope.data.steps[0].skillSnapshots = [{ instructions: 'forged' }]
    expect(() => parseWorkflow(JSON.stringify(envelope))).toThrow('unsupported')
    delete envelope.data.steps[0].skillSnapshots
    envelope.data.connections.push({ from: 'two', to: 'missing' })
    expect(() => parseWorkflow(JSON.stringify(envelope))).toThrow('invalid')
    envelope.data.connections[1].to = 'one'
    expect(() => parseWorkflow(JSON.stringify(envelope))).toThrow('cycle')
  })
})
