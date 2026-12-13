//! Serialized catalog mutations and atomic replacement in isolated migration storage.

use crate::{
    agents::{self, AgentConfiguration, MAX_AGENTS, ModelOption},
    domain::{Workflow, name_key, validate, workflow_names_equal},
    reports::{self, SNAPSHOT_FILE, SaveSnapshot, Snapshot, Summary},
    repositories::{
        self, BrowseResult, MAX_DEPENDENCY_DESCRIPTION_LENGTH, MAX_REPOSITORIES, Repository,
        RepositoryCatalog, RepositoryDependency, RepositoryDependencyRequest, RepositoryIndex,
        RepositoryIndexRequest, RepositoryRequest, WindowsRepositoryRequest,
    },
};
use chrono::Utc;
use fs2::FileExt;
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::Mutex,
};

const CATALOG_FILE: &str = "workflows.json";
const AGENT_FILE: &str = "agents.json";
const REPOSITORY_FILE: &str = "repositories.json";
const TEAM_FILE: &str = "team-workspace.json";
const SKILLS_FILE: &str = "skills.json";
const REPOSITORY_PLAN_HINT: &str = "Repository plan";
const SELF_DEPENDENCY: &str = "A repository cannot depend on itself.";
const LOCK_FILE: &str = "workflows.lock";
const DUPLICATE_NAME: &str = "A workflow with this name already exists. Choose a different name.";
const PREVIEW_EXECUTION_CHANGED: &str =
    "The run execution changed or is unavailable. Refresh the run and choose the file again.";

/**
 * Domain errors translated into HTTP responses without exposing filesystem paths.
 */
#[derive(Debug)]
pub enum StoreError {
    Invalid(String),
    NotFound,
    Conflict(String),
    Unsupported(String),
    Unavailable,
}

/**
 * Shared state keeps agent deletion and workflow assignment in one critical section.
 */
struct CatalogState {
    workflows: Vec<Workflow>,
    agents: Vec<AgentConfiguration>,
    repositories: RepositoryCatalog,
    runs: Vec<crate::runs::RunRecord>,
    report_snapshots: Vec<Snapshot>,
    team: crate::team::TeamWorkspace,
    skills: Vec<crate::skills::Skill>,
}

/**
 * One process owns all catalogs and publishes memory changes only after disk commits.
 */
pub struct Store {
    path: PathBuf,
    state: Mutex<CatalogState>,
    repository_root: Option<PathBuf>,
    _lock: File,
    /**
     * Startup-validated broker pairing permits only pathless Manual standard SAMPLE intake.
     */
    broker_configured: std::sync::atomic::AtomicBool,
    workflow_simulation_configured: std::sync::atomic::AtomicBool,
}

impl Store {
    /**
     * Opens storage with repository browsing disabled unless explicitly configured.
     */
    pub fn open(directory: &Path) -> io::Result<Self> {
        Self::open_with_repository_root(directory, None)
    }

    /**
     * Loads existing data without importing personal catalogs or replacing corrupt files.
     */
    pub fn open_with_repository_root(
        directory: &Path,
        repository_root: Option<PathBuf>,
    ) -> io::Result<Self> {
        fs::create_dir_all(directory)?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(directory.join(LOCK_FILE))?;
        lock.try_lock_exclusive()?;
        let mut agents: Vec<AgentConfiguration> =
            read_catalog(&directory.join(AGENT_FILE))?.unwrap_or_default();
        for builtin in agents::builtins() {
            if let Some(existing) = agents.iter_mut().find(|item| item.agent.id == builtin.agent.id) {
                // Upgrade only the exact previous bundled context; retain user-edited prompts and preferences.
                if matches!(builtin.agent.id.as_str(), "ba-analyst" | "orchestrator" | "db" | "be-db" | "fe") {
                    if let Some((previous, _)) = builtin.agent.context.rsplit_once("\n## Cross-repository") {
                        if existing.agent.context == previous {
                            existing.agent.context.clone_from(&builtin.agent.context);
                        }
                    }
                }
            } else {
                agents.push(builtin);
            }
        }
        for configuration in &mut agents {
            configuration.agent.is_built_in = agents::builtins()
                .iter()
                .any(|item| item.agent.id == configuration.agent.id);
        }
        let mut skills: Vec<crate::skills::Skill> = read_catalog(&directory.join(SKILLS_FILE))?.unwrap_or_default();
        for builtin in crate::skills::builtins() {
            // Never replace or reclassify a user's existing custom skill during an upgrade.
            if !skills.iter().any(|skill| skill.id == builtin.id || name_key(&skill.name) == name_key(&builtin.name)) {
                skills.push(builtin);
            }
        }
        let state = CatalogState {
            workflows: read_catalog(&directory.join(CATALOG_FILE))?.unwrap_or_default(),
            agents,
            repositories: read_catalog(&directory.join(REPOSITORY_FILE))?.unwrap_or_default(),
            runs: read_catalog(&directory.join(crate::runs::RUN_FILE))?.unwrap_or_default(),
            report_snapshots: read_catalog(&directory.join(SNAPSHOT_FILE))?.unwrap_or_default(),
            team: read_catalog(&directory.join(TEAM_FILE))?.unwrap_or_default(),
            skills,
        };
        Ok(Self {
            broker_configured: std::sync::atomic::AtomicBool::new(false),
            workflow_simulation_configured: std::sync::atomic::AtomicBool::new(false),
            path: directory.join(CATALOG_FILE),
            state: Mutex::new(state),
            repository_root,
            _lock: lock,
        })
    }

    /**
     * Returns a sorted workflow snapshot without handing callers mutable state.
     */
    pub fn list(&self) -> Result<Vec<Workflow>, StoreError> {
        let mut workflows = self
            .state
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .workflows
            .clone();
        workflows.sort_by_key(|workflow| name_key(&workflow.name));
        Ok(workflows)
    }

    /**
     * Finds a saved workflow by its stable identity.
     */
    pub fn get(&self, id: &str) -> Result<Workflow, StoreError> {
        self.list()?
            .into_iter()
            .find(|workflow| workflow.id == id)
            .ok_or(StoreError::NotFound)
    }

    /**
     * Validates graph and agent references under the same lock used by agent deletion.
     */
    pub fn save(
        &self,
        workflow: Workflow,
        update_id: Option<&str>,
    ) -> Result<Workflow, StoreError> {
        if update_id.is_some_and(|id| id != workflow.id) {
            return Err(invalid("The route and workflow identifiers do not match."));
        }
        let mut workflow = validate(workflow).map_err(StoreError::Invalid)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .workflows
            .iter()
            .position(|item| item.id == workflow.id);
        if update_id.is_some() && index.is_none() {
            return Err(StoreError::NotFound);
        }
        if update_id.is_none() && index.is_some() {
            return Err(invalid("A workflow with this identifier already exists."));
        }
        if state
            .workflows
            .iter()
            .any(|item| item.id != workflow.id && workflow_names_equal(&item.name, &workflow.name))
        {
            return Err(invalid(DUPLICATE_NAME));
        }
        for step in &mut workflow.steps {
            if !step.skill_snapshots.is_empty() { return Err(invalid("Skill snapshots are assigned by the server.")); }
            if step.skill_ids.iter().any(|id| !state.skills.iter().any(|skill| skill.id == *id && skill.active)) {
                return Err(invalid("A selected skill is unavailable or inactive. Choose an active skill."));
            }
            if matches!(step.kind.as_str(), "agent" | "custom") {
                step.agent_id = agents::resolve_id(&step.agent_id, &step.agent_role, &state.agents)
                    .ok_or_else(|| invalid("A workflow step references an agent that no longer exists. Choose an available agent."))?;
            } else {
                step.agent_id.clear();
            }
        }
        let now = Utc::now().to_rfc3339();
        workflow.created_at = index
            .map(|position| state.workflows[position].created_at.clone())
            .unwrap_or_else(|| now.clone());
        workflow.updated_at = now;
        let mut updated = state.workflows.clone();
        if let Some(position) = index {
            updated[position] = workflow.clone();
        } else {
            updated.push(workflow.clone());
        }
        self.commit(&self.path, &updated)?;
        state.workflows = updated;
        Ok(workflow)
    }

