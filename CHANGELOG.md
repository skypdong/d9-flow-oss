# Release notes

These notes summarize d9 Flow changes by version. Dates use the Asia/Saigon time zone.

## 2.0.2 — December 6, 2026

- Organized System status into Overview, Execution, and Windows tools tabs, with expandable execution diagnostics.
- Simplified system checks while retaining GitHub sign-in, command-line tool detection, and optional integration status.
- Added the app version to the sidebar.
- Recorded the project milestones and completed a model-free rehearsal of read-only analysis. The live provider pilot remains pending.

## 2.0.1 — changes from December 4, 2026

- Added a Skills library with reviewed workflow guidance and manual skill selection for workflow tasks.
- Added preview-based import and export for skills, agents, and workflows.
- Added an Action needed panel, run-list indicators, and notifications to help users find simulation approvals and input requests.
- Added browser-based folder selection for repository exploration and registration workflows. Browser-selected folders do not reveal their full Windows paths.
- Improved independent scrolling in the Workflows and Agents catalogs and refined navigation and spacing.
- Added local prompt templates and guided starting points for development and QA, including source and license information.
- Focused navigation on workflows and related features. Team, Tickets, Sprints, and the report creator are no longer shown in the app; their existing backend code and data are retained for future migration.
- Fixed production builds through Windows path aliases.
- Simplified the Prompt Creator and added optional AI-assisted improvement for prompt, agent, and workflow drafts.
- Added AI provider settings, multiple session-only API and CLI connections, connection status checks, and enable/disable controls.
- Added agent preferences for a provider connection and model. Connection-bound and non-Codex real analysis remains blocked until isolated provider execution and authorization are implemented and verified.

## 1.0.1 — December 1–3, 2026

- Established the workflow, agent, run, repository, and settings interfaces, including the Graphite Control Room design.
- Added role-based workflow suggestions and simplified workflow creation.
- Added simulation review and approval interactions, along with run-policy preferences. Simulations produce labelled placeholder output; they do not run agents or change code.
- Added repository workspace exploration, suggested relationships with evidence, and run planning. Real multi-repository execution was not established by these features.
- Added system status diagnostics, tool checks, and GitHub sign-in status, plus customizable app display name and icon.
- Added Team, Tickets, and Sprints features, including Jira-related functionality. These screens were subsequently removed from navigation in 2.0.1 as that work moved toward a separate app.
- Documented setup, architecture, and repository-level agent guidance.

## Capability and data notes

- Real execution depends on the configured runtime and its safeguards; the default Docker installation does not enable real agent execution.
- Optional AI improvement sends the supplied text to the selected provider and may incur charges. Local drafts remain available without AI.
- AI provider connections and keys currently live in server memory and are cleared on restart. CLI detection checks the server or container rather than the browser user's computer.
