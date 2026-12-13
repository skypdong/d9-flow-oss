import { applyNodeChanges } from '@xyflow/react'
import { describe, expect, it } from 'vitest'
import { blankWorkflow, connectionProblem, sameWorkflowContent, toCanvas, toWorkflow } from './graph'
import type { Workflow } from './graph'

/**

 * Provides persisted assignments, instructions, and signed positions for round-trip checks.

 */
function fixture(): Workflow {
  return {
    id: 'ba', name: 'BA work', createdAt: '2026-11-18T00:00:00Z', updatedAt: '2026-11-18T00:00:00Z',
    steps: ['start', 'left', 'right', 'join'].map((id, index) => ({
      id, type: index === 0 ? 'start' : 'custom', name: id, instructions: 'Task ' + id,
      agentId: 'ba-agent', agentRole: 'BA', x: -5000 + index * 600, y: -3000 + index * 100,
    })),
    connections: [{ from: 'start', to: 'left' }, { from: 'start', to: 'right' }, { from: 'left', to: 'join' }],
  }
}

describe('workflow canvas contract', () => {
  it('creates a blank draft with a stable new identity', () => {
    const first = blankWorkflow()
    expect(first.steps).toEqual([])
    expect(first.connections).toEqual([])
    expect(first.id).not.toBe(blankWorkflow().id)
  })

  it('preserves every persisted field and omits React Flow state', () => {
    const workflow = fixture()
    const canvas = toCanvas(workflow)
    canvas.nodes[0].selected = true
    canvas.nodes[0].dragging = true
    expect(toWorkflow(workflow, canvas.nodes, canvas.edges)).toEqual(workflow)
    expect(JSON.stringify(toWorkflow(workflow, canvas.nodes, canvas.edges))).not.toContain('markerEnd')
  })

  it('ignores a final position event with saved coordinates and detects an actual move', () => {
    const workflow = fixture()
    const { nodes, edges } = toCanvas(workflow)
    const node = nodes[0]
    const ended = applyNodeChanges([{ id: node.id, type: 'position', position: { ...node.position }, dragging: false }], nodes)
    expect(sameWorkflowContent(toWorkflow(workflow, ended, edges), workflow)).toBe(true)

    const moved = applyNodeChanges([{ id: node.id, type: 'position', position: { x: node.position.x + 40, y: node.position.y } }], ended)
    expect(sameWorkflowContent(toWorkflow(workflow, moved, edges), workflow)).toBe(false)
  })

  it('compares editable text and directed links without treating save timestamps as edits', () => {
    const workflow = fixture()
    expect(sameWorkflowContent({ ...workflow, updatedAt: '2026-11-24T00:00:00Z' }, workflow)).toBe(true)
    expect(sameWorkflowContent({ ...workflow, name: 'Changed workflow' }, workflow)).toBe(false)
    const { nodes, edges } = toCanvas(workflow)
    nodes[0].data = { ...nodes[0].data, instructions: 'Changed task' }
    expect(sameWorkflowContent(toWorkflow(workflow, nodes, edges), workflow)).toBe(false)
    expect(sameWorkflowContent({ ...workflow, connections: workflow.connections.slice(1) }, workflow)).toBe(false)
  })

  it('stores moved nodes at signed world coordinates without changing links', () => {
    const workflow = fixture()
    const canvas = toCanvas(workflow)
    canvas.nodes[0].position = { x: -25000, y: 18000 }
    const saved = toWorkflow(workflow, canvas.nodes, canvas.edges)
    expect(saved.steps[0]).toMatchObject({ x: -25000, y: 18000, agentId: 'ba-agent' })
    expect(saved.connections).toEqual(workflow.connections)
  })

  it('allows the second parent of a diamond join', () => {
    const { nodes, edges } = toCanvas(fixture())
    expect(connectionProblem({ source: 'right', target: 'join', sourceHandle: null, targetHandle: null }, nodes, edges)).toBeUndefined()
  })

  it('allows additional outgoing branches', () => {
    const { nodes, edges } = toCanvas(fixture())
    expect(connectionProblem({ source: 'start', target: 'join', sourceHandle: null, targetHandle: null }, nodes, edges)).toBeUndefined()
  })

  it('rejects a cycle, duplicate, self-link, missing node, and incoming Start link', () => {
    const { nodes, edges } = toCanvas(fixture())
    for (const [source, target] of [['join', 'left'], ['start', 'left'], ['left', 'left'], ['missing', 'join'], ['left', 'start']]) {
      expect(connectionProblem({ source, target, sourceHandle: null, targetHandle: null }, nodes, edges)).toBeTypeOf('string')
    }
  })

  it('rejects outgoing links from a Finish step', () => {
    const { nodes, edges } = toCanvas(fixture())
    nodes[3].data.type = 'end'
    expect(connectionProblem({ source: 'join', target: 'right', sourceHandle: null, targetHandle: null }, nodes, edges)).toBeTypeOf('string')
  })
})
