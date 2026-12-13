import { MarkerType } from '@xyflow/react'
import type { Connection, Edge, Node } from '@xyflow/react'

export const graphLimits = { steps: 200, connections: 500, name: 120, instructions: 4000, coordinate: 1_000_000 }
export const stepKinds = [
  { type: 'start', label: 'Start', icon: '▷', description: 'Begin this workflow.' },
  { type: 'jira', label: 'Jira ticket', icon: '⌕', description: 'Represent ticket context.' },
  { type: 'agent', label: 'Agent task', icon: '✦', description: 'Assign focused work.' },
  { type: 'custom', label: 'Custom step', icon: '◇', description: 'Define an agent task.' },
  { type: 'review', label: 'Human review', icon: '✓', description: 'Review before continuing.' },
  { type: 'end', label: 'Finish', icon: '◎', description: 'Complete the workflow.' },
] as const
export const creationStepKinds = stepKinds.filter(kind => kind.type !== 'start' && kind.type !== 'end')

/**

 * Persisted task contract shared with the existing dashboard.

 */
export type Step = {
  id: string
  type: string
  name: string
  instructions: string
  agentId: string
  agentRole: string
  skillIds?: string[]
  skillSnapshots?: import('../skills/SkillsPage').Skill[]
  x: number
  y: number
}
/**
 * Directed graph link independent of React Flow rendering details.
 */
export type Link = { from: string; to: string }
/**
 * Server-owned workflow metadata and editable graph.
 */
export type Workflow = {
  id: string
  name: string
  createdAt: string
  updatedAt: string
  steps: Step[]
  connections: Link[]
}
/**
 * Canvas node data retains every persisted task field.
 */
export type StepNode = Node<Step, 'step'>
export const edgeDefaults = { type: 'default', markerEnd: { type: MarkerType.ArrowClosed } }

/**
 * Adapts stored coordinates into React Flow positions without altering the DTO.
 * @param workflow Saved definition returned by the API.
 * @returns Controlled nodes and edges ready for canvas interaction.
 */
export function toCanvas(workflow: Workflow): { nodes: StepNode[]; edges: Edge[] } {
  return {
    nodes: workflow.steps.map(step => ({ id: step.id, type: 'step', position: { x: step.x, y: step.y }, data: { ...step } })),
    edges: workflow.connections.map(link => ({ id: link.from + ':' + link.to, source: link.from, target: link.to, ...edgeDefaults })),
  }
}

/**
 * Excludes selection, viewport, and other library state from the saved graph.
 * @param workflow Metadata belonging to the current draft.
 * @param nodes Current node positions and task data.
 * @param edges Current directed connections.
 * @returns The existing d9 Flow JSON shape.
 */
export function toWorkflow(workflow: Workflow, nodes: StepNode[], edges: Edge[]): Workflow {
  return {
    ...workflow,
    steps: nodes.map(node => ({ ...node.data, id: node.id, x: node.position.x, y: node.position.y })),
    connections: edges.map(edge => ({ from: edge.source, to: edge.target })),
  }
}

/**
 * Compares editable workflow data independently of save timestamps and canvas state.
 * @param left Current workflow draft.
 * @param right Last accepted workflow draft.
 * @returns Whether both contain the same workflow name, steps, and links.
 */
export function sameWorkflowContent(left: Workflow, right: Workflow): boolean {
  return left.name === right.name
    && left.steps.length === right.steps.length
    && left.connections.length === right.connections.length
    && left.steps.every((step, index) => {
      const other = right.steps[index]
      return step.id === other.id && step.type === other.type && step.name === other.name
        && step.instructions === other.instructions && step.agentId === other.agentId && step.agentRole === other.agentRole
        && JSON.stringify(step.skillIds ?? []) === JSON.stringify(other.skillIds ?? [])
        && step.x === other.x && step.y === other.y
    })
    && left.connections.every((link, index) => link.from === right.connections[index].from && link.to === right.connections[index].to)
}

/**
 * Allows branches and joins while rejecting links the server cannot accept.
 * @param link Proposed source and target.
 * @param nodes Current graph nodes.
 * @param edges Current graph edges.
 * @returns An explanation when the proposed connection is invalid.
 */
export function connectionProblem(link: Connection | Edge, nodes: StepNode[], edges: Edge[]): string | undefined {
  const source = nodes.find(node => node.id === link.source)
  const target = nodes.find(node => node.id === link.target)
  if (!source || !target) return 'Connect two existing steps.'
  if (source.id === target.id) return 'A step cannot connect to itself.'
  if (source.data.type === 'end' || target.data.type === 'start') return 'Connect from Start toward Finish.'
  if (edges.length >= graphLimits.connections) return 'The connection limit has been reached.'
  if (edges.some(edge => edge.source === link.source && edge.target === link.target)) return 'These steps are already connected.'
  const pending = [target.id]
  const visited = new Set<string>()
  while (pending.length) {
    const id = pending.pop()!
    if (id === source.id) return 'This connection would create a cycle.'
    if (visited.has(id)) continue
    visited.add(id)
    pending.push(...edges.filter(edge => edge.source === id).map(edge => edge.target))
  }
}

/**
 * Produces a blank draft with no sample nodes or links.
 * @returns A new workflow identity whose timestamps will be assigned by the server.
 */
export function blankWorkflow(): Workflow {
  return { id: crypto.randomUUID(), name: '', createdAt: '', updatedAt: '', steps: [], connections: [] }
}
