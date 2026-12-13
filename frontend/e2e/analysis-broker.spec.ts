import { test, expect } from '@playwright/test'
import type { APIRequestContext, Page } from '@playwright/test'
import type { RunDetail, SimulationStartResponse } from '../src/lib/runs'

const explicitOrigin = process.env.D9_ANALYSIS_FIXTURE_TEST_URL
const brokerOrigin = 'http://127.0.0.1:5196'
const runRoute = '/api/agents/runs'
const prefix = 'ANALYSISFIXTURE' + Date.now()
const createdRuns = new Set<string>()
const deadlineMs = 90000
const sampleText = 'SAMPLE: No requirements analysis, model call, repository inspection, or code change occurred.'

if (explicitOrigin && explicitOrigin !== brokerOrigin) throw new Error('Broker acceptance is restricted to the explicit isolated origin http://127.0.0.1:5196.')
test.skip(!explicitOrigin, 'Set D9_ANALYSIS_FIXTURE_TEST_URL to the isolated broker fixture origin explicitly.')
test.describe.configure({ mode: 'serial' })
test.use({ baseURL: brokerOrigin })

/**
 * Reads only the explicitly isolated fixture app, never the default application origin.
 * @param request Browser-owned unauthenticated public API client.
 * @param key Generated fixture identity returned by this test's create operation.
 * @returns Current authoritative run detail.
 */
async function detail(request: APIRequestContext, key: string): Promise<RunDetail> {
  const response = await request.get(brokerOrigin + runRoute + '/' + encodeURIComponent(key))
  expect(response.ok()).toBeTruthy()
  return response.json()
}

/**
 * Creates a Manual simulation intake through the existing UI without choosing a repository.
 * @param page Browser connected only to the isolated fixture app.
 * @param suffix Unique fixture label for this scenario.
 * @returns The app's saved run identity; saving itself must not create an attempt.
 */
