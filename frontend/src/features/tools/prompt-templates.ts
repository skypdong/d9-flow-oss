import { localPromptLibrary } from './prompt-library'

/** A small set of plain-language choices, with specialist guidance available when useful. */
export const promptWorkTypes = [
  { id: 'general', label: 'No preference', guidance: '' },
  { id: 'build', label: 'Build something', guidance: 'Identify the desired outcome, important constraints, and missing decisions. Use the supplied details, propose focused work, and explain how to check the result.' },
  { id: 'fix', label: 'Fix a problem', guidance: 'Separate the observed problem from possible causes. Investigate the evidence, identify what needs clarification, and propose a focused fix and a way to check it. Do not claim a cause or successful fix without evidence.' },
  { id: 'review', label: 'Review work', guidance: 'Review the supplied work against the requested outcome. Identify actionable issues and their impact, cite supporting evidence, and distinguish uncertainty from confirmed findings. Do not invent issues.' },
  { id: 'test', label: 'Plan tests', guidance: 'Identify important scenarios, boundaries, and failure cases. Describe setup, actions, and observable expected results; note missing information and do not claim tests were run unless verified.' },
]

/** Local starting points; they do not call a model or grant permissions. */
export const promptTemplates = [
  { id: 'general', label: 'General task', guidance: '' },
  { id: 'feature', label: 'Development · Implement a feature', guidance: 'Identify the affected behavior and dependencies. Propose focused changes and meaningful validation. Flag missing requirements before making assumptions.' },
  { id: 'bug', label: 'Development · Investigate a bug', guidance: 'Reproduce or trace the reported behavior when possible. Identify a likely cause, propose a focused fix, and describe how to verify it.' },
  { id: 'review', label: 'Development · Review code', guidance: 'Look for actionable defects, regressions, and missing validation. Cite relevant evidence and distinguish findings from uncertainty.' },
  { id: 'test-plan', label: 'QA · Create a test plan', guidance: 'Cover important user paths, boundaries, failure cases, and test data. State expected results and identify coverage gaps.' },
  { id: 'test-cases', label: 'QA · Write test cases', guidance: 'Write reproducible steps and expected results for each case. Include negative and boundary cases where relevant.' },
  { id: 'defect', label: 'QA · Prepare a defect report', guidance: 'Organize observed behavior, reproduction steps, expected and actual results, environment, and available evidence. Mark unverified details clearly.' },
  ...localPromptLibrary,
]

export function buildGuidedPrompt(input: { role: string; task: string; context: string; constraints: string; output: string; guidance: string; behavior?: string; examples?: string; acceptance?: string }): string {
  return [
    input.role && `Role\n${input.role}`,
    `Task\n${input.task.trim()}`,
    input.context.trim() && `Context\n${input.context.trim()}`,
    input.behavior?.trim() && `Inputs and behavior\n${input.behavior.trim()}`,
    input.examples?.trim() && `Examples and edge cases\n${input.examples.trim()}`,
    input.constraints.trim() && `Constraints\n${input.constraints.trim()}`,
    input.acceptance?.trim() && `Acceptance criteria\n${input.acceptance.trim()}`,
    input.output.trim() && `Expected result\n${input.output.trim()}`,
    input.guidance && `Suggested approach\n${input.guidance}`,
    'Call out assumptions and questions when information is missing.',
  ].filter(Boolean).join('\n\n')
}
