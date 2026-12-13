import { test, expect } from '@playwright/test'
import type { Page } from '@playwright/test'
import type { RunDetail, RuntimeCapabilities } from '../src/lib/runs'

const runRoute = '/api/agents/runs'
const fixtureTime = '2026-11-19T00:00:00Z'

/**
 * Retains a response until the test has observed the pending UI.
 * @returns A manually released promise.
 */
function deferred() {
  let release = () => {}
  const promise = new Promise<void>(resolve => { release = resolve })
  return { promise, release }
}

/**
 * Builds only generated server records; no browser test starts a process or changes a repository.
 * @param ticket Distinct visible fixture identity.
 * @returns A detached run with explicit analysis and simulation capabilities.
 */
function savedRun(ticket: string): RunDetail {
  return { ticketKey: 'run-' + ticket.toLowerCase(), source: 'Manual', sourceTicketId: ticket, ticketUrl: '', autoTicket: false,
    repositoryId: '', projectRoot: '/generated/project', projectHint: 'Generated simulation fixture', mode: 'AnalyzeOnly', standardMode: 'AnalyzeOnly',
    workflowId: '', workflowName: '', maxConcurrentWorkers: 3, stopBeforeCode: true,
    checkOptions: { changeSource: 'WorkingTree', baseRef: '', pullRequestUrl: '', qaKind: 'Code', appUrl: '', environment: '', scenarios: '', allowedActions: '' },
    status: 'not-started', phase: 'intake', isActive: false, executionAvailable: false, executionMessage: 'Simulation only',
    createdAt: fixtureTime, updatedAt: fixtureTime, artifactCount: 0,
    ticketText: 'Generated acceptance criteria', customPrompt: '', workflowSnapshot: null, agentSnapshot: [], artifacts: [], logs: [], requests: [],
    execution: null, capabilities: { canAnalyze: true, analyzeReason: '', canSimulate: true, canStart: false, canCancel: false, canEdit: true, canDelete: true, reason: '' } }
}

/**
 * Advertises generated analysis and simulation capabilities only inside intercepted tests.
 * @returns A runtime fixture available only inside route interception.
 */
function runtime(): RuntimeCapabilities {
  return { platform: 'windows', configured: true, dryRunAvailable: true, liveExecutionAvailable: true, analysisAvailable: true, analysisReason: '', implementationAvailable: false,
    supportsCancellation: true, maxConcurrentRuns: 1, effectiveWorkerLimit: 1, bundleVersion: 'fixture', reason: '' }
}

/**
 * Replaces one server attempt without allowing the browser to invent a lifecycle transition.
 * @param run Existing generated intake.
 * @param state Desired server-confirmed state.
 * @returns An updated detail with consistent capabilities.
 */
function executing(run: RunDetail, state: 'running' | 'cancelled', kind: 'analysis' | 'simulation' = 'simulation'): RunDetail {
  const active = state === 'running'
  return { ...run, status: state, phase: 'simulation', isActive: active,
    capabilities: { canAnalyze: !active, analyzeReason: '', canSimulate: !active, canStart: false, canCancel: active, canEdit: !active, canDelete: !active, reason: '' },
    execution: { executionId: 'attempt-' + kind + '-' + run.ticketKey, kind, dryRun: kind === 'simulation', state, startedAt: fixtureTime,
      endedAt: active ? null : '2026-11-19T00:01:00Z', exitCode: active ? null : 1, diagnostic: '' } }
}

/**
 * Intercepts every API call so these lifecycle checks cannot invoke the real runner.
 * @param page Isolated browser page.
 * @param records Generated run details to serve.
 * @param available Whether this mock server implements runtime discovery.
 * @returns Mutable server state and captured explicit action requests.
 */
