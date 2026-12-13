import type { Workflow } from '../features/workflows/graph'

const workflowRoute = '/api/agents/workflows'
const fallbackMessage = 'The request failed. Check that the d9 Flow API is running.'

/**
 * Performs a same-origin request and retains server validation messages.
 * @param path Fixed API route assembled only from encoded identifiers.
 * @param options Optional method and JSON payload.
 * @returns The parsed response body.
 */
export async function request<T>(path: string, options?: RequestInit): Promise<T> {
  const response = await fetch(path, options)
  const body = await response.json().catch(() => null)
  if (!response.ok) throw new Error(body?.message || fallbackMessage)
  return body as T
}

export const workflowsApi = {
  /**
   * Loads the shared catalog; no browser-local definitions are substituted.
   */
  list: () => request<Workflow[]>(workflowRoute),
  /**
   * Persists an existing or new definition using its stable identity.
   */
  save: (workflow: Workflow, existing: boolean) => request<Workflow>(
    workflowRoute + (existing ? '/' + encodeURIComponent(workflow.id) : ''),
    { method: existing ? 'PUT' : 'POST', headers: { 'Content-Type': 'application/json' }, body: JSON.stringify(workflow) },
  ),
  /**
   * Removes one definition after the user confirms the named workflow.
   */
  remove: (id: string) => request<{ deleted: boolean }>(workflowRoute + '/' + encodeURIComponent(id), { method: 'DELETE' }),
}

/**
 * Converts caught failures to readable feedback without losing the current draft.
 * @param error Failed operation result.
 * @returns Message suitable for the visible alert.
 */
export function errorMessage(error: unknown): string {
  return error instanceof Error ? error.message : fallbackMessage
}
