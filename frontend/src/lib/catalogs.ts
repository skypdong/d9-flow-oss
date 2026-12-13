import { request } from './api'

/**
 * Stable role profile shared by the Agents page and workflow assignment picker.
 */
export type AgentProfile = {
  id: string; name: string; description: string; context: string; scope: string
  mustDo: string; mustNotDo: string; allowedPaths: string[]; isBuiltIn: boolean
}
/**
 * Editable profile text that may be transferred from Agent Creator to a new agent.
 */
export type AgentDraft = Pick<AgentProfile, 'name' | 'description' | 'context' | 'scope' | 'mustDo' | 'mustNotDo'>
/**
 * Atomic editor payload containing profile and execution preferences.
 */
export type AgentProvider = 'codex' | 'openai-api' | 'anthropic-api' | 'gemini-api' | 'groq-api' | 'xai-api' | 'mistral-api' | 'deepseek-api' | 'openrouter-api' | 'claude-cli' | 'gemini-cli' | 'copilot-cli' | 'grok-cli'
export type AgentConfiguration = { agent: AgentProfile; model: string; reasoningEffort: string; provider?: AgentProvider; connectionId?: string }
/**
 * Advertised model-specific reasoning options.
 */
export type ModelOption = { id: string; name: string; reasoningEfforts: { id: string; description: string }[]; defaultReasoningEffort: string }
/** Git metadata read and sanitized by the Windows helper. */
export type WindowsRepositoryMetadata = { gitRoot: string | null; gitOrigin: string | null }
/** Catalog input returned after a native folder selection. */
export type WindowsFolder = { path: string; windows: WindowsRepositoryMetadata }
/** Persisted repository inventory with paths relative to the selected folder. */
export type RepositoryIndex = { indexedAt: string; files: string[]; truncated: boolean }
/**
 * A direct dependency on another registered repository.
 */
export type RepositoryDependency = { repositoryId: string; description: string }
/**
 * Saved directory metadata and whether the application can access a shared source.
 */
export type Repository = {
  id: string; name: string; path: string; createdAt: string; updatedAt: string; available: boolean; selected: boolean
  dependsOn?: RepositoryDependency[]
  windows?: WindowsRepositoryMetadata | null
  index?: { indexedAt: string; fileCount: number; truncated: boolean } | null
}
/**
 * Bounded, server-validated folder-picker response.
 */
export type BrowseResult = { configured: boolean; available: boolean; currentPath: string; parentPath: string | null; directories: { name: string; path: string }[]; truncated: boolean; message: string }

export const catalogLimits = { name: 120, text: 40000, path: 500 }
export const repositoryDependencyDescriptionLimit = 240
export const defaultAgentId = 'ba-analyst'
const agentRoute = '/api/agents/configurations'
const repositoryRoute = '/api/repositories'

/**
 * Constructs JSON mutations with the same error handling as the workflow client.
 */
function jsonRequest(method: string, value: unknown): RequestInit {
  return { method, headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(value) }
}

export const agentsApi = {
  /**
   * Loads profiles and preferences in one server snapshot.
   */
  list: () => request<AgentConfiguration[]>(agentRoute),
  /**
   * Loads capability metadata without reading account configuration.
   */
  settings: () => request<{ models: ModelOption[]; catalogMessage: string }>('/api/agents/settings'),
  /**
   * Saves the complete profile/model/effort pair atomically.
   */
  save: (value: AgentConfiguration, existing: boolean) => request<AgentConfiguration>(
    agentRoute + (existing ? '/' + encodeURIComponent(value.agent.id) : ''), jsonRequest(existing ? 'PUT' : 'POST', value)),
  /**
   * Removes a custom role only after the server checks workflow references.
   */
  remove: (id: string) => request<{ deleted: boolean }>('/api/agents/catalog/' + encodeURIComponent(id), { method: 'DELETE' }),
}

/**
 * Identifies a single directed link independently of either repository's display name.
 */
function repositoryDependencyRoute(id: string, dependencyId: string) {
  return repositoryRoute + '/' + encodeURIComponent(id) + '/dependencies/' + encodeURIComponent(dependencyId)
}

export const repositoriesApi = {
  /**
   * Loads shared catalog entries and their persisted default-selection state.
   */
  list: () => request<Repository[]>(repositoryRoute),
  /**
   * Registers or updates metadata for an existing shared directory.
   */
  save: (id: string, path: string, existing: boolean) => request<Repository>(
    repositoryRoute + (existing ? '/' + encodeURIComponent(id) : ''), jsonRequest(existing ? 'PUT' : 'POST', { id, path })),
  /**
   * Registers a host-validated Windows folder as display metadata.
   */
  saveWindows: (id: string, folder: WindowsFolder, existing: boolean) => request<Repository>(
    repositoryRoute + '/windows' + (existing ? '/' + encodeURIComponent(id) : ''),
    jsonRequest(existing ? 'PUT' : 'POST', { id, ...folder })),
  /**
   * Retrieves the saved inventory without contacting the helper.
   */
  index: (id: string) => request<RepositoryIndex>(repositoryRoute + '/' + encodeURIComponent(id) + '/index'),
  /**
   * Replaces the inventory after the application validates the captured revision.
   */
  saveIndex: (id: string, expectedUpdatedAt: string, files: string[], truncated: boolean) => request<RepositoryIndex>(
    repositoryRoute + '/' + encodeURIComponent(id) + '/index', jsonRequest('PUT', { expectedUpdatedAt, files, truncated })),
  /**
   * Adds a dependency or updates its description without changing other links.
   */
  saveDependency: (id: string, dependencyId: string, description: string) => request<RepositoryDependency>(
    repositoryDependencyRoute(id, dependencyId), jsonRequest('PUT', { description })),
  /**
   * Removes one relationship while retaining both catalog entries.
   */
  removeDependency: (id: string, dependencyId: string) => request<{ deleted: boolean }>(
    repositoryDependencyRoute(id, dependencyId), { method: 'DELETE' }),
  /**
   * Removes metadata while leaving the source folder intact.
   */
  remove: (id: string) => request<{ deleted: boolean }>(repositoryRoute + '/' + encodeURIComponent(id), { method: 'DELETE' }),
  /**
   * Selects a directory for the later run form without starting any work.
   */
  select: (id: string) => request<{ repositoryId: string }>(repositoryRoute + '/selection', jsonRequest('PUT', { repositoryId: id })),
  /**
   * Browses directories only inside the explicitly configured share.
   */
  browse: (path = '', signal?: AbortSignal) => request<BrowseResult>(repositoryRoute + '/browse', { ...jsonRequest('POST', { path }), signal }),
}