async function mockServer(page: Page, records: RunDetail[], available = true) {
  const server = { records, starts: [] as Record<string, unknown>[], cancels: [] as Record<string, unknown>[],
    startGate: null as ReturnType<typeof deferred> | null, cancelGate: null as ReturnType<typeof deferred> | null,
    startFailures: 0, detailRequests: 0, analysisAvailable: true }
  await page.route('**/api/**', async route => {
    const call = route.request()
    const path = new URL(call.url()).pathname
    const parts = path.slice(runRoute.length + 1).split('/')
    const run = server.records.find(item => item.ticketKey === parts[0])
    let body: unknown = []
    let status = 200
    if (path === '/api/agents/runtime') {
      status = available ? 200 : 404
      body = available ? { ...runtime(), analysisAvailable: server.analysisAvailable, liveExecutionAvailable: server.analysisAvailable, analysisReason: server.analysisAvailable ? '' : 'Read-only policy probe failed' } : { message: 'Runtime discovery unavailable' }
    } else if (path === runRoute) body = server.records
    else if (run && parts[1] === 'start') {
      server.starts.push(call.postDataJSON())
      if (server.startGate) await server.startGate.promise
      if (server.startFailures > 0) {
        server.startFailures -= 1; status = 503; body = { message: 'Generated temporary failure' }
      } else {
        const updated = executing(run, 'running', call.postDataJSON().dryRun === false ? 'analysis' : 'simulation')
        server.records = server.records.map(item => item.ticketKey === run.ticketKey ? updated : item)
        status = 202; body = { executionId: updated.execution!.executionId, ticketKey: run.ticketKey, state: 'running', kind: updated.execution!.kind, dryRun: updated.execution!.dryRun, run: updated }
      }
    } else if (run && parts[1] === 'cancel') {
      server.cancels.push(call.postDataJSON())
      if (server.cancelGate) await server.cancelGate.promise
      const updated = executing(run, 'cancelled', run.execution?.kind === 'analysis' ? 'analysis' : 'simulation')
      server.records = server.records.map(item => item.ticketKey === run.ticketKey ? updated : item)
      body = updated
    } else if (run && parts.length === 1) { server.detailRequests += 1; body = run }
    else if (path === '/api/repositories/browse') body = { configured: false, available: false, currentPath: '', parentPath: null, directories: [], truncated: false, message: '' }
    else if (path === '/api/agents/settings') body = { models: [], catalogMessage: 'Generated fixture' }
    else if (call.method() !== 'GET') { status = 400; body = { message: 'Unexpected mutation in simulation fixture' } }
    await route.fulfill({ status, contentType: 'application/json', body: JSON.stringify(body) })
  })
  return server
}

/**
 * Opens one fixture through the same list navigation used by the end user.
 * @param page Isolated page with API interception already installed.
 * @param ticket Visible generated run identity.
 * @returns Completion of the selected detail render.
 */
async function openRun(page: Page, ticket: string) {
  await page.goto('/')
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'Open run ' + ticket, exact: true }).click()
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  await expect(page.getByRole('heading', { name: ticket, exact: true })).toBeVisible()
}

test('simulation needs one explicit action and pending requests block duplicate starts and edits', async ({ page }) => {
  await page.clock.install()
  const run = savedRun('SIMULATION-ONE')
  const server = await mockServer(page, [run])
  const gate = deferred(); server.startGate = gate
  try {
    await openRun(page, run.sourceTicketId)
    await page.clock.fastForward(6000)
    expect(server.starts).toHaveLength(0)
    await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
    await page.getByRole('button', { name: 'Simulate run', exact: true }).evaluate(button => { button.click(); button.click() })
    await expect.poll(() => server.starts.length).toBe(1)
    await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeDisabled()
    await expect(page.getByRole('button', { name: 'Edit run', exact: true })).toBeDisabled()
    await expect(page.getByRole('button', { name: 'Delete run', exact: true })).toBeDisabled()
    expect(server.starts[0]).toEqual({ action: 'analyze', dryRun: true, confirmCodeChanges: false, expectedUpdatedAt: run.updatedAt, requestId: expect.any(String) })
    expect(server.starts[0].requestId).not.toBe('')
    gate.release()
    await expect(page.getByRole('heading', { name: 'Simulation running', exact: true })).toBeVisible()
    await page.clock.fastForward(6000)
    await expect.poll(() => server.detailRequests).toBeGreaterThan(1)
    expect(server.starts).toHaveLength(1)
    await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
  } finally { gate.release() }
})

