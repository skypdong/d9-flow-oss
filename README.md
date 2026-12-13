# d9 Flow

d9 Flow is a local workspace for designing workflows, configuring agents and skills, and organizing work with repositories and runs. It helps a team describe work, visualize handoffs, and review runs and their artifacts in one place. It is an evolving application: some execution capabilities are experimental or unavailable in the default installation. Check **System status** for the capabilities available in your environment.

See the [release notes](CHANGELOG.md) for the version history and current work in progress.
See the [milestones](MILESTONES.md) for planned outcomes and delivery criteria.

## Start here

1. Install and start Docker Engine with the Docker Compose plugin and Buildx, using Linux containers. On Windows, install WSL 2 and a Linux distribution such as Ubuntu, then install Docker Engine inside that distribution. Follow the [WSL installation guide](https://learn.microsoft.com/en-us/windows/wsl/install) and the [Docker Engine installation guide for Ubuntu](https://docs.docker.com/engine/install/ubuntu/), or Docker's instructions for your Linux distribution. Company-managed computers may require your administrator to install or configure these components.
2. Open a terminal in Linux or your WSL distribution. Verify that `docker info` connects to the engine and `docker compose version` reports an installed Compose plugin. On Ubuntu, start the engine with `sudo systemctl start docker` if needed. If systemd is unavailable in WSL, see [Microsoft's systemd instructions](https://learn.microsoft.com/en-us/windows/wsl/wsl-config#systemd-support). If Docker requires elevated access, run the Docker commands below with `sudo` or use the access configuration provided by your administrator.
3. Extract the entire archive to a folder and open it in the same terminal. Windows drives are normally available under `/mnt/` in WSL. The first build needs internet access to download the pinned container images and dependencies.
4. Run:

   ```sh
   docker compose up --build --detach --wait
   ```

5. Open [d9 Flow](http://127.0.0.1:5180/) on the same computer. The first build can take several minutes. WSL normally forwards this address to Windows; see [WSL networking](https://learn.microsoft.com/en-us/windows/dev-environment/wsl-interop#localhost-forwarding) if it does not open.

On Windows, **Start-Docker.cmd** is also available when the Windows Docker CLI and Compose can reach the configured engine. For an engine installed inside WSL, use the Linux terminal unless your administrator has configured Windows CLI access.

To stop the app without deleting its data, run `docker compose down` in the same folder. To rebuild after changes, repeat the `docker compose up` command. If port 5180 is occupied, set `D9_HTTP_PORT` before starting; for example, in a Linux or WSL terminal:

```sh
D9_HTTP_PORT=5181 docker compose up --build --detach --wait
```

Then open `http://127.0.0.1:5181/`. View startup errors with `docker compose logs --tail 100 app`. The default installation listens only on the local computer.

For frontend development, `npm --prefix frontend run test:build-path` checks production builds from both the project directory and a directory alias, including Windows junctions.

## What you can do

| Area | Purpose |
| --- | --- |
| **Workflows** | Create a workflow from role-based suggestions, add steps, and connect their handoffs. |
| **Runs** | Capture a work request and its settings, then inspect its status, activity, and available artifacts. A simulation produces explicitly labelled placeholder output; it does not perform real analysis or change code. |
| **Agents** | View and customize agent roles and their execution preferences. Built-in definitions are in `backend/resources/builtin-agents.json`. |
| **Skills** | Manage reusable task guidance and manually select up to three skills per workflow agent task. |
| **Repositories** | Register repositories and explore a workspace to discover repositories and suggest relationships from supported project files. Review the evidence before accepting a relationship; the diagram can be exported. |
| **Tools** | Create prompts, agents, and workflows. |
| **Settings / System status** | Adjust local preferences and inspect health, integrations, and execution readiness. |

### A first workflow

1. Under **Agents**, review the available roles and customize them if needed. Browse reusable guidance under **Skills**.
2. Under **Workflows**, create a workflow, choose suitable steps and agents, optionally select skills, connect the steps, and save it.
3. Create a run under **Runs**, choose manual or Jira intake, and select the workflow and inputs. Check **System status** before attempting execution. Review the run's activity, artifacts, and any approval requests shown by the app.

Creating a workflow or saving run intake does not itself run an AI agent. Real analysis and execution depend on the runtime, configuration, and safety checks. The default Docker setup does not enable real agent execution, and the project should not be assumed to perform real multi-repository implementation automatically.

Under **Tools**, the prompt, agent, and workflow creators use local starting templates unless you explicitly select AI improvement and create a draft. Review drafts before using or saving them; workflow starter tasks are unassigned and simulations do not run agents.

In Prompt Creator, describe the work in your own words and optionally choose a work type. Include any examples, constraints, and expected results you know in the same request. The draft is created locally using predefined guidance, not AI optimization; review it and clarify unknown details before use. The optional specialist starting points include reviewed adaptations for Java, JavaScript/TypeScript, .NET, code review, bug investigation, and QA. Open their information for pinned sources and license, or see [third-party prompt notices](THIRD_PARTY_PROMPTS.md).

Optional **Improve with AI** is off each time a creator opens. If enabled, creating a draft sends the supplied request and creator details to the active AI provider and consumes tokens; it does not run repository tools or save the draft. AI agent suggestions retain the original boundaries; AI workflow suggestions produce unassigned tasks and a human review step. Review all suggestions in the editor. Configure OpenAI using `D9_PROMPT_AI_API_KEY` and `D9_PROMPT_AI_MODEL` in the server environment and restart the app; Docker Compose passes these variables through. Use a separately managed API credential and model available to that account. Do not commit credentials. Codex CLI or ChatGPT sign-in does not automatically configure this API. If unavailable or a request fails, turn the option off to create a local draft. Requests are limited to 12,000 UTF-8 bytes and output to 1,500 tokens; provider charges may apply even on failure or timeout.

Before an AI draft is sent, the creator shows the active provider and model. If the server configuration changes before the request is accepted, the request is rejected; turn AI improvement off and on to review the new provider. A request already accepted continues with its captured credentials. This check binds the current creator UI to the displayed configuration; it is not user authentication or approval for an agent run. The legacy prompt-improvement endpoint remains available for existing clients and retains its original consent behavior.

Alternatively, **Settings → AI Providers** can configure OpenAI, Anthropic Claude, Google Gemini, Groq, xAI, Mistral, DeepSeek, or OpenRouter for the current server session. Add named API and CLI connections for the current server session. Connections and API keys are shared by users of that server and are lost on server restart; API keys are never returned to the browser after submission. Select one enabled API connection for the creator tools. Disable a connection to block new checks and selection; disabling the active connection clears the creator selection, suppresses environment fallback, and requires a fresh selection and consent. A request already accepted can still finish. Re-enabling does not select a connection automatically. An active session connection takes precedence over OpenAI environment settings; removing it restores those settings if configured. Adding or checking a connection does not enable agent execution. **Check connection** contacts the selected provider without generating a response. For some providers it checks only that the service responds, so key validity and model access may remain unverified. A successful check does not guarantee a subsequent generation will succeed. Provider policies and charges apply, including any downstream providers used by OpenRouter. Codex, Claude Code, Gemini, GitHub Copilot, and Grok Build CLI detection checks the server or container PATH only; it does not check the browser user's computer, sign-in, or enable CLI execution in creator tools. Agent profiles can save a provider, enabled session connection, and model preference, captured in new runs and approval records. The connection reference becomes unavailable after server restart; choose a new connection in the agent editor. Agent exports omit session connection references. Real analysis remains blocked for connection-bound or non-Codex preferences until provider-specific isolated execution and authorization are verified; saving a preference does not enable execution. Existing profiles without a provider continue to use Codex.

Skills are selected in the Workflow Editor for individual agent or custom tasks. A run captures the selected skill versions when it is created; changing or deactivating a skill later does not alter earlier runs. Deactivated skills cannot be used for new runs, and a referenced custom skill cannot be deleted until it is removed from saved workflows. Built-in skills can be deactivated or duplicated for customization. Skills grant no permissions and cannot override approvals. Custom workflow execution currently supports simulation only: simulations record the selected skills but do not apply their instructions or run agents. Automatic skill selection is not available.

The library includes 52 concise adaptations grouped into QA and testing, development lifecycle, UI/UX, and product/project management, plus three general skills. These adaptations omit upstream scripts and supporting files. See [third-party skill notices](THIRD_PARTY_SKILLS.md) for source revisions and license information. Search or filter by category in the library and workflow editor.

### Importing and exporting skills and agents

On **Skills** or **Agents**, choose **Import**, paste text or select a UTF-8 `.md`, `.txt`, or d9 Flow `.json` file (up to 128 KB), and review the preview. Choose **Use as draft**, edit the fields, and save separately. Imports create new items and never replace existing ones. Skills start inactive; activate them after review. Agent repository path restrictions are excluded: an empty restriction uses the run's scope, so review and set restrictions for your environment. Markdown frontmatter supports a limited set of text fields; scripts, supporting files, and tool permissions are not imported or executed. Review any warnings and verify third-party sources, license terms, and instructions before use.

Each item can be exported as JSON or Markdown. JSON preserves supported fields for d9 Flow import; Markdown is readable guidance, and agent Markdown is imported as context rather than reconstructed as separate fields. Exports omit IDs and structured local path restrictions. Free-form fields may still contain paths, credentials, or other sensitive information, so inspect them before sharing; secrets are not automatically removed.

### Importing and exporting workflows

In **Workflows**, use **Export JSON** on a saved workflow. To import, choose **Import workflow**, select or paste a d9 Flow workflow JSON export (up to 4 MB), and review its steps, instructions, and connections. Choose a local agent or active skill, or remove the reference, for each assignment in the file. References are not automatically matched, and definitions are not imported. Choose **Use as draft**, review the graph in the editor, and save it as a new workflow. Imports do not run the workflow or overwrite an existing definition. Workflow instructions and reference names are included in exports; inspect them for sensitive information before sharing.

### Jira and repositories

Run intake supports a Jira issue URL or manual task details. Team, Tickets, Sprints, and the report creator are no longer exposed in d9 Flow as the work is moving to a separate app; the existing report code, local data, and backend APIs are retained for a future migration. This change does not create the separate app or migrate its data.

In **Repositories**, choose a workspace folder in a supported browser, then explore it to discover repositories and suggest relationships. The scan is local and read-only, inspects supported npm and .NET project files, and does not consume AI tokens; browser restrictions can make results incomplete. The browser does not reveal full Windows paths, so paths entered for matching or registration are unverified metadata and do not grant repository access to runs. The optional legacy **Start-RepositoryHelper.cmd** supports local system status and indexing features.

**Start-JiraHelper.cmd** is retained for the separate Codex-backed Jira reports integration. The report creator is no longer available in the d9 Flow interface.

## Architecture overview

```mermaid
flowchart LR
    User[User in browser] --> UI[React and TypeScript UI]
    UI -->|HTTP /api| API[Rust and Axum API]
    API --> Data[Local JSON data / Docker volume]
    API --> Runner[Versioned runner and safety checks]
    Runner -. configured and permitted modes .-> Agent[Agent or simulation worker]
    API -. read-only connection .-> Jira[Atlassian Jira Cloud]
    UI --> Scan[Browser-based local repository scan]
    Scan -. read project metadata .-> Repos[Local repositories]
```

In the Docker installation, Nginx serves the built frontend and proxies API requests to the Rust service. The backend stores application data in a Docker volume. Optional Windows helpers run on the host and provide access to host-specific tools; they are not required for the basic app. External connections use the recipient's own accounts and permissions.

## Technology

- **Frontend:** React 19, TypeScript, Vite, React Flow, Lucide icons, and CSS.
- **Backend:** Rust, Axum, Tokio, Serde, and local JSON storage.
- **Packaging:** Docker Compose, multi-stage Docker build, and Nginx.
- **Optional integrations:** Atlassian MCP for Jira, Codex CLI, GitHub CLI, and Windows/PowerShell helpers where configured.

## Project layout

- `frontend/` — browser interface and frontend configuration.
- `backend/` — API, persistence, built-in agent profiles, and supporting Rust code.
- `runner/` — versioned prompts, schemas, and runner scripts.
- `scripts/` — local launchers, checks, and Windows helpers.
- `docker/`, `Dockerfile`, and `compose*.yaml` — container configuration.

`AGENTS.md` gives coding agents project-specific guidance. `.codex/agents/` provides optional specialists for exploration, frontend, backend, runtime safety, and QA; they are separate from the agents shown inside the app. `CLAUDE.md` points compatible tools to the same guide.

The shareable archive omits Git history, local user data and credentials, demo datasets, and test fixtures. Its Docker build compiles the app without running the omitted test suite; the sample-only PR feedback report starts with no demo entries. Simulation features can still generate clearly labelled placeholder output. A full development checkout can contain test fixtures and tests that are not included in that archive.

## Data and development

Docker stores application data in the `d9-flow-source_workflow-data` volume, separate from the extracted source. `docker compose down` preserves it; removing the volume deletes its data. Some UI preferences are stored in the browser. Don't share the data volume, browser profile, tokens, or account credentials with others.

For native Windows development, install Node.js, Rust through rustup, C++ Build Tools with the Windows SDK, and PowerShell 7. Run `npm ci` in `frontend/`, then start **Start.cmd** from the project folder; the native app normally uses port 5174. The full checkout's backend tests use `cargo test --locked` in `backend/`, and frontend tests use `npm run test -- --run` in `frontend/`. Tests requiring omitted fixtures are not available in the shareable archive.

The current data directory can be selected with `D9_DATA_DIR`. Older installations can still read the former `PHOENIX_DATA_DIR` and legacy preference and snapshot names. Set `D9_DATA_DIR` to an existing data directory to reuse it without moving it.
