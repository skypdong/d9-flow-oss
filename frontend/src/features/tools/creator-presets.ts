/**
 * Goal and role labels for Agent Creator templates.
 */
export const creatorGoals = [
  { id: 'jira-analysis', role: 'BA / Business analyst', label: 'Analyze a Jira ticket' },
  { id: 'acceptance-criteria', role: 'PO / Product owner', label: 'Write acceptance criteria' },
  { id: 'feature-test', role: 'QA / Quality assurance', label: 'Test a feature' },
] as const

export const contentCreatorRole = 'Content creator'
export const operationsCoordinatorRole = 'Operations coordinator'

/** Shared role suggestions; saved agents remain separately editable in the Agents catalog. */
export const roleGroups: ReadonlyArray<{ label: string; roles: ReadonlyArray<{ id: string; role: string }> }> = [
  { label: 'Software and product', roles: [
    { id: 'development-lead', role: 'Development lead' },
    { id: 'qa-lead', role: 'QA lead' },
    { id: 'engineering-manager', role: 'Engineering manager' },
    { id: 'technical-architect', role: 'Technical architect' },
    { id: 'software-developer', role: 'Software developer' },
    ...creatorGoals.map(({ id, role }) => ({ id, role })),
    { id: 'ux-designer', role: 'UX designer' },
    { id: 'devops-engineer', role: 'DevOps engineer' },
    { id: 'security-specialist', role: 'Security specialist' },
    { id: 'data-analyst', role: 'Data analyst' },
  ] },
  { label: 'Business and professional', roles: [
    { id: 'lawyer', role: 'Lawyer' },
    { id: 'doctor', role: 'Doctor' },
    { id: 'educator', role: 'Educator' },
    { id: 'researcher', role: 'Researcher' },
    { id: 'customer-support', role: 'Customer support specialist' },
    { id: 'operations', role: operationsCoordinatorRole },
    { id: 'project-manager', role: 'Project manager' },
    { id: 'marketer', role: 'Marketer' },
  ] },
  { label: 'Creative', roles: [
    { id: 'content', role: contentCreatorRole },
    { id: 'singer', role: 'Singer' },
    { id: 'writer', role: 'Writer' },
    { id: 'designer', role: 'Designer' },
  ] },
]

export const suggestedRoles = roleGroups.flatMap(group => group.roles)

/**
 * Prompt Creator perspectives. The first option is the default general role.
 */
export const promptRoles = [
  'General',
  ...suggestedRoles.map(({ role }) => role),
] as const
