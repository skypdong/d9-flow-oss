import { suggestedRoles } from '../tools/creator-presets'

type Suggestion = { name: string; instructions: string }
const suggestions: Record<string, Suggestion[]> = {
  marketer: [
    { name: 'Plan a campaign', instructions: 'Identify the audience, objective, message, channels, and measures of success. Flag missing information.' },
    { name: 'Draft a promotion', instructions: 'Prepare promotional content for the supplied audience and offer. Mark claims that need verification.' },
    { name: 'Review campaign results', instructions: 'Summarize supplied campaign results, compare them with the stated goals, and identify questions for follow-up.' },
  ],
  content: [
    { name: 'Create a content brief', instructions: 'Describe the audience, purpose, format, tone, and key message using the supplied context.' },
    { name: 'Draft content', instructions: 'Draft the requested content. Highlight claims and details that need editorial review.' },
    { name: 'Revise a draft', instructions: 'Improve the supplied draft for its audience and format. Flag changes or claims that need editorial review.' },
  ],
  lawyer: [
    { name: 'Organize legal questions', instructions: 'Summarize the supplied facts, jurisdiction, open questions, and missing documents for a qualified lawyer to review.' },
    { name: 'Summarize a document', instructions: 'Summarize the supplied document and flag clauses and questions for qualified legal review. Do not invent facts.' },
    { name: 'Prepare a review checklist', instructions: 'Create a checklist of issues and missing information for a qualified lawyer to review, using only the supplied context.' },
  ],
  doctor: [
    { name: 'Organize health information', instructions: 'Organize the supplied information and questions for a qualified clinician. Do not diagnose or invent clinical facts.' },
    { name: 'Prepare patient questions', instructions: 'Draft clear questions for a qualified clinician based on the supplied information. Avoid diagnosis or treatment decisions.' },
    { name: 'Summarize care information', instructions: 'Summarize supplied care information in plain language for review by a qualified clinician. Do not add treatment advice.' },
  ],
  singer: [
    { name: 'Plan a performance', instructions: 'Outline a performance plan using the supplied audience, duration, style, and available material.' },
    { name: 'Prepare a practice plan', instructions: 'Organize a practical rehearsal schedule from the supplied goals and available time.' },
    { name: 'Review a song set', instructions: 'Organize the supplied songs into a proposed set and explain the pacing and remaining choices.' },
  ],
  'jira-analysis': [
    { name: 'Clarify requirements', instructions: 'Summarize the supplied request, constraints, and questions that need a decision.' },
    { name: 'Draft acceptance criteria', instructions: 'Write testable acceptance criteria and flag assumptions for review.' },
    { name: 'Map stakeholders and questions', instructions: 'List the stakeholders and open questions mentioned in the supplied request. Do not invent owners.' },
  ],
  'feature-test': [
    { name: 'Plan test scenarios', instructions: 'Identify important scenarios, expected results, and gaps from the supplied feature description.' },
    { name: 'Review test coverage', instructions: 'Review the supplied evidence and identify untested behavior. Do not claim unrun tests passed.' },
    { name: 'Summarize test findings', instructions: 'Summarize supplied test results, failures, skipped checks, and remaining risks.' },
  ],
  'project-manager': [
    { name: 'Plan project milestones', instructions: 'Use the supplied goals and constraints to propose milestones, dependencies, and questions for the team.' },
    { name: 'Prepare a status update', instructions: 'Summarize supplied progress, risks, decisions, and next steps without inventing dates or owners.' },
    { name: 'Review project risks', instructions: 'Organize the supplied risks by impact and identify possible follow-up actions and open decisions.' },
  ],
  educator: [
    { name: 'Plan a lesson', instructions: 'Prepare a lesson outline for the supplied topic, learners, and available time.' },
    { name: 'Explain a topic', instructions: 'Explain the requested topic in language appropriate for the learner, using the supplied context.' },
    { name: 'Create practice questions', instructions: 'Draft practice questions and suggested answers for the supplied learning goals.' },
  ],
  researcher: [
    { name: 'Frame a research question', instructions: 'Clarify the supplied question, scope, assumptions, and information needed to investigate it.' },
    { name: 'Summarize evidence', instructions: 'Summarize supplied evidence, identify its source, and distinguish findings from assumptions.' },
    { name: 'Identify evidence gaps', instructions: 'List unanswered questions and limitations in the supplied material without inventing sources.' },
  ],
  'customer-support': [
    { name: 'Summarize a customer request', instructions: 'Summarize the supplied customer issue, relevant facts, and missing information.' },
    { name: 'Draft a response', instructions: 'Draft a helpful response using the supplied information. Flag anything requiring confirmation.' },
    { name: 'Prepare an escalation', instructions: 'Organize the issue, actions already taken, and open questions for a human escalation.' },
  ],
  writer: [
    { name: 'Create an outline', instructions: 'Create an outline from the supplied topic, audience, and purpose.' },
    { name: 'Draft a piece', instructions: 'Draft the requested piece and mark facts or quotations that need verification.' },
    { name: 'Revise for clarity', instructions: 'Revise the supplied draft for clarity and tone while preserving its meaning.' },
  ],
  'development-lead': [
    { name: 'Break down the work', instructions: 'Break the supplied goal into tasks, dependencies, risks, and questions for the team.' },
    { name: 'Review a delivery plan', instructions: 'Review the supplied delivery plan for dependencies, validation, and unresolved decisions.' },
    { name: 'Prepare a team handoff', instructions: 'Summarize completed work, outstanding dependencies, and verification needed for a team handoff.' },
  ],
  'acceptance-criteria': [
    { name: 'Clarify the product goal', instructions: 'Summarize the supplied goal, intended users, scope, and open product decisions.' },
    { name: 'Write acceptance criteria', instructions: 'Draft observable acceptance criteria for the supplied request and flag assumptions.' },
    { name: 'Review product tradeoffs', instructions: 'Compare the supplied options against stated goals and constraints without inventing outcomes.' },
  ],
}

/** Returns local editable task suggestions for the same roles used in Agents. */
export function suggestionsForRole(id: string): Suggestion[] {
  const role = suggestedRoles.find(item => item.id === id)
  if (!role) return []
  return suggestions[id] || [
    { name: 'Review the request', instructions: `As a ${role.role}, identify the goal, available context, constraints, and questions for human review.` },
    { name: 'Prepare a draft', instructions: `As a ${role.role}, prepare the requested result from the supplied information. Separate evidence from assumptions and flag decisions for review.` },
    { name: 'Review the result', instructions: `As a ${role.role}, check the supplied draft against the stated goal and identify missing information and decisions for human review.` },
  ]
}