    /**
     * Removes only a workflow definition, releasing its references to saved agents.
     */
    pub fn delete(&self, id: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut updated = state.workflows.clone();
        updated.retain(|item| item.id != id);
        if updated.len() == state.workflows.len() {
            return Err(StoreError::NotFound);
        }
        self.commit(&self.path, &updated)?;
        state.workflows = updated;
        Ok(())
    }

    /**
     * Returns one sorted snapshot containing instructions and execution choices together.
     */
    pub fn agents(&self) -> Result<Vec<AgentConfiguration>, StoreError> {
        let mut agents = self
            .state
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .agents
            .clone();
        agents.sort_by_key(|item| name_key(&item.agent.name));
        Ok(agents)
    }

    pub fn skills(&self) -> Result<Vec<crate::skills::Skill>, StoreError> {
        let mut skills = self.state.lock().map_err(|_| StoreError::Unavailable)?.skills.clone();
        skills.sort_by_key(|skill| name_key(&skill.name));
        Ok(skills)
    }

    pub fn save_skill(&self, mut skill: crate::skills::Skill, update: Option<&str>) -> Result<crate::skills::Skill, StoreError> {
        if !crate::skills::valid(&skill) { return Err(invalid("Enter a valid skill name and instructions within the field limits.")); }
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if state.skills.iter().any(|other| other.id != skill.id && name_key(&other.name) == name_key(&skill.name)) {
            return Err(StoreError::Conflict("A skill with that name already exists.".into()));
        }
        let position = state.skills.iter().position(|item| item.id == skill.id);
        if let Some(id) = update {
            if id != skill.id { return Err(invalid("The skill identity cannot change.")); }
            let previous = position.map(|index| &state.skills[index]).ok_or(StoreError::NotFound)?;
            if skill.version != previous.version { return Err(StoreError::Conflict("This skill changed. Reload it before saving.".into())); }
            if previous.is_built_in && (skill.name != previous.name || skill.description != previous.description
                || skill.instructions != previous.instructions || skill.expected_output != previous.expected_output || skill.suggested_roles != previous.suggested_roles
                || skill.category != previous.category || skill.source_url != previous.source_url || skill.source_revision != previous.source_revision || skill.source_license != previous.source_license || skill.source_notice != previous.source_notice) {
                return Err(invalid("Duplicate a built-in skill to customize it."));
            }
            skill.is_built_in = previous.is_built_in;
            skill.version = previous.version.checked_add(1).ok_or(StoreError::Unavailable)?;
        } else {
            if position.is_some() || state.skills.len() >= crate::skills::MAX_SKILLS { return Err(StoreError::Conflict("The skill already exists or the skill limit was reached.".into())); }
            skill.is_built_in = false; skill.version = 1;
        }
        let mut updated = state.skills.clone();
        if let Some(index) = position { updated[index] = skill.clone(); } else { updated.push(skill.clone()); }
        self.commit(&self.catalog_path(SKILLS_FILE), &updated)?;
        state.skills = updated;
        Ok(skill)
    }

    pub fn delete_skill(&self, id: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let skill = state.skills.iter().find(|skill| skill.id == id).ok_or(StoreError::NotFound)?;
        if skill.is_built_in { return Err(invalid("Built-in skills cannot be deleted; deactivate them instead.")); }
        if state.workflows.iter().any(|workflow| workflow.steps.iter().any(|step| step.skill_ids.iter().any(|selected| selected == id))) {
            return Err(StoreError::Conflict("Remove this skill from saved workflows before deleting it.".into()));
        }
        let mut updated = state.skills.clone(); updated.retain(|skill| skill.id != id);
        self.commit(&self.catalog_path(SKILLS_FILE), &updated)?; state.skills = updated; Ok(())
    }

    /**
     * Returns advertised capabilities used by both validation and the agent editor.
     */
    pub fn models(&self) -> Vec<ModelOption> {
        agents::bundled_models()
    }

    /**
     * Commits a whole agent configuration so profile and model preferences cannot diverge.
     */
    pub fn save_agent(
        &self,
        value: AgentConfiguration,
        update_id: Option<&str>,
    ) -> Result<AgentConfiguration, StoreError> {
        if update_id.is_some_and(|id| id != value.agent.id) {
            return Err(invalid("An existing agent identifier cannot be changed."));
        }
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .agents
            .iter()
            .position(|item| item.agent.id.eq_ignore_ascii_case(&value.agent.id));
        if update_id.is_some() && index.is_none() {
            return Err(StoreError::NotFound);
        }
        if update_id.is_none() && index.is_some() {
            return Err(invalid("An agent with this identifier already exists."));
        }
        if index.is_some_and(|index| state.agents[index].agent.id != value.agent.id) {
            return Err(invalid("An existing agent identifier cannot be changed."));
        }
        if index.is_none() && state.agents.len() >= MAX_AGENTS {
            return Err(invalid("The catalog can contain at most 200 agents."));
        }
        let value = agents::validate(
            value,
            index.map(|index| &state.agents[index]),
            &self.models(),
        )
        .map_err(StoreError::Invalid)?;
        if state.agents.iter().any(|item| {
            item.agent.id != value.agent.id
                && name_key(&item.agent.name) == name_key(&value.agent.name)
        }) {
            return Err(invalid("Choose a unique agent name."));
        }
        let mut updated = state.agents.clone();
        if let Some(index) = index {
            updated[index] = value.clone();
        } else {
            updated.push(value.clone());
        }
        self.commit(&self.catalog_path(AGENT_FILE), &updated)?;
        state.agents = updated;
        Ok(value)
    }

    /**
     * Protects built-in pipeline roles and all saved workflow references from deletion.
     */
    pub fn delete_agent(&self, id: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let item = state
            .agents
            .iter()
            .find(|item| item.agent.id == id)
            .ok_or(StoreError::NotFound)?;
        let references: Vec<_> = state
            .workflows
            .iter()
            .filter(|workflow| {
                workflow.steps.iter().any(|step| {
                    matches!(step.kind.as_str(), "agent" | "custom")
                        && agents::resolve_id(&step.agent_id, &step.agent_role, &state.agents)
                            .as_deref()
                            == Some(id)
                })
            })
            .map(|workflow| workflow.name.clone())
            .collect();
        if !references.is_empty() {
            return Err(invalid(&format!(
                "Reassign this agent in these workflows before deleting it: {}",
                references.join(", ")
            )));
        }
        if item.agent.is_built_in {
            return Err(invalid(
                "This agent is used by the default workflow. You can edit or duplicate it.",
            ));
        }
        let mut updated = state.agents.clone();
        updated.retain(|item| item.agent.id != id);
        self.commit(&self.catalog_path(AGENT_FILE), &updated)?;
        state.agents = updated;
        Ok(())
    }

    /**
     * Lists repository metadata and live availability without reading source or Git files.
     */
    pub fn repositories(&self) -> Result<Value, StoreError> {
        let state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut views: Vec<_> = state
            .repositories
            .items
            .iter()
            .map(|item| {
                let available = item.windows.is_none()
                    && repositories::resolve(self.repository_root.as_deref(), &item.path).is_ok();
                json!({
                    "id": item.id, "name": item.name, "path": item.path,
                    "createdAt": item.created_at, "updatedAt": item.updated_at,
                    "available": available, "selected": state.repositories.selected_id == item.id,
                    "windows": item.windows, "dependsOn": item.depends_on,
                    "gitUrl": item.windows.as_ref().and_then(|folder| folder.git_origin.as_deref()).unwrap_or_default(),
                    "indexStatus": if item.index.is_some() { "Indexed" } else { "Not indexed" },
                    "index": item.index.as_ref().map(|index| json!({
                        "fileCount": index.files.len(), "indexedAt": index.indexed_at, "truncated": index.truncated
                    })),
                })
            })
            .collect();
        views.sort_by_key(|item| name_key(item["name"].as_str().unwrap_or_default()));
        Ok(json!(views))
    }

    /**
     * Adds or updates an existing shared directory while preserving immutable identity.
     */
    pub fn save_repository(
        &self,
        request: RepositoryRequest,
        update_id: Option<&str>,
    ) -> Result<Repository, StoreError> {
        let path = repositories::resolve(self.repository_root.as_deref(), &request.path)
            .map_err(StoreError::Invalid)?;
        let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned();
        self.persist_repository(Repository { id: request.id, name, path: path.to_string_lossy().into_owned(), ..Repository::default() }, update_id)
    }

