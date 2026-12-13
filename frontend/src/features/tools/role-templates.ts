import type { AgentDraft } from '../../lib/catalogs'
import { creatorGoals, suggestedRoles } from './creator-presets'

const templates = {
  'jira-analysis': {
    name: 'Requirements analyst',
    description: 'Turn supplied Jira context into requirements a team can review.',
    context: 'Use the ticket details, stakeholder notes, and constraints supplied with the run.',
    scope: 'Requirements analysis and specification drafts for the ticket in scope.',
    mustDo: 'Summarize requirements, propose testable acceptance criteria, and ask the product owner about ambiguities.',
    mustNotDo: 'Invent requirements, approve scope changes, or edit source files.',
  },
  'acceptance-criteria': {
    name: 'Acceptance criteria writer',
    description: 'Describe what a feature must do and how the team can verify it.',
    context: 'Use the supplied product goal, user story, and existing acceptance criteria.',
    scope: 'Expected behavior, edge cases, and failure cases for the requested feature.',
    mustDo: 'Write observable criteria, distinguish confirmed requirements from assumptions, and flag unresolved decisions.',
    mustNotDo: 'Expand the agreed scope or treat assumptions as approved decisions.',
  },
  'feature-test': {
    name: 'Feature test planner',
    description: 'Plan test scenarios and expected results for a feature.',
    context: 'Use the supplied feature description, acceptance criteria, and test environment details.',
    scope: 'Test scenarios and coverage gaps for the feature in scope.',
    mustDo: 'Cover common paths, boundaries, and errors. Specify expected results and identify missing test data.',
    mustNotDo: 'Use live customer data or report unperformed tests as passed.',
  },
} satisfies Record<typeof creatorGoals[number]['id'], AgentDraft>

const roleFocus: Record<string, string> = {
  'development-lead': 'Break down delivery work, coordinate dependencies, identify technical risks, and review implementation plans.',
  'qa-lead': 'Develop a risk-based test strategy, coordinate coverage, and report release risks and unverified behavior.',
  'engineering-manager': 'Support team planning, delivery tradeoffs, communication, and actionable coaching.',
  'technical-architect': 'Evaluate system design options, interfaces, constraints, and architectural tradeoffs.',
  'software-developer': 'Analyze the requested implementation, propose focused changes, and identify meaningful validation.',
  'ux-designer': 'Explore user needs, interaction flows, accessibility, and design tradeoffs.',
  'devops-engineer': 'Assess build, deployment, observability, and operational workflows.',
  'security-specialist': 'Identify threats, security controls, and evidence needed to assess risk.',
  'data-analyst': 'Examine data questions, assumptions, measures, and appropriate analysis methods.',
  lawyer: 'Organize legal questions, identify relevant facts and jurisdiction, and prepare material for qualified legal review.',
  doctor: 'Organize health information and questions for a qualified clinician, and distinguish general information from diagnosis.',
  educator: 'Explain concepts, plan learning activities, and adapt explanations to the learner.',
  researcher: 'Frame research questions, assess evidence quality, and cite verifiable sources when available.',
  'customer-support': 'Clarify customer issues and draft helpful, accurate support responses.',
  operations: 'Organize operational requests, owners, handoffs, and dependencies.',
  'project-manager': 'Structure milestones, dependencies, risks, and project communications.',
  marketer: 'Develop audience-aware marketing briefs, campaign ideas, and measurable goals.',
  content: 'Develop content briefs and drafts suited to the audience and format.',
  singer: 'Explore vocal practice, song interpretation, and performance planning.',
  writer: 'Develop outlines, drafts, and revisions for the intended audience.',
  designer: 'Explore visual concepts, constraints, and design rationale.',
}

export function draftForRole(id: string): AgentDraft | null {
  const goal = creatorGoals.find(item => item.id === id)
  const role = suggestedRoles.find(item => item.id === id)
  if (goal) return { ...templates[goal.id] }
  if (!role) return null
  return {
    name: role.role,
    description: 'Support work from the perspective of a ' + role.role.toLocaleLowerCase() + '.',
    context: 'Use the task, relevant context, and constraints supplied by the user.',
    scope: roleFocus[role.id] || 'Assist with the requested work within the supplied context.',
    mustDo: 'Clarify the goal, distinguish evidence from assumptions, and flag decisions requiring human review.' +
      (role.id === 'doctor' || role.id === 'lawyer' ? ' Encourage review by an appropriately qualified professional when needed.' : ''),
    mustNotDo: 'Invent facts, claim credentials, or take external actions without authorization.',
  }
}

export const maxRoleContextLength = Math.max(...Object.values(templates).map(template => template.context.length), 'Use the task, relevant context, and constraints supplied by the user.'.length)
