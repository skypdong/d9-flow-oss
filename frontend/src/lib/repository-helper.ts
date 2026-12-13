import { request } from './api'
import type { WindowsFolder } from './catalogs'

const helperOrigin = 'http://127.0.0.1:5198'
const integrationStatusPath = '/integrations/status'
const githubAuthStatusPath = '/integrations/github-auth-status'
const integrationStatusTimeoutMs = 2500
const invalidIntegrationStatus = 'The Windows helper returned an invalid integration status.'

export type IntegrationStatus = { serena: boolean; codebaseMemory: boolean; codex?: boolean; git?: boolean; githubCli?: boolean }
export type GithubAuthStatus = 'connected' | 'needs-attention' | 'cli-unavailable' | 'unavailable'
export type WorkspaceScan = { root: string; repositories: { id: string; name: string; path: string }[]; relationships: { source: string; target: string; evidence: { file: string; detail: string }[] }[]; partial: boolean }
export type CheckoutObservation = { status: 'matched' | 'mismatch' | 'dirty' | 'unverified'; reason: string }

/**
 * Calls the loopback Windows helper for a read-only operation.
 * @param endpoint Known helper route.
 * @param body JSON payload defined by the route.
 * @param signal Optional cancellation signal.
 * @returns The helper's JSON response.
 */
async function helperRequest<T>(endpoint: '/pick' | '/index' | '/workspace/pick' | '/workspace/select' | '/workspace/cancel' | '/workspace/scan' | '/verify-checkout' | typeof integrationStatusPath | typeof githubAuthStatusPath, body: object, signal?: AbortSignal) {
  try {
    return await request<T | null>(helperOrigin + endpoint, {
      method: 'POST',
      headers: { 'Content-Type': 'application/json', 'X-D9-Repository': '1' },
      body: JSON.stringify(body),
      signal,
    })
  } catch (failure) {
    if (failure instanceof TypeError) throw new Error('Run Start-RepositoryHelper.cmd on Windows, keep its window open, and try again.')
    throw failure
  }
}

/**
 * Reads command presence from the Windows helper and rejects incomplete status replies.
 * @param signal Cancels the request when leaving System Status.
 * @returns Detection flags without command paths or configuration data.
 */
async function readIntegrationStatus(signal: AbortSignal): Promise<IntegrationStatus> {
  const bounded = AbortSignal.any([signal, AbortSignal.timeout(integrationStatusTimeoutMs)])
  const status = await helperRequest<IntegrationStatus>(integrationStatusPath, {}, bounded)
  if (typeof status?.serena !== 'boolean' || typeof status.codebaseMemory !== 'boolean') {
    throw new Error(invalidIntegrationStatus)
  }
  for (const value of [status.codex, status.git, status.githubCli]) {
    if (value !== undefined && typeof value !== 'boolean') throw new Error(invalidIntegrationStatus)
  }
  return status
}

export const repositoryHelper = {
  pickWorkspace: () => helperRequest<{ path: string; token: string }>('/workspace/pick', {}),
  selectWorkspace: (path: string) => helperRequest<{ path: string; token: string }>('/workspace/select', { path }),
  cancelWorkspacePicker: () => helperRequest<{ cancelled: boolean }>('/workspace/cancel', {}),
  scanWorkspace: (token: string) => helperRequest<WorkspaceScan>('/workspace/scan', { token }),
  verifyCheckout: (path: string, branch: string, revision: string) => helperRequest<CheckoutObservation>('/verify-checkout', { path, branch, revision }),
  integrationStatus: readIntegrationStatus,
  githubAuthStatus: async (signal: AbortSignal): Promise<GithubAuthStatus> => {
    const result = await helperRequest<{ status: GithubAuthStatus }>(githubAuthStatusPath, {}, AbortSignal.any([signal, AbortSignal.timeout(10000)]))
    if (!result || !['connected', 'needs-attention', 'cli-unavailable', 'unavailable'].includes(result.status)) throw new Error('Invalid GitHub status')
    return result.status
  },
  pick: () => helperRequest<WindowsFolder>('/pick', {}),
  index: (path: string) => helperRequest<{ path: string; files: string[]; truncated: boolean }>('/index', { path }),
}