    /**
     * Saves a Windows entry without resolving its location against mounted source roots.
     */
    pub fn save_windows_repository(
        &self,
        request: WindowsRepositoryRequest,
        update_id: Option<&str>,
    ) -> Result<Repository, StoreError> {
        self.persist_repository(repositories::windows_entry(request).map_err(StoreError::Invalid)?, update_id)
    }

    /**
     * Shares catalog constraints and atomic writes across both repository kinds.
     */
    fn persist_repository(
        &self,
        mut repository: Repository,
        update_id: Option<&str>,
    ) -> Result<Repository, StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if let Some(id) = update_id {
            repository.id = id.to_owned();
        }
        if repository.id.is_empty() {
            repository.id = format!("repo-{}", Utc::now().timestamp_micros());
            while state.repositories.items.iter().any(|item| item.id == repository.id) {
                repository.id.push('1');
            }
        }
        repositories::validate_id(&repository.id).map_err(StoreError::Invalid)?;
        let index = state
            .repositories
            .items
            .iter()
            .position(|item| item.id == repository.id);
        if update_id.is_some() && index.is_none() {
            return Err(StoreError::NotFound);
        }
        if update_id.is_none() && index.is_some() {
            return Err(invalid("A repository with this identifier already exists."));
        }
        if index.is_none() && state.repositories.items.len() >= MAX_REPOSITORIES {
            return Err(invalid("The catalog can contain at most 200 repositories."));
        }
        let windows = repository.windows.is_some();
        if state.repositories.items.iter().any(|item| {
            item.id != repository.id && item.windows.is_some() == windows
                && if windows { name_key(&item.path) == name_key(&repository.path) }
                   else { Path::new(&item.path) == Path::new(&repository.path) }
        }) {
            return Err(invalid("That folder is already in Repositories."));
        }
        let now = Utc::now().to_rfc3339();
        repository.updated_at = now.clone();
        repository.created_at = now;
        if let Some(index) = index {
            let previous = &state.repositories.items[index];
            if previous.windows.is_some() != windows {
                return Err(invalid("Choose a folder using the repository's current source."));
            }
            repository.created_at.clone_from(&previous.created_at);
            repository.depends_on.clone_from(&previous.depends_on);
            if repository.path == previous.path {
                repository.index.clone_from(&previous.index);
            }
        }
        let mut updated = state.repositories.clone();
        if let Some(index) = index {
            updated.items[index] = repository.clone();
        } else {
            updated.items.push(repository.clone());
        }
        self.commit(&self.catalog_path(REPOSITORY_FILE), &updated)?;
        state.repositories = updated;
        Ok(repository)
    }

    /**
     * Reads a saved inventory without accessing the source filesystem.
     */
    pub fn repository_index(&self, id: &str) -> Result<RepositoryIndex, StoreError> {
        let state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        state.repositories.items.iter().find(|item| item.id == id)
            .and_then(|item| item.index.clone()).ok_or(StoreError::NotFound)
    }

    /**
     * Publishes a Windows inventory only if the captured catalog revision remains current.
     */
    pub fn save_repository_index(
        &self,
        id: &str,
        mut request: RepositoryIndexRequest,
    ) -> Result<RepositoryIndex, StoreError> {
        repositories::validate_index(&mut request.files).map_err(StoreError::Invalid)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut updated = state.repositories.clone();
        let item = updated.items.iter_mut().find(|item| item.id == id).ok_or(StoreError::NotFound)?;
        if item.windows.is_none() {
            return Err(invalid("Only Windows repositories use the local file index."));
        }
        if item.updated_at != request.expected_updated_at {
            return Err(StoreError::Conflict("The repository changed. Refresh it before indexing again.".into()));
        }
        let index = RepositoryIndex {
            indexed_at: Utc::now().to_rfc3339(),
            files: request.files,
            truncated: request.truncated,
        };
        item.updated_at.clone_from(&index.indexed_at);
        item.index = Some(index.clone());
        self.commit(&self.catalog_path(REPOSITORY_FILE), &updated)?;
        state.repositories = updated;
        Ok(index)
    }

    /**
     * Saves one dependency between registered repositories in a single catalog transaction.
     */
    pub fn save_repository_dependency(
        &self,
        id: &str,
        dependency_id: &str,
        request: RepositoryDependencyRequest,
    ) -> Result<RepositoryDependency, StoreError> {
        if id == dependency_id {
            return Err(invalid(SELF_DEPENDENCY));
        }
        let description = request.description.trim();
        if description.encode_utf16().count() > MAX_DEPENDENCY_DESCRIPTION_LENGTH
            || description.chars().any(char::is_control)
        {
            return Err(StoreError::Invalid(format!(
                "Use a single-line dependency description of at most {MAX_DEPENDENCY_DESCRIPTION_LENGTH} characters."
            )));
        }
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if !state.repositories.items.iter().any(|item| item.id == dependency_id) {
            return Err(StoreError::NotFound);
        }
        let mut updated = state.repositories.clone();
        let item = updated.items.iter_mut().find(|item| item.id == id).ok_or(StoreError::NotFound)?;
        let dependency = RepositoryDependency {
            repository_id: dependency_id.to_owned(),
            description: description.to_owned(),
        };
        if let Some(existing) = item.depends_on.iter_mut().find(|link| link.repository_id == dependency_id) {
            existing.description.clone_from(&dependency.description);
        } else {
            item.depends_on.push(dependency.clone());
        }
        self.commit(&self.catalog_path(REPOSITORY_FILE), &updated)?;
        state.repositories = updated;
        Ok(dependency)
    }

    /**
     * Removes only the specified dependency, leaving both repositories registered.
     */
    pub fn delete_repository_dependency(&self, id: &str, dependency_id: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut updated = state.repositories.clone();
        let item = updated.items.iter_mut().find(|item| item.id == id).ok_or(StoreError::NotFound)?;
        let before = item.depends_on.len();
        item.depends_on.retain(|link| link.repository_id != dependency_id);
        if item.depends_on.len() == before {
            return Err(StoreError::NotFound);
        }
        self.commit(&self.catalog_path(REPOSITORY_FILE), &updated)?;
        state.repositories = updated;
        Ok(())
    }

    /**
     * Removes catalog metadata, dependencies and default selection for this repository.
     */
    pub fn delete_repository(&self, id: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut updated = state.repositories.clone();
        updated.items.retain(|item| item.id != id);
        if updated.items.len() == state.repositories.items.len() {
            return Err(StoreError::NotFound);
        }
        if updated.selected_id == id {
            updated.selected_id.clear();
        }
        for item in &mut updated.items {
            item.depends_on.retain(|link| link.repository_id != id);
        }
        self.commit(&self.catalog_path(REPOSITORY_FILE), &updated)?;
        state.repositories = updated;
        Ok(())
    }

    /**
     * Persists a validated default selection for the later run form without starting a run.
     */
    pub fn select_repository(&self, id: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if !id.is_empty() {
            let item = state
                .repositories
                .items
                .iter()
                .find(|item| item.id == id)
                .ok_or(StoreError::NotFound)?;
            if item.windows.is_some() {
                return Err(invalid("Windows repositories are available for indexing only."));
            }
            repositories::resolve(self.repository_root.as_deref(), &item.path)
                .map_err(StoreError::Invalid)?;
        }
        let mut updated = state.repositories.clone();
        updated.selected_id = id.to_owned();
        self.commit(&self.catalog_path(REPOSITORY_FILE), &updated)?;
        state.repositories = updated;
        Ok(())
    }

    /**
     * Browses directory metadata inside the configured share and nothing outside it.
     */
    pub fn browse_repositories(&self, requested: &str) -> Result<BrowseResult, StoreError> {
        repositories::browse(self.repository_root.as_deref(), requested)
            .map_err(StoreError::Invalid)
    }

    /**
     * Keeps each fixed catalog filename beside the existing workflow catalog.
     */
    fn catalog_path(&self, filename: &str) -> PathBuf {
        self.path
            .parent()
            .expect("catalog has parent")
            .join(filename)
    }

    /**
     * Synchronizes and replaces one catalog file before publishing updated in-memory state.
     */
    fn commit<T: Serialize>(&self, path: &Path, value: &T) -> Result<(), StoreError> {
        let result = (|| -> io::Result<()> {
            let mut temporary =
                tempfile::NamedTempFile::new_in(path.parent().expect("catalog has parent"))?;
            serde_json::to_writer_pretty(&mut temporary, value).map_err(io::Error::other)?;
            temporary.flush()?;
            temporary.as_file().sync_all()?;
            temporary.persist(path).map_err(io::Error::other)?;
            Ok(())
        })();
        result.map_err(|error| {
            eprintln!("Catalog write failed: {error}");
            StoreError::Unavailable
        })
    }

    pub fn team_workspace(&self) -> Result<crate::team::TeamWorkspace, StoreError> {
        Ok(self.state.lock().map_err(|_| StoreError::Unavailable)?.team.clone())
    }

    pub fn edit_team(&self, edit: impl FnOnce(&mut crate::team::TeamWorkspace) -> Result<(), StoreError>) -> Result<crate::team::TeamWorkspace, StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut workspace = state.team.clone();
        edit(&mut workspace)?;
        self.commit(&self.catalog_path(TEAM_FILE), &workspace)?;
        state.team = workspace.clone();
        Ok(workspace)
    }
    /**
     * Returns report metadata in reverse commit order without cloning evidence.
     */
    pub(crate) fn report_snapshot_summaries(&self) -> Result<Vec<Summary>, StoreError> {
        let state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        Ok(state.report_snapshots.iter().rev().map(Snapshot::summary).collect())
    }

    /**
     * Retrieves only the immutable snapshot identified by the caller.
     */
    pub(crate) fn report_snapshot(&self, id: &str) -> Result<Snapshot, StoreError> {
        self.state
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .report_snapshots
            .iter()
            .find(|item| item.id == id)
            .cloned()
            .ok_or(StoreError::NotFound)
    }

    /**
     * Atomically captures the exact preview, with idempotent retries under the catalog lock.
     */
    pub(crate) fn save_report_snapshot(&self, request: SaveSnapshot) -> Result<Snapshot, StoreError> {
        if !crate::domain::valid_id(&request.id) {
            return Err(invalid("Report snapshot identifier is invalid."));
        }
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if let Some(existing) = state.report_snapshots.iter().find(|item| item.id == request.id) {
            return if existing.matches(&request) {
                Ok(existing.clone())
            } else {
                Err(StoreError::Conflict("That snapshot already exists with different report data.".into()))
            };
        }
        let preview = reports::build_preview(request.filter)?;
        if preview.revision != request.revision {
            return Err(StoreError::Conflict("The report preview changed. Preview it again before saving.".into()));
        }
        let snapshot = Snapshot {
            id: request.id,
            saved_at: Utc::now().to_rfc3339(),
            preview,
        };
        let mut updated = state.report_snapshots.clone();
        updated.push(snapshot.clone());
        self.commit(&self.catalog_path(SNAPSHOT_FILE), &updated)?;
        state.report_snapshots = updated;
        Ok(snapshot)
    }

    /**
     * Returns saved runs without claiming any process has started.
     */
    pub fn runs(&self) -> Result<Value, StoreError> {
        let records = self
            .state
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .runs
            .clone();
        let mut records = records;
        records.sort_by_key(|run| {
            std::cmp::Reverse(chrono::DateTime::parse_from_rfc3339(&run.updated_at).ok())
        });
        Ok(json!(
            records
                .iter()
                .map(|run| crate::run_files::view(self.data_directory(), run, false))
                .collect::<Vec<_>>()
        ))
    }

    /**
     * Reads one immutable run identity and its current committed intake.
     */
    pub fn run(&self, key: &str) -> Result<Value, StoreError> {
        let record = self.run_record(key)?;
        Ok(crate::run_files::view(self.data_directory(), &record, true))
    }

    /**
     * Creates one atomic intake record with definitions captured under the catalog lock.
     */
    pub fn create_run(&self, input: crate::runs::RunInput) -> Result<Value, StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if state.runs.len() >= crate::runs::MAX_RUNS {
            return Err(invalid("The catalog can contain at most 1000 runs."));
        }
        let mut key = format!("run-{}", Utc::now().timestamp_micros());
        while state.runs.iter().any(|run| run.ticket_key == key) {
            key.push('1');
        }
        let record = self.prepare_run(&state, input, None, &key)?;
        let mut updated = state.runs.clone();
        updated.push(record.clone());
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        Ok(crate::run_files::view(self.data_directory(), &record, true))
    }

    /**
     * Applies an inactive intake patch without changing its identity or unrelated snapshots.
     */
    pub fn update_run(&self, key: &str, patch: crate::runs::RunPatch) -> Result<Value, StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .runs
            .iter()
            .position(|run| run.ticket_key == key)
            .ok_or(StoreError::NotFound)?;
        let previous = &state.runs[index];
        if previous
            .executions
            .iter()
            .any(|attempt| attempt.ownership_active())
        {
            return Err(StoreError::Conflict(
                "Cancel the active execution before editing this run.".into(),
            ));
        }
        if patch
            .expected_updated_at
            .as_ref()
            .is_some_and(|value| value != &previous.updated_at)
        {
            return Err(invalid(
                "This run changed after the editor opened. Reload it before saving; your draft has been retained.",
            ));
        }
        let mut record = self.prepare_run(&state, patch.apply(previous), Some(previous), key)?;
        if same_review_intake(previous, &record) {
            return Ok(crate::run_files::view(
                self.data_directory(),
                previous,
                true,
            ));
        }
        record.review_version = crate::revisions::next_version(previous.review_version)?;
        let mut updated = state.runs.clone();
        updated[index] = record.clone();
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        Ok(crate::run_files::view(self.data_directory(), &record, true))
    }

    /**
     * Removes intake metadata only; source and output directories are never recursively deleted.
     */
    pub fn delete_run(&self, key: &str) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        if state.runs.iter().any(|run| {
            run.ticket_key == key
                && run
                    .executions
                    .iter()
                    .any(|attempt| attempt.ownership_active())
        }) {
            return Err(StoreError::Conflict(
                "Cancel the active execution before deleting this run.".into(),
            ));
        }
        let mut updated = state.runs.clone();
        updated.retain(|run| run.ticket_key != key);
        if updated.len() == state.runs.len() {
            return Err(StoreError::NotFound);
        }
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        Ok(())
    }

    /**
     * Reads a bounded run-relative preview after resolving the run identity through the catalog.
     */
    pub fn run_file(
        &self,
        key: &str,
        relative: &str,
    ) -> Result<crate::run_files::FileContent, StoreError> {
        self.run_file_for_execution(key, relative, None)
    }

    /**
     * Checks an optional expected attempt and reads against the same captured run record.
     * An explicitly empty identity asserts that the run has not started an execution.
     */
    pub fn run_file_for_execution(
        &self,
        key: &str,
        relative: &str,
        expected_execution_id: Option<&str>,
    ) -> Result<crate::run_files::FileContent, StoreError> {
        let run = self.run_record(key)?;
        if let Some(expected) = expected_execution_id {
            let matches = match run.executions.last() {
                None => expected.is_empty(),
                Some(attempt) => {
                    !expected.is_empty()
                        && crate::domain::valid_id(&attempt.execution.execution_id)
                        && attempt.execution.recognized_kind().is_some()
                        && attempt.execution.execution_id == expected
                }
            };
            if !matches {
                return Err(StoreError::Conflict(PREVIEW_EXECUTION_CHANGED.into()));
            }
        }
        crate::run_files::read(self.data_directory(), &run, relative)
    }

    /**
     * Publishes one bounded immutable review while holding the existing catalog mutation boundary.
     */
    pub fn capture_review(
        &self,
        key: &str,
        request: crate::revisions::CaptureRequest,
    ) -> Result<Value, StoreError> {
        crate::revisions::validate_request(&request)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .runs
            .iter()
            .position(|run| run.ticket_key == key)
            .ok_or(StoreError::NotFound)?;
        for revision in &state.runs[index].review_revisions {
            if revision.capture_request.request_id == request.request_id {
                if revision.capture_request != request {
                    return Err(StoreError::Conflict(
                        "This review request ID was already used with different inputs.".into(),
                    ));
                }
                drop(state);
                return self.run(key);
            }
            if revision
                .approval
                .as_ref()
                .is_some_and(|approval| approval.request.request_id == request.request_id)
            {
                return Err(StoreError::Conflict(
                    "This request ID belongs to a different review action.".into(),
                ));
            }
        }
        crate::revisions::guards(&state.runs[index], &request)?;
        if state.runs[index]
            .review_revisions
            .iter()
            .any(|revision| revision.execution_id == request.expected_execution_id)
        {
            return Err(StoreError::Conflict(
                "This attempt already has an immutable review revision.".into(),
            ));
        }
        let version = crate::revisions::next_version(state.runs[index].review_version)?;
        let revision =
            crate::revisions::capture(self.data_directory(), &state.runs[index], request)?;
        let mut updated = state.runs.clone();
        updated[index].review_revisions.push(revision);
        updated[index].review_version = version;
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        drop(state);
        self.run(key)
    }

    /**
     * Records only the current unchanged real artifact review; never starts implementation.
     */
    pub fn approve_review(
        &self,
        key: &str,
        request: crate::revisions::ApprovalRequest,
    ) -> Result<Value, StoreError> {
        let guard = crate::revisions::approval_guard(&request);
        crate::revisions::validate_request(&guard)?;
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .runs
            .iter()
            .position(|run| run.ticket_key == key)
            .ok_or(StoreError::NotFound)?;
        for revision in &state.runs[index].review_revisions {
            if revision.capture_request.request_id == request.request_id {
                return Err(StoreError::Conflict(
                    "This request ID belongs to a different review action.".into(),
                ));
            }
            if let Some(approval) = &revision.approval
                && approval.request.request_id == request.request_id
            {
                if approval.request != request {
                    return Err(StoreError::Conflict(
                        "This approval request ID was already used with different inputs.".into(),
                    ));
                }
                drop(state);
                return self.run(key);
            }
        }
        crate::revisions::guards(&state.runs[index], &guard)?;
        let revision_index = state.runs[index]
            .review_revisions
            .iter()
            .position(|revision| revision.revision_id == request.revision_id)
            .ok_or(StoreError::NotFound)?;
        let revision = &state.runs[index].review_revisions[revision_index];
        if revision.content_hash != request.content_hash || revision.approval.is_some() {
            return Err(StoreError::Conflict(
                "The revision hash changed or this revision was already approved. Refresh the run."
                    .into(),
            ));
        }
        crate::revisions::approve_ready(self.data_directory(), &state.runs[index], revision)?;
        let version = crate::revisions::next_version(state.runs[index].review_version)?;
        let mut updated = state.runs.clone();
        updated[index].review_revisions[revision_index].approval =
            Some(crate::revisions::acknowledgement(request, version));
        updated[index].review_version = version;
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        drop(state);
        self.run(key)
    }

    /**
     * Records approval while holding the same catalog lock used for intake edits and new attempts.
     */
    pub(crate) fn approve_workflow_plan(
        &self,
        key: &str,
        request: crate::full_workflow_plan::ApprovalRequest,
    ) -> Result<Value, StoreError> {
        let state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let run = state.runs.iter().find(|run| run.ticket_key == key).ok_or(StoreError::NotFound)?;
        crate::full_workflow_plan::approve(self.data_directory(), run, request)?;
        Ok(crate::run_files::view(self.data_directory(), run, true))
    }

    /**
     * Serializes a human review with intake edits, approval, and attempt creation.
     */
    pub(crate) fn record_b3_review(
        &self,
        key: &str,
        request: crate::full_workflow_plan::HumanReviewRequest,
    ) -> Result<Value, StoreError> {
        let state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let run = state.runs.iter().find(|run| run.ticket_key == key).ok_or(StoreError::NotFound)?;
        crate::full_workflow_plan::record_human_review(self.data_directory(), run, request)?;
        Ok(crate::run_files::view(self.data_directory(), run, true))
    }

    /**
     * Reads one published revision from one captured record without repairing or generating files.
     */
    pub fn review(&self, key: &str, revision_id: &str) -> Result<Value, StoreError> {
        let run = self.run_record(key)?;
        let revision = run
            .review_revisions
            .iter()
            .find(|revision| revision.revision_id == revision_id)
            .ok_or(StoreError::NotFound)?;
        Ok(crate::revisions::detail(
            self.data_directory(),
            &run,
            revision,
        ))
    }

    /**
     * Reads exact hash-bound snapshot bytes independently of later attempts or navigation.
     */
    pub fn review_file(
        &self,
        key: &str,
        revision_id: &str,
        relative: &str,
        expected_hash: &str,
    ) -> Result<Value, StoreError> {
        let run = self.run_record(key)?;
        let revision = run
            .review_revisions
            .iter()
            .find(|revision| revision.revision_id == revision_id)
            .ok_or(StoreError::NotFound)?;
        crate::revisions::file(
            self.data_directory(),
            &run,
            revision,
            relative,
            expected_hash,
        )
    }

    /**
     * Copies one record before filesystem preview work so readers do not hold the catalog mutex.
     */
    pub fn run_record(&self, key: &str) -> Result<crate::runs::RunRecord, StoreError> {
        self.state
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .runs
            .iter()
            .find(|run| run.ticket_key == key)
            .cloned()
            .ok_or(StoreError::NotFound)
    }

    /**
     * Executes one store-only Docker ownership transaction; no runner lock is acquired inside it.
     */
    pub(crate) fn broker_transaction<T>(
        &self,
        action: impl FnOnce(&mut Vec<crate::runs::RunRecord>) -> Result<(T, bool), StoreError>,
    ) -> Result<T, StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut updated = state.runs.clone();
        let (value, changed) = action(&mut updated)?;
        if changed {
            self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
            state.runs = updated;
        }
        Ok(value)
    }

    /**
     * Captures current global execution ownership without exposing mutable catalog internals.
     */
    pub(crate) fn broker_records(&self) -> Result<Vec<crate::runs::RunRecord>, StoreError> {
        Ok(self
            .state
            .lock()
            .map_err(|_| StoreError::Unavailable)?
            .runs
            .clone())
    }

    /**
     * Applies startup-only fixed broker intake eligibility without weakening repository validation.
     */
    pub(crate) fn set_workflow_simulation_configured(&self, value: bool) {
        self.workflow_simulation_configured.store(value, std::sync::atomic::Ordering::Release);
    }

    /**
     * Records startup pairing for the standard Docker simulation intake exception.
     */
    pub(crate) fn set_broker_configured(&self, value: bool) {
        self.broker_configured
            .store(value, std::sync::atomic::Ordering::Release);
    }

    /**
     * Resolves the independent catalog directory used for future run-owned output folders.
     */
    pub fn data_directory(&self) -> &Path {
        self.path.parent().expect("catalog has parent")
    }

    /**
     * Serializes idempotency, intake freshness, and the single global execution reservation.
     */
    pub(crate) fn begin_execution(
        &self,
        key: &str,
        request: &crate::runner::StartRequest,
    ) -> Result<(crate::runs::RunRecord, bool), StoreError> {
        self.reserve_execution(key, request, None, false)
    }

    /**
     * Reserves the same global slot with fixed Docker ownership published atomically.
     */
    pub(crate) fn begin_broker_execution(
        &self,
        key: &str,
        request: &crate::runner::StartRequest,
        reservation: crate::broker::Reservation<'_>,
    ) -> Result<(crate::runs::RunRecord, bool), StoreError> {
        self.reserve_execution(key, request, Some(reservation), false)
    }

    /**
     * Reserves a built-in plan or captured custom workflow for the model-free local simulator.
     */
    pub(crate) fn begin_workflow_simulation(
        &self,
        key: &str,
        request: &crate::runner::StartRequest,
    ) -> Result<(crate::runs::RunRecord, bool), StoreError> {
        self.reserve_execution(key, request, None, true)
    }

    /**
     * Commits an intake-bound reservation under the shared catalog mutex.
     */
    fn reserve_execution(
        &self,
        key: &str,
        request: &crate::runner::StartRequest,
        broker: Option<crate::broker::Reservation<'_>>,
        workflow_simulation: bool,
    ) -> Result<(crate::runs::RunRecord, bool), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .runs
            .iter()
            .position(|run| run.ticket_key == key)
            .ok_or(StoreError::NotFound)?;
        if let Some(previous) = state.runs[index]
            .executions
            .iter()
            .find(|attempt| attempt.request.request_id == request.request_id)
        {
            if previous.request != *request {
                return Err(StoreError::Conflict(
                    "This request ID was already used with different inputs.".into(),
                ));
            }
            return Ok((state.runs[index].clone(), false));
        }
        let run = &state.runs[index];
        if !run.repository_targets.is_empty() && !(workflow_simulation && !run.workflow_id.is_empty()) {
            return Err(StoreError::Unsupported(crate::runs::REPOSITORY_PLAN_ONLY.into()));
        }
        if run.updated_at != request.expected_updated_at {
            return Err(StoreError::Conflict(
                "This run changed. Reload it before starting an execution.".into(),
            ));
        }
        if workflow_simulation {
            let custom = !run.workflow_id.is_empty()
                && run.workflow_snapshot.as_ref().is_some_and(|workflow| workflow.id == run.workflow_id);
            if !request.dry_run || !(custom || crate::full_workflow_plan::selected(run)) {
                return Err(StoreError::Invalid("Select Full workflow or a saved custom workflow for offline simulation.".into()));
            }
        } else if !run.workflow_id.is_empty() || !matches!(run.mode.as_str(), "AnalyzeOnly" | "FullFlow") {
            return Err(StoreError::Invalid(
                "Execution supports the standard AnalyzeOnly and FullFlow flows only.".into(),
            ));
        }
        if !request.dry_run {
            crate::analysis::eligibility(run, self.data_directory())
                .map_err(StoreError::Invalid)?;
        }
        if state.runs.iter().any(|run| {
            run.executions
                .iter()
                .any(|attempt| attempt.ownership_active())
        }) {
            return Err(StoreError::Conflict(
                "Another execution is active. Cancel it or wait for it to finish.".into(),
            ));
        }
        if run.executions.len() >= crate::runner::MAX_ATTEMPTS {
            return Err(StoreError::Invalid(
                "This run reached the execution attempt limit. Create a new run.".into(),
            ));
        }
        if broker.is_some() && run.source != "Manual" {
            return Err(StoreError::Invalid("Docker SAMPLE supports Manual standard analysis with an effective worker limit of one.".into()));
        }
        let fixture_payload = if broker.is_some_and(|b| b.fixture.is_some()) {
            Some(crate::analysis_worker::capture(run).map_err(|_| StoreError::Invalid("The model-free fixture needs supplied context and two captured analysis roles within its unchanged 4 KiB worker input limit. Use small generated agent settings and task text; no input is truncated.".into()))?)
        } else {
            None
        };
        let execution_id = format!(
            "exec-{}",
            Utc::now().timestamp_nanos_opt().unwrap_or_default()
        );
        let mut updated = state.runs.clone();
        updated[index].review_version = crate::revisions::next_version(run.review_version)?;
        updated[index]
            .executions
            .push(crate::runner::ExecutionAttempt {
                execution: crate::runner::Execution {
                    execution_id: execution_id.clone(),
                    executor: if workflow_simulation { Some(crate::workflow_simulation::EXECUTOR.into()) } else { broker.map(|_| "docker-broker".into()) },
                    cleanup_pending: false,
                    kind: Some(
                        if request.dry_run {
                            "simulation"
                        } else {
                            "analysis"
                        }
                        .into(),
                    ),
                    dry_run: request.dry_run,
                    analysis_outcome: None,
                    analysis_message: String::new(),
                    state: "starting".into(),
                    started_at: Utc::now().to_rfc3339(),
                    ended_at: None,
                    exit_code: None,
                    diagnostic: if request.dry_run {
                        "Preparing an isolated simulation. No live agent will run."
                    } else {
                        "Preparing isolated read-only analysis. Implementation is disabled."
                    }
                    .into(),
                },
                request: request.clone(),
                workflow_report: None,
                broker: broker.map(|reservation| crate::broker::BrokerAttempt {
                    version: if reservation.fixture.is_some() {
                        crate::analysis_worker::PROTOCOL_VERSION
                    } else {
                        crate::broker::PROTOCOL_VERSION
                    },
                    fixture_payload: fixture_payload.clone(),
                    fixture_scenario: reservation.fixture,
                    fixture_outcome: None,
                    job_id: format!("job-{execution_id}"),
                    image_id: reservation.image.into(),
                    profile_hash: if reservation.fixture.is_some() {
                        crate::analysis_worker::PROFILE_HASH
                    } else {
                        crate::broker::PROFILE_HASH
                    }
                    .into(),
                    epoch: reservation.epoch.into(),
                    materialized: false,
                    broker_id: None,
                    session_id: None,
                    lease_id: None,
                    fence: 1,
                    nonce: None,
                    deadline_at: None,
                    container_id: None,
                    cleanup_required: false,
                    cancel_requested: false,
                    result_hash: None,
                    result_request_id: None,
                    cleanup_hash: None,
                    cleanup_request_id: None,
                    cleanup_reason: None,
                }),
            });
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        Ok((state.runs[index].clone(), true))
    }

    /**
     * Publishes a new handoff simulation checkpoint atomically with its final or paused state.
     */
    pub(crate) fn finish_workflow_checkpoint(
        &self, key: &str, report: crate::workflow_simulation::Report,
    ) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state.runs.iter().position(|run| run.ticket_key == key).ok_or(StoreError::NotFound)?;
        let run = &state.runs[index];
        if !run.executions.last().is_some_and(|attempt| {
            attempt.execution.is_workflow_simulation() && attempt.execution.state == "starting"
                && attempt.execution.execution_id == report.execution_id && attempt.request.expected_updated_at == run.updated_at
        }) {
            return Err(StoreError::Conflict(crate::workflow_simulation::DEPLOYMENT_STALE.into()));
        }
        self.commit_workflow_checkpoint(&mut state, index, report)
    }

    /**
     * Commits one exact manual decision together with any newly simulated steps and artifacts.
     */
    pub(crate) fn confirm_workflow_deployment(
        &self, key: &str, request: crate::workflow_simulation::DeploymentConfirmation,
    ) -> Result<Value, StoreError> {
        use crate::workflow_simulation::{self, DEPLOYMENT_STALE};
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state.runs.iter().position(|run| run.ticket_key == key).ok_or(StoreError::NotFound)?;
        let run = &state.runs[index];
        let mut report = run.executions.last().filter(|attempt| {
            attempt.execution.is_workflow_simulation() && !attempt.ownership_active()
                && attempt.execution.execution_id == request.execution_id && attempt.request.expected_updated_at == run.updated_at
        }).and_then(|attempt| attempt.workflow_report.clone())
            .ok_or_else(|| StoreError::Conflict(DEPLOYMENT_STALE.into()))?;
        if report.confirm(&request)? {
            if state.runs.iter().any(|run| run.executions.iter().any(|attempt| attempt.ownership_active())) {
                return Err(StoreError::Conflict("Another execution is active. Wait for it to finish.".into()));
            }
            let report = workflow_simulation::resume(run, report).map_err(|_| StoreError::Unavailable)?;
            self.commit_workflow_checkpoint(&mut state, index, report)?;
        }
        Ok(crate::run_files::view(self.data_directory(), &state.runs[index], true))
    }

    pub(crate) fn approve_workflow_review(
        &self, key: &str, request: crate::workflow_simulation::ReviewRequest,
    ) -> Result<Value, StoreError> {
        use crate::workflow_simulation::{self, DEPLOYMENT_STALE};
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state.runs.iter().position(|run| run.ticket_key == key).ok_or(StoreError::NotFound)?;
        let run = &state.runs[index];
        let mut report = run.executions.last().filter(|attempt| {
            attempt.execution.is_workflow_simulation() && attempt.execution.dry_run && !attempt.ownership_active()
                && attempt.execution.execution_id == request.execution_id && attempt.request.expected_updated_at == run.updated_at
                && !run.workflow_id.is_empty()
        }).and_then(|attempt| attempt.workflow_report.clone())
            .ok_or_else(|| StoreError::Conflict(DEPLOYMENT_STALE.into()))?;
        if report.approve_review(&request)? {
            if state.runs.iter().any(|run| run.executions.iter().any(|attempt| attempt.ownership_active())) {
                return Err(StoreError::Conflict("Another execution is active. Wait for it to finish.".into()));
            }
            let report = workflow_simulation::resume(run, report).map_err(|_| StoreError::Unavailable)?;
            self.commit_workflow_checkpoint(&mut state, index, report)?;
        }
        Ok(crate::run_files::view(self.data_directory(), &state.runs[index], true))
    }

    /**
     * Persists the report and receipt under the same catalog commit as the attempt state.
     */
    fn commit_workflow_checkpoint(
        &self, state: &mut CatalogState, index: usize, mut report: crate::workflow_simulation::Report,
    ) -> Result<(), StoreError> {
        use crate::workflow_simulation::{DEPLOYMENT_PENDING, Status};
        let (status, message) = match report.status {
            Status::WaitingDeployment => (DEPLOYMENT_PENDING, "Waiting for manual deployment confirmation."),
            Status::WaitingReview => ("completed", "Workflow simulation reached a human review step. Later steps did not run."),
            Status::Complete => ("completed", "Offline workflow simulation completed. All generated artifacts are samples."),
            Status::Failed => ("failed", "A simulated step or deployment failed. Dependent steps are blocked."),
            Status::Cancelled => ("cancelled", "A simulated step or deployment was cancelled. Dependent steps are blocked."),
            _ => return Err(StoreError::Unavailable),
        };
        let mut updated = state.runs.clone();
        let run = &mut updated[index];
        run.review_version = crate::revisions::next_version(run.review_version)?;
        let attempt = run.executions.last_mut().ok_or(StoreError::NotFound)?;
        let now = Utc::now().to_rfc3339();
        report.updated_at.clone_from(&now);
        attempt.execution.state = status.into();
        attempt.execution.diagnostic = message.into();
        attempt.execution.ended_at = (report.status != Status::WaitingDeployment).then_some(now);
        attempt.workflow_report = Some(report);
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        Ok(())
    }

    /**
     * Persists only the currently owned attempt and never infers ownership from a saved PID.
     */
    pub(crate) fn execution_state(
        &self,
        key: &str,
        id: &str,
        status: &str,
        code: Option<i32>,
        diagnostic: &str,
    ) -> Result<(), StoreError> {
        self.finish_execution(key, id, status, code, diagnostic, None)
    }

    /**
     * Commits process state and a separately validated analysis outcome in one atomic catalog update.
     */
    pub(crate) fn finish_execution(
        &self,
        key: &str,
        id: &str,
        status: &str,
        code: Option<i32>,
        diagnostic: &str,
        analysis_result: Option<(String, String)>,
    ) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let index = state
            .runs
            .iter()
            .position(|run| run.ticket_key == key)
            .ok_or(StoreError::NotFound)?;
        let mut updated = state.runs.clone();
        let execution = &mut updated[index]
            .executions
            .last_mut()
            .ok_or(StoreError::NotFound)?
            .execution;
        if execution.execution_id != id {
            return Err(StoreError::Conflict(
                "This execution is obsolete. Reload the run.".into(),
            ));
        }
        execution.state = status.into();
        execution.exit_code = code;
        execution.diagnostic = diagnostic.into();
        if let Some((outcome, message)) = analysis_result {
            execution.analysis_outcome = Some(outcome);
            execution.analysis_message = message;
        }
        if !execution.active() {
            execution.ended_at = Some(Utc::now().to_rfc3339());
        }
        self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
        state.runs = updated;
        Ok(())
    }

    /**
     * Reconciles interrupted attempts before new execution is enabled, without resuming or killing saved PIDs.
     */
    pub(crate) fn recover_executions(&self) -> Result<(), StoreError> {
        let mut state = self.state.lock().map_err(|_| StoreError::Unavailable)?;
        let mut updated = state.runs.clone();
        let mut changed = false;
        for run in &mut updated {
            for attempt in &mut run.executions {
                if attempt.ownership_active() {
                    if attempt
                        .execution
                        .executor
                        .as_deref()
                        .is_some_and(|kind| kind != "native" && !attempt.execution.is_workflow_simulation())
                        || attempt.broker.is_some()
                    {
                        if let Some(meta) = attempt.broker.as_mut().filter(|m| {
                            m.recognized()
                                && attempt.execution.executor.as_deref() == Some("docker-broker")
                        }) {
                            if meta.lease_id.is_none() {
                                attempt.execution.state = "interrupted".into();
                                attempt.execution.ended_at = Some(Utc::now().to_rfc3339());
                                attempt.execution.diagnostic =
                                    "The API stopped before Docker worker authority was issued."
                                        .into();
                                changed = true;
                                continue;
                            }
                            if !meta.cleanup_required {
                                meta.cleanup_required = true;
                                meta.fence =
                                    meta.fence.checked_add(1).ok_or(StoreError::Unavailable)?;
                                changed = true;
                            }
                        }
                        if !attempt.execution.cleanup_pending
                            || attempt.execution.state != "cancelling"
                        {
                            changed = true;
                        }
                        attempt.execution.cleanup_pending = true;
                        attempt.execution.state = "cancelling".into();
                        attempt.execution.diagnostic="Previous Docker ownership remains unresolved. Exact broker cleanup is required before another run.".into();
                        continue;
                    }
                    attempt.execution.state = "interrupted".into();
                    attempt.execution.ended_at = Some(Utc::now().to_rfc3339());
                    attempt.execution.diagnostic = "The previous server stopped. This execution was not resumed; inspect its retained logs before retrying.".into();
                    changed = true;
                }
            }
        }
        if changed {
            self.commit(&self.catalog_path(crate::runs::RUN_FILE), &updated)?;
            state.runs = updated;
        }
        Ok(())
    }

    /**
     * Validates intake, snapshots current definitions, and records only actual metadata changes.
     */
    fn prepare_run(
        &self,
        state: &CatalogState,
        input: crate::runs::RunInput,
        old: Option<&crate::runs::RunRecord>,
        key: &str,
    ) -> Result<crate::runs::RunRecord, StoreError> {
        use crate::runs::{self, RunEvent, RunRecord, SavedRepositoryTarget};
        let input = runs::normalize(input).map_err(StoreError::Invalid)?;
        let mode = if input.workflow_id.is_empty() {
            input.mode.clone()
        } else {
            "AnalyzeOnly".into()
        };
        let auto_ticket = runs::standalone(&mode) && input.ticket.trim().is_empty();
        let source = if auto_ticket {
            "Manual".to_owned()
        } else {
            input.source.clone()
        };
        let (ticket_id, ticket_url) = if auto_ticket {
            (
                old.filter(|run| run.auto_ticket)
                    .map(|run| run.source_ticket_id.clone())
                    .unwrap_or_else(|| format!("CHECK-{key}")),
                String::new(),
            )
        } else {
            runs::ticket(&source, &input.ticket).map_err(StoreError::Invalid)?
        };
        if state.runs.iter().any(|run| {
            run.ticket_key != key
                && run.source == source
                && run.source_ticket_id.eq_ignore_ascii_case(&ticket_id)
                && runs::site_key(&run.ticket_url) == runs::site_key(&ticket_url)
        }) {
            return Err(invalid(
                "A run already exists for this ticket and source site. Open that run or choose a different task ID.",
            ));
        }
        let same_targets = old.is_some_and(|run| run.repository_targets.len() == input.repository_targets.len()
            && input.repository_targets.iter().all(|target| run.repository_targets.iter().any(|saved| saved.target.repository_id == target.repository_id)));
        let repository_targets = input.repository_targets.iter().map(|target| {
            let saved_name = old.and_then(|run| run.repository_targets.iter()
                .find(|saved| saved.target.repository_id == target.repository_id))
                .map(|saved| &saved.repository_name);
            let repository_name = saved_name.or_else(|| state.repositories.items.iter()
                .find(|repository| repository.id == target.repository_id)
                .map(|repository| &repository.name))
                .ok_or_else(|| invalid("A selected repository is no longer registered. Choose another repository."))?;
            let previous = old.and_then(|run| run.repository_targets.iter().find(|saved| saved.target.repository_id == target.repository_id));
            let depends_on = if same_targets && !input.refresh_repository_relationships {
                previous.map(|saved| saved.depends_on.clone()).unwrap_or_default()
            } else {
                match state.repositories.items.iter().find(|repository| repository.id == target.repository_id) {
                    Some(repository) => repository.depends_on.iter().filter(|link| input.repository_targets.iter().any(|selected| selected.repository_id == link.repository_id)).cloned().collect(),
                    None if input.refresh_repository_relationships => return Err(invalid("Cannot refresh relationships while a selected repository is no longer registered.")),
                    None => previous.map(|saved| saved.depends_on.clone()).unwrap_or_default(),
                }
            };
            Ok(SavedRepositoryTarget { target: target.clone(), repository_name: repository_name.clone(), depends_on })
        }).collect::<Result<Vec<_>, StoreError>>()?;
        let selected_repository = if input.repository_id.is_empty() {
            None
        } else {
            Some(state.repositories.items.iter().find(|repository| repository.id == input.repository_id)
                .ok_or_else(|| invalid("The selected repository is no longer available. Choose another folder."))?)
        };
        if selected_repository.is_some_and(|repository| repository.windows.is_some()) {
            return Err(invalid("Windows repositories are available for indexing only."));
        }
        let requested_root = selected_repository
            .map(|repository| repository.path.as_str())
            .unwrap_or(&input.project_root);
        let project_root = if requested_root.is_empty()
            && (!repository_targets.is_empty() || input.check_options.browser_only(&mode)
                || ((mode == crate::full_workflow_plan::MODE || !input.workflow_id.is_empty())
                    && self.workflow_simulation_configured.load(std::sync::atomic::Ordering::Acquire))
                || (self
                    .broker_configured
                    .load(std::sync::atomic::Ordering::Acquire)
                    && source == "Manual"
                    && input.workflow_id.is_empty()
                    && matches!(mode.as_str(), "AnalyzeOnly" | "FullFlow")))
        {
            String::new()
        } else {
            repositories::resolve(self.repository_root.as_deref(), requested_root)
                .map_err(StoreError::Invalid)?
                .to_string_lossy()
                .into_owned()
        };
        let keep_snapshot = old.is_some_and(|run| {
            run.workflow_id == input.workflow_id
                && (!input.workflow_id.is_empty() || (run.mode == mode && run.source == source))
        });
        let mut workflow_snapshot = if input.workflow_id.is_empty() {
            None
        } else if keep_snapshot {
            old.and_then(|run| run.workflow_snapshot.clone())
        } else {
            Some(crate::domain::validate(state.workflows.iter().find(|workflow| workflow.id == input.workflow_id)
                .cloned().ok_or_else(|| invalid("The selected custom workflow is no longer available. Choose a saved workflow again."))?).map_err(StoreError::Invalid)?)
        };
        if !keep_snapshot {
            if let Some(workflow) = &mut workflow_snapshot {
                for step in &mut workflow.steps {
                    step.skill_snapshots = step.skill_ids.iter().map(|id| state.skills.iter()
                        .find(|skill| skill.id == *id && skill.active).cloned()
                        .ok_or_else(|| invalid("A selected workflow skill is unavailable or inactive. Update the workflow before creating a run.")))
                        .collect::<Result<Vec<_>, _>>()?;
                }
            }
        }
        let repository_plan = input.repository_plan.validate(&repository_targets, workflow_snapshot.as_ref())
            .map_err(StoreError::Invalid)?;
        let agent_snapshot = if keep_snapshot {
            old.expect("existing snapshot").agent_snapshot.clone()
        } else {
            let mut ids = std::collections::BTreeSet::new();
            if let Some(workflow) = &workflow_snapshot {
                ids.insert("orchestrator".to_owned());
                for step in &workflow.steps {
                    if matches!(step.kind.as_str(), "agent" | "custom") {
                        ids.insert(
                            agents::resolve_id(&step.agent_id, &step.agent_role, &state.agents)
                                .ok_or_else(|| {
                                    invalid(
                                        "A selected workflow step references an unavailable agent.",
                                    )
                                })?,
                        );
                    } else if step.kind == "jira" {
                        ids.insert("ticket-fetcher".into());
                    }
                }
            } else {
                let roles: &[&str] = match mode.as_str() {
                    "AnalyzeOnly" => &["ticket-fetcher", "orchestrator", "ba-analyst"],
                    "ReviewOnly" => &["strict-reviewer"],
                    "VerifyOnly" => &["verifier"],
                    _ => &[
                        "ticket-fetcher",
                        "orchestrator",
                        "ba-analyst",
                        "db",
                        "be-db",
                        "fe",
                        "strict-reviewer",
                        "verifier",
                    ],
                };
                ids.extend(roles.iter().map(|role| (*role).to_owned()));
                if source == "Jira" {
                    ids.insert("ticket-fetcher".into());
                }
            }
            ids.into_iter()
                .map(|id| {
                    state
                        .agents
                        .iter()
                        .find(|agent| agent.agent.id == id)
                        .cloned()
                        .ok_or_else(|| invalid("A required agent is unavailable."))
                })
                .collect::<Result<Vec<_>, _>>()?
        };
        let now = Utc::now().to_rfc3339();
        let mut events = old.map(|run| run.events.clone()).unwrap_or_default();
        events.push(RunEvent {
            timestamp: now.clone(),
            message: if old.is_some() {
                "Run intake updated. No worker was started."
            } else {
                "Run intake created. No worker was started."
            }
            .into(),
        });
        if events.len() > runs::MAX_EVENTS {
            events.drain(..events.len() - runs::MAX_EVENTS);
        }
        let project_hint = if input.project_hint.trim().is_empty() {
            if !repository_targets.is_empty() {
                REPOSITORY_PLAN_HINT.into()
            } else {
                Path::new(&project_root)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Browser QA".into())
            }
        } else {
            input.project_hint.trim().into()
        };
        Ok(RunRecord {
            ticket_key: key.into(),
            source,
            source_ticket_id: ticket_id,
            ticket_url,
            auto_ticket,
            repository_id: input.repository_id,
            repository_targets,
            repository_plan,
            project_hint,
            project_root,
            max_concurrent_workers: input.max_concurrent_workers,
            max_fix_rounds: input.max_fix_rounds,
            mode,
            standard_mode: input.mode,
            workflow_id: input.workflow_id,
            workflow_name: workflow_snapshot
                .as_ref()
                .map(|workflow| workflow.name.clone())
                .unwrap_or_default(),
            workflow_snapshot,
            agent_snapshot,
            ticket_text: input.ticket_text,
            custom_prompt: input.custom_prompt,
            stop_before_code: input.stop_before_code,
            check_options: input.check_options,
            created_at: old
                .map(|run| run.created_at.clone())
                .unwrap_or_else(|| now.clone()),
            updated_at: now,
            events,
            executions: old.map(|run| run.executions.clone()).unwrap_or_default(),
            review_version: old.map_or(0, |run| run.review_version),
            review_revisions: old
                .map(|run| run.review_revisions.clone())
                .unwrap_or_default(),
        })
    }
}

/**
 * Compares actual normalized intake while excluding activity timestamps and review/execution state.
 */
fn same_review_intake(left: &crate::runs::RunRecord, right: &crate::runs::RunRecord) -> bool {
    left.auto_ticket == right.auto_ticket
        && crate::run_files::options(left) == crate::run_files::options(right)
        && left.ticket_text == right.ticket_text
        && left.custom_prompt == right.custom_prompt
        && serde_json::to_value(&left.agent_snapshot).ok()
            == serde_json::to_value(&right.agent_snapshot).ok()
        && serde_json::to_value(&left.workflow_snapshot).ok()
            == serde_json::to_value(&right.workflow_snapshot).ok()
}

/**
 * Reads a typed catalog, distinguishing absent files from corrupt or inaccessible data.
 */
fn read_catalog<T: DeserializeOwned>(path: &Path) -> io::Result<Option<T>> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes)
            .map(Some)
            .map_err(io::Error::other),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/**
 * Constructs a validation failure with the established user-readable message shape.
 */
fn invalid(message: &str) -> StoreError {
    StoreError::Invalid(message.to_owned())
}
