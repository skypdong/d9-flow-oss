# d9 Flow milestones

This roadmap tracks delivery outcomes and the evidence needed to complete them. Version history is in [CHANGELOG.md](CHANGELOG.md).

Last reviewed December 6, 2026 against application revision `39492a9`.

**Current milestone** — Milestone 3. The model-free rehearsal passed. Verify the live pilot's isolation and provider binding before an explicitly authorized provider call. Use that result to plan single-repository implementation in milestone 4. Milestone 5 depends on verified changes and authenticated review from milestone 4. Milestone 6 can progress provider by provider after milestone 3.

## 1. Workflow workspace foundation

**Status — available, with execution limits**

Provide an approachable workspace for creating workflows, managing reusable agents and skills, and reviewing work in runs.

- Workflow editor with role-based step suggestions and portable workflow import/export.
- Agent and Skills libraries with manual skill selection and import/export.
- Runs with captured inputs and settings, activity, artifacts, and visible requests for action.
- Read-only repository discovery and relationship suggestions, including evidence and a diagram.
- Clear simulation labels and a review/continuation flow for supported custom workflow simulations.

Custom workflow simulation is opt-in. It produces sample output and can pause for review and continue after a decision. Check System status for what the current installation supports. [Runtime flags](backend/src/runner.rs) · [Browser review test](frontend/e2e/workflow-review-live.spec.ts)

## 2. Accessible local and AI-assisted creation

**Status — available, with provider limitations**

Help people describe their work in plain language and create editable prompts, agents, and workflow drafts.

- Local prompt generation and reviewed templates remain available without model calls.
- Optional AI improvement requires an explicit choice and may incur provider charges.
- Settings supports multiple session-only API and CLI connections, status checks, and enabled controls.
- Agents can save provider, connection, and model preferences. A connection is cleared on server restart and may need to be selected again.

Creator tools use one selected API connection at a time. CLI checks report installation on the server or container. Connection and model choices in Agents are saved preferences. The real analysis gate rejects connection-bound agents and non-Codex providers. [Provider settings](backend/src/prompt_ai.rs) · [Analysis eligibility](backend/src/analysis.rs)

## 3. Trusted single-provider agent execution

**Status — model-free rehearsal passed, provider-bound pilot pending**

An opt-in Windows path exists for standard Codex read-only analysis. The app also has a model-free analysis fixture and readiness checks. Docker sample workers and custom workflows have simulation paths. [Native startup](scripts/Start.ps1) · [Runtime routing](backend/src/runner.rs) · [Provider-free fixture test](backend/tests/analysis_broker.rs)

1. **Complete.** Rehearsed standard analysis with synthetic input. Result labeling, cancellation, interruption recovery, cleanup, and provider eligibility checks passed. See the [project handoff](AGENTS.md#milestone-handoff) for results and limitations.
2. Prefer the existing Windows Codex path for the first pilot if its isolation is verified. Use one worker, one provider and model, the required analysis roles, and one disposable repository at a verified revision. Bind the run attempt, captured agent settings, provider identity, credential authority, and user authorization before dispatch. Treat a legacy Codex run as baseline evidence. To verify a saved connection, prove the worker uses that exact authorized connection and rejects a missing or disabled connection without falling back.
3. Show the selected provider and model, the scope, possible charges, and the result in the run UI. Verify one authorized live request with synthetic data after explicit approval for the provider call.

**Done when** a disposable app run returns a real read-only result using the captured provider connection and model, with evidence of the revision, scope, and cleanup. Missing authorization or credentials, stale or changed selections, and unverified isolation block dispatch. Cancellation, timeout, and cleanup failure prevent a successful result. Keep repository writes and general custom workflow execution outside this pilot.

## 4. Human decisions and verified changes

**Status — simulation review and revision checks available, real implementation pending**

Make real execution easy to review and control when an agent needs information, wants to edit code, or proposes a result.

Use the existing Action needed UI and revision checks as a starting point. The app already saves a fix-round limit with a default of three and choices from two to five. The setting currently records a preference for future implementation. [Revision checks](backend/src/revisions.rs) · [Run settings](frontend/src/features/settings/SettingsPage.tsx)

- Start with a single repository. Authenticate the reviewer and bind approval to the exact run, action, checkout, and revision before the first write. Show the proposed changes and verification results. Require fresh approval when the relevant inputs change.
- Prove one approved write and review cycle before adding automatic fix rounds. Enforce the captured limit across retries and stop at the limit or when a new approval or user decision is required.

**Done when** a disposable run demonstrates authenticated approval, isolated implementation, verification, and continuation. Rejection, stale or replayed approval, out-of-scope changes, and an exhausted fix-round limit block further work.

## 5. Coordinated multi-repository workflows

**Status — planning and simulation available, real dispatch pending**

Use reviewed repository relationships to help agents coordinate work across repositories in the correct order.

Runs already capture repository assignments, relationship snapshots, and handoff conditions. The handoff code checks that records match, and real dispatch still needs trusted evidence and current approval. [Run snapshot](backend/src/storage.rs) · [Handoff checks](backend/src/repository_handoff.rs)

- Start with two repositories, one direct dependency, and an `After verification` handoff. Keep deployment handoffs for a later slice.
- Prepare separate isolated, verified checkouts and enforce each agent's scope.
- Dispatch dependent work only after prerequisites complete and a trusted handoff provides the required evidence and approvals.
- Show repository-specific progress, changes, failures, and blocked dependencies.

**Done when** a disposable two-repository workflow proves that the dependent step waits for a verified result from the expected revision. Failed, cancelled, stale, or unapproved prerequisites block dependent work. An unrelated catalog edit leaves the saved relationship snapshot intact until an explicit refresh or a change to the repository selection.

## 6. Provider management and cost visibility

**Status — session connection settings available, expansion planned**

Make multiple providers practical to operate while keeping credentials and spending understandable.

- Add a secure, explicitly designed credential and access model if persistent or hosted connections are needed.
- Show model availability and connection health without treating detection as execution readiness.
- Extend the pilot's provider and cost disclosure with usage reporting and enforceable limits where the provider supplies reliable data. Label unknown usage clearly.
- Add further API and CLI providers only after their authentication, isolation, approval, and failure paths are verified.

**Done when** each added provider has verified access and execution controls and shows the model, usage information, and supported limits. Treat hosted access and persistent secrets as separate decisions with their own verification.

## Tracking progress

Record the revision and the checks that support each milestone before marking it complete. Include what was exercised, which failure paths were checked, and any environment limitations. Use disposable data and synthetic inputs for routine checks. Record fixture results and explicitly authorized live provider results separately.

## Product boundaries

- d9 Flow focuses on custom workflows, agents, skills, runs, and related tools. Team, Tickets, and Sprints are planned for a separate app; existing data and backend code remain for future migration.
- Keep the interface accessible and consistent across screen sizes, especially for users who are not technical.
- Preserve saved data and compatibility, and keep local, token-free options available where practical.
- Do not enable real execution, repository writes, or approvals by bypassing isolation or trust checks.