test('an explicit retry retains the request identity after an ambiguous failed start', async ({ page }) => {
  const run = savedRun('SIMULATION-RETRY')
  const server = await mockServer(page, [run]); server.startFailures = 1
  await openRun(page, run.sourceTicketId)
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('Generated temporary failure')
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Simulation running', exact: true })).toBeVisible()
  expect(server.starts).toHaveLength(2)
  expect(server.starts[1]).toEqual(server.starts[0])
  expect(server.starts.every(body => body.dryRun === true && body.confirmCodeChanges === false)).toBe(true)
})

test('cancellation waits for the server and a late response cannot replace another selected run', async ({ page }) => {
  const first = executing(savedRun('SIMULATION-FIRST'), 'running')
  const second = savedRun('SIMULATION-SECOND')
  const server = await mockServer(page, [first, second])
  const gate = deferred(); server.cancelGate = gate
  try {
    await openRun(page, first.sourceTicketId)
    const cancellation = page.waitForResponse(response => response.url().endsWith('/cancel'))
    await page.getByRole('button', { name: 'Cancel simulation', exact: true }).click()
    await expect.poll(() => server.cancels.length).toBe(1)
    expect(server.cancels[0]).toEqual({ executionId: first.execution!.executionId })
    await expect(page.getByRole('heading', { name: 'Simulation running', exact: true })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Simulation cancelled', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Cancel simulation', exact: true })).toBeDisabled()
    await page.getByRole('button', { name: 'Back to run list', exact: true }).click()
    await page.getByRole('button', { name: 'Open run ' + second.sourceTicketId, exact: true }).click()
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    gate.release()
    await (await cancellation).finished()
    await expect(page.getByRole('heading', { name: second.sourceTicketId, exact: true })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Simulation cancelled', exact: true })).toHaveCount(0)
    await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeEnabled()
    expect(server.starts).toHaveLength(0)
  } finally { gate.release() }
})

test('older servers and missing run capabilities keep execution disabled with a visible readiness error', async ({ page }) => {
  const run = { ...savedRun('SIMULATION-OLD'), capabilities: undefined }
  const server = await mockServer(page, [run], false)
  await openRun(page, run.sourceTicketId)
  await expect(page.getByRole('alert')).toContainText('Runtime readiness could not be loaded: Runtime discovery unavailable')
  await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
  expect(server.starts).toHaveLength(0)
  expect(server.cancels).toHaveLength(0)
})