async function createRun(page: Page, suffix: string): Promise<RunDetail> {
  await page.goto(brokerOrigin)
  await page.getByRole('button', { name: 'Runs', exact: true }).click()
  await page.getByRole('button', { name: 'New run', exact: true }).click()
  await page.getByLabel('Source', { exact: true }).selectOption('Manual')
  await page.getByLabel('Flow', { exact: true }).selectOption('AnalyzeOnly')
  await page.getByLabel('Ticket', { exact: true }).fill(prefix + '-' + suffix)
  await page.getByLabel('Ticket details', { exact: true }).fill('Generated offline broker transport fixture. Do not inspect a repository or call a model.')
  const pending = page.waitForResponse(response => response.url() === brokerOrigin + runRoute && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Create run', exact: true }).click()
  const response = await pending
  expect(response.ok()).toBeTruthy()
  const run: RunDetail = await response.json()
  createdRuns.add(run.ticketKey)
  expect(run.execution).toBeNull()
  await page.getByRole('tab', { name: 'Commands', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Analyze run', exact: true })).toBeDisabled()
  await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
  return run
}

/**
 * Starts the single fixed simulation through one explicit user action and records its public intent.
 * @param page Browser already displaying this scenario's saved intake.
 * @param run Saved intake whose update token must remain exact.
 * @returns The same server-created simulation identity used for all later assertions.
 */
async function simulate(page: Page, run: RunDetail): Promise<SimulationStartResponse> {
  const pending = page.waitForResponse(response => response.url().endsWith('/' + run.ticketKey + '/start') && response.request().method() === 'POST')
  await expect(page.getByRole('button', { name: 'Simulate run', exact: true })).toBeEnabled({ timeout: deadlineMs })
  await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
  const response = await pending
  expect(response.status()).toBe(202)
  expect(response.request().postDataJSON()).toEqual({ action: 'analyze', dryRun: true, confirmCodeChanges: false, expectedUpdatedAt: run.updatedAt, requestId: expect.any(String) })
  const accepted: SimulationStartResponse = await response.json()
  expect(accepted.run.execution).toMatchObject({ executionId: accepted.executionId, executor: 'docker-broker', kind: 'simulation', dryRun: true })
  return accepted
}

/**
 * Accepts only the isolated v2 fixture app and short generated role settings.
 */
test.beforeAll(async ({ request }) => {
  const runtime = await (await request.get(brokerOrigin + '/api/agents/runtime')).json()
  expect(runtime.broker.profileVersion).toBe(2)
  expect(runtime.analysisAvailable).toBe(false)
  expect(runtime.liveExecutionAvailable).toBe(false)
  expect(runtime.implementationAvailable).toBe(false)
  const agents = await (await request.get(brokerOrigin + '/api/agents/configurations')).json()
  for (const role of ['orchestrator', 'ba-analyst']) {
    const configuration = agents.find((value: { agent: { id: string } }) => value.agent.id === role)
    expect(configuration, 'Use the fresh model-free fixture stack prepared by Test-AnalysisBroker.ps1').toBeTruthy()
    expect(configuration.agent.context.length).toBeLessThan(500)
  }
})

test.afterEach(async ({ request }) => {
  for (const key of createdRuns) {
    const run = await detail(request, key)
    if (run.execution && ['starting', 'running', 'cancelling'].includes(run.execution.state)) {
      const stopped = await request.post(brokerOrigin + runRoute + '/' + key + '/cancel', { data: { executionId: run.execution.executionId } })
      expect(stopped.ok()).toBeTruthy()
    }
    await expect.poll(async () => (await detail(request, key)).isActive, { timeout: deadlineMs }).toBe(false)
    const response = await request.delete(brokerOrigin + runRoute + '/' + key)
    expect(response.ok()).toBeTruthy()
  }
  createdRuns.clear()
})

test('Model-free analysis fixture produces reviewable SAMPLE artifacts and cannot authorize implementation', async ({ page, request }) => {
  test.setTimeout(180000)
  const starts: unknown[] = []
  page.on('request', call => { if (call.method() === 'POST' && call.url().endsWith('/start')) starts.push(call.postDataJSON()) })
  const saved = await createRun(page, 'SAMPLE')
  expect(starts).toHaveLength(0)
  const accepted = await simulate(page, saved)
  await expect.poll(async () => (await detail(request, saved.ticketKey)).execution?.state, { timeout: deadlineMs }).toBe('running')
  await expect(page.getByRole('region', { name: 'Execution status', exact: true })).toContainText('Docker worker via host broker')
  await expect.poll(async () => (await detail(request, saved.ticketKey)).execution?.state, { timeout: deadlineMs }).toBe('completed')
  await expect(page.getByRole('heading', { name: 'Simulation completed', exact: true })).toBeVisible({ timeout: deadlineMs })
  const complete = await detail(request, saved.ticketKey)
  expect(complete.execution).toMatchObject({ executionId: accepted.executionId, executor: 'docker-broker', kind: 'simulation', dryRun: true, state: 'completed', cleanupPending: false })
  expect(complete.isActive).toBe(false)
  expect(complete.capabilities?.canStart).toBe(false)
  await page.getByRole('tab', { name: 'Artifacts', exact: true }).click()
  for (const document of ['requirements.md', 'specification.md']) {
    await page.getByRole('button', { name: 'Open ' + document, exact: true }).click()
    await expect(page.getByRole('region', { name: 'File preview', exact: true })).toContainText(sampleText)
  }
  const capture = page.waitForResponse(response => response.url().endsWith('/' + saved.ticketKey + '/revisions') && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Create review revision', exact: true }).click()
  expect((await capture).ok()).toBeTruthy()
  const captured = await detail(request, saved.ticketKey)
  const revision = captured.reviewRevisions?.find(value => value.executionId === accepted.executionId)
  expect(revision).toMatchObject({ kind: 'simulation', dryRun: true, approved: false })
  await page.getByRole('button', { name: 'Open review revision ' + revision!.revisionId, exact: true }).click()
  const review = page.getByRole('region', { name: 'Selected review revision', exact: true })
  await expect(review).toHaveAttribute('data-revision-id', revision!.revisionId)
  await expect(review.getByText('SAMPLE', { exact: true }).first()).toBeVisible()
  await expect(page.getByRole('button', { name: 'Approve artifacts', exact: true })).toBeDisabled()
  const denied = await request.post(brokerOrigin + runRoute + '/' + saved.ticketKey + '/approve', { data: {
    expectedExecutionId: accepted.executionId, expectedUpdatedAt: captured.updatedAt, expectedReviewVersion: captured.reviewVersion,
    requestId: crypto.randomUUID(), revisionId: revision!.revisionId, contentHash: revision!.contentHash,
  } })
  expect(denied.status()).toBe(409)
  const unchanged = await detail(request, saved.ticketKey)
  expect(unchanged.reviewRevisions?.find(value => value.revisionId === revision!.revisionId)?.approved).toBe(false)
  expect(starts).toHaveLength(1)
})

test('running Docker simulation stays locked until broker-confirmed cancellation cleanup', async ({ page, request }) => {
  test.setTimeout(180000)
  const saved = await createRun(page, 'CANCEL')
  const accepted = await simulate(page, saved)
  await expect.poll(async () => (await detail(request, saved.ticketKey)).execution?.state, { timeout: deadlineMs }).toBe('running')
  await expect(page.getByRole('button', { name: 'Cancel simulation', exact: true })).toBeEnabled({ timeout: deadlineMs })
  const pending = page.waitForResponse(response => response.url().endsWith('/' + saved.ticketKey + '/cancel') && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Cancel simulation', exact: true }).click()
  const response = await pending
  expect(response.ok()).toBeTruthy()
  expect(response.request().postDataJSON()).toEqual({ executionId: accepted.executionId })
  const cancelling: RunDetail = await response.json()
  expect(cancelling.execution).toMatchObject({ executionId: accepted.executionId, state: 'cancelling', cleanupPending: true })
  expect(cancelling.capabilities).toMatchObject({ canEdit: false, canDelete: false, canSimulate: false })
  await expect.poll(async () => (await detail(request, saved.ticketKey)).execution?.state, { timeout: deadlineMs }).toBe('cancelled')
  const cancelled = await detail(request, saved.ticketKey)
  expect(cancelled.execution).toMatchObject({ executionId: accepted.executionId, state: 'cancelled', cleanupPending: false })
  expect(cancelled.capabilities).toMatchObject({ canEdit: true, canDelete: true })
  await expect(page.getByRole('heading', { name: 'Simulation cancelled', exact: true })).toBeVisible({ timeout: deadlineMs })
  await expect(page.getByRole('button', { name: 'Start run', exact: true })).toBeDisabled()
})