test('real analysis is explicit and shares its pending lock with simulation', async ({ page }) => {
  await page.clock.install()
  const run = savedRun('ANALYSIS-EXPLICIT')
  const server = await mockServer(page, [run]); const gate = deferred(); server.startGate = gate
  try {
    await openRun(page, run.sourceTicketId)
    await page.clock.fastForward(6000)
    expect(server.starts).toHaveLength(0)
    await page.getByRole('button', { name: 'Analyze run', exact: true }).evaluate(button => {
      button.click(); (document.querySelector('[aria-label="Simulate run"]') as HTMLButtonElement).click(); button.click()
    })
    await expect.poll(() => server.starts.length).toBe(1)
    expect(server.starts[0]).toEqual({ action: 'analyze', dryRun: false, confirmCodeChanges: false, expectedUpdatedAt: run.updatedAt, requestId: expect.any(String) })
    await expect(page.getByRole('button', { name: 'Analyze run', exact: true })).toBeDisabled()
    await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeDisabled()
    await expect(page.getByRole('button', { name: 'Edit run', exact: true })).toBeDisabled()
    await expect(page.getByRole('heading', { name: 'Analysis running', exact: true })).toHaveCount(0)
    gate.release()
    await expect(page.getByRole('heading', { name: 'Analysis running', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Cancel analysis', exact: true })).toBeEnabled()
    await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
    await page.clock.fastForward(6000)
    await expect.poll(() => server.detailRequests).toBeGreaterThan(1)
    expect(server.starts).toHaveLength(1)
  } finally { gate.release() }
})

test('ambiguous real-analysis retry survives reload without creating a new request identity', async ({ page }) => {
  const run = savedRun('ANALYSIS-RELOAD')
  const server = await mockServer(page, [run]); server.startFailures = 1
  await openRun(page, run.sourceTicketId)
  await page.getByRole('button', { name: 'Analyze run', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('Generated temporary failure')
  const first = server.starts[0]
  await openRun(page, run.sourceTicketId)
  expect(server.starts).toHaveLength(1)
  await page.getByRole('button', { name: 'Analyze run', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Analysis running', exact: true })).toBeVisible()
  expect(server.starts).toHaveLength(2)
  expect(server.starts[1]).toEqual(first)
})

test('switching from failed analysis to simulation uses a separate identity and never promotes the intent', async ({ page }) => {
  const run = savedRun('ANALYSIS-INTENT')
  const server = await mockServer(page, [run]); server.startFailures = 1
  await openRun(page, run.sourceTicketId)
  await page.getByRole('button', { name: 'Analyze run', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('Generated temporary failure')
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Simulation running', exact: true })).toBeVisible()
  expect(server.starts[0].dryRun).toBe(false); expect(server.starts[1].dryRun).toBe(true)
  expect(server.starts[1].requestId).not.toBe(server.starts[0].requestId)
})

test('an unresolved read-only policy disables real analysis while preserving simulation', async ({ page }) => {
  const run = savedRun('ANALYSIS-POLICY')
  const server = await mockServer(page, [run]); server.analysisAvailable = false
  await openRun(page, run.sourceTicketId)
  await expect(page.getByRole('button', { name: 'Analyze run', exact: true })).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeEnabled()
  await expect(page.getByText('Read-only policy probe failed', { exact: false }).first()).toBeVisible()
  expect(server.starts).toHaveLength(0)
})

test('late real-analysis cancellation cannot replace another run or duplicate its control panels', async ({ page }) => {
  const first = executing(savedRun('ANALYSIS-FIRST'), 'running', 'analysis')
  const second = savedRun('ANALYSIS-SECOND')
  const server = await mockServer(page, [first, second]); const gate = deferred(); server.cancelGate = gate
  try {
    await openRun(page, first.sourceTicketId)
    const cancellation = page.waitForResponse(response => response.url().endsWith('/cancel'))
    await page.getByRole('button', { name: 'Cancel analysis', exact: true }).click()
    await expect.poll(() => server.cancels.length).toBe(1)
    expect(server.cancels[0]).toEqual({ executionId: first.execution!.executionId })
    await expect(page.getByRole('heading', { name: 'Analysis running', exact: true })).toBeVisible()
    await expect(page.getByRole('heading', { name: 'Analysis cancelled', exact: true })).toHaveCount(0)
    await page.getByRole('button', { name: 'Back to run list', exact: true }).click()
    await page.getByRole('button', { name: 'Open run ' + second.sourceTicketId, exact: true }).click()
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    gate.release(); await (await cancellation).finished()
    await expect(page.getByRole('heading', { name: second.sourceTicketId, exact: true })).toBeVisible()
    await expect(page.getByRole('region', { name: 'Analysis controls', exact: true })).toHaveCount(1)
    await expect(page.getByRole('region', { name: 'Simulation controls', exact: true })).toHaveCount(1)
    await expect(page.getByRole('heading', { name: 'Analysis cancelled', exact: true })).toHaveCount(0)
    expect(server.starts).toHaveLength(0)
  } finally { gate.release() }
})

test('unavailable durable request storage blocks real-analysis submission', async ({ page }) => {
  await page.addInitScript(() => {
    const original = Storage.prototype.setItem
    Storage.prototype.setItem = function(key, value) {
      if (this === window.sessionStorage && key.startsWith('d9-flow:run-request:')) throw new Error('Generated storage failure')
      original.call(this, key, value)
    }
  })
  const run = savedRun('ANALYSIS-STORAGE'); const server = await mockServer(page, [run])
  await openRun(page, run.sourceTicketId)
  await page.getByRole('button', { name: 'Analyze run', exact: true }).click()
  await expect(page.getByRole('alert')).toBeVisible()
  expect(server.starts).toHaveLength(0)
})
