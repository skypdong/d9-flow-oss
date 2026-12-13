import { expect, test } from '@playwright/test'

test.skip(process.env.D9_TEST_WORKFLOW_REVIEW !== 'true', 'Requires an explicitly selected offline simulation preview')

test('custom workflow review continues the same offline attempt through two gates', async ({ page, request }) => {
  const id = 'review-e2e-' + Date.now()
  const workflows = '/api/agents/workflows'
  let runKey = ''
  try {
    const runtime = await (await request.get('/api/agents/runtime')).json()
    expect(runtime.workflowSimulationAvailable).toBe(true)
    const workflow = {
      id, name: 'Temporary review test ' + id,
      steps: [
        { id: 'draft', type: 'custom', name: 'Draft sample', x: 0, y: 0 },
        { id: 'review1', type: 'review', name: 'First review', x: 200, y: 0 },
        { id: 'revision', type: 'custom', name: 'Revise sample', x: 400, y: 0 },
        { id: 'review2', type: 'review', name: 'Second review', x: 600, y: 0 },
        { id: 'finish', type: 'end', name: 'Finish', x: 800, y: 0 },
      ],
      connections: [
        { from: 'draft', to: 'review1' }, { from: 'review1', to: 'revision' },
        { from: 'revision', to: 'review2' }, { from: 'review2', to: 'finish' },
      ],
    }
    expect((await request.post(workflows, { data: workflow })).status()).toBe(200)
    const created = await request.post('/api/agents/runs', { data: {
      source: 'Manual', ticket: id, ticketText: 'Temporary offline review test.', workflowId: id, maxConcurrentWorkers: 1,
    } })
    expect(created.status()).toBe(200)
    const saved = await created.json()
    runKey = saved.ticketKey
    const route = '/api/agents/runs/' + encodeURIComponent(runKey)
    await page.goto('/?view=details&run=' + encodeURIComponent(runKey))
    await page.getByRole('tab', { name: 'Commands', exact: true }).click()
    const startedResponse = page.waitForResponse(response => response.url().endsWith(route + '/start') && response.request().method() === 'POST')
    await page.getByRole('button', { name: 'Simulate run', exact: true }).click()
    const started = await (await startedResponse).json()
    expect(started.run.workflowSimulation.status).toBe('waiting-review')
    const executionId = started.executionId
    const checkpoint = started.run.workflowSimulation.updatedAt
    expect(started.run.actionNeeded).toBe('simulation-review')
    const initialSummaries = await (await request.get('/api/agents/runs')).json()
    expect(initialSummaries.find((item: { ticketKey: string }) => item.ticketKey === runKey)).toMatchObject({ actionNeeded: 'simulation-review', actionNeededId: checkpoint })
    await page.getByRole('button', { name: 'Back to run list' }).click()
    const runCard = page.getByRole('article').filter({ hasText: id })
    await expect(runCard).toContainText('Simulation review needed')
    await expect(page.getByRole('complementary', { name: 'Run notification' })).toContainText('Simulation review needed', { timeout: 12000 })
    await runCard.getByRole('button', { name: 'Open details' }).click()
    await page.getByRole('tab', { name: 'Overview', exact: true }).click()
    await expect(page.getByRole('region', { name: 'Saved run outcome' })).toContainText('Simulation paused for review')
    await page.getByRole('region', { name: 'Review input artifacts' }).getByRole('button', { name: 'Open Draft sample sample' }).click()
    await expect(page.getByRole('region', { name: 'File preview' })).toContainText('# SAMPLE · Draft sample')
    await page.getByRole('tab', { name: 'Overview', exact: true }).click()
    await page.getByRole('region', { name: 'Action needed' }).getByRole('button', { name: 'Review and decide' }).click()
    await expect(page.getByRole('article', { name: 'First review' })).toContainText('Awaiting human review')
    const stale = await request.post(route + '/workflow-review', { data: { executionId, stepId: 'review1', expectedUpdatedAt: 'stale' } })
    expect(stale.status()).toBe(409)
    const approvalResponse = page.waitForResponse(response => response.url().endsWith(route + '/workflow-review') && response.request().method() === 'POST')
    await page.getByRole('button', { name: 'Approve and continue simulation', exact: true }).click()
    const first = await (await approvalResponse).json()
    expect(first.workflowSimulation).toMatchObject({ executionId, status: 'waiting-review' })
    expect(first.actionNeeded).toBe('simulation-review')
    expect(first.actionNeededId).not.toBe(checkpoint)
    expect(first.workflowSimulation.steps[2].status).toBe('complete')
    expect(first.workflowSimulation.steps[3].status).toBe('waiting-review')
    await expect(page.getByRole('article', { name: 'Second review' })).toContainText('Awaiting human review')
    const duplicate = await request.post(route + '/workflow-review', { data: { executionId, stepId: 'review1', expectedUpdatedAt: checkpoint } })
    expect(duplicate.status()).toBe(200)
    expect((await duplicate.json()).workflowSimulation.steps[3].status).toBe('waiting-review')
    await page.reload()
    await page.getByRole('tab', { name: 'Steps & status', exact: true }).click()
    await expect(page.getByRole('article', { name: 'First review' })).toContainText('Simulation review approved.')
    await expect(page.getByRole('article', { name: 'Second review' })).toContainText('Awaiting human review')
    const completedResponse = page.waitForResponse(response => response.url().endsWith(route + '/workflow-review') && response.request().method() === 'POST')
    await page.getByRole('button', { name: 'Approve and continue simulation', exact: true }).click()
    const completed = await (await completedResponse).json()
    expect(completed.actionNeeded).toBeUndefined()
    expect(completed.workflowSimulation).toMatchObject({ executionId, status: 'complete' })
    expect(completed.workflowSimulation.steps[4].status).toBe('complete')
    expect(completed.workflowSimulation.approvals.map((approval: { stepId: string }) => approval.stepId)).toEqual(['review1', 'review2'])
    await expect(page.getByRole('button', { name: 'Approve and continue simulation' })).toHaveCount(0)
    await expect(page.getByRole('article', { name: 'Finish' })).toContainText('Completed')
    await page.reload()
    await page.getByRole('tab', { name: 'Steps & status', exact: true }).click()
    await expect(page.getByRole('article', { name: 'Finish' })).toContainText('Completed')
    await expect(page.getByRole('article', { name: 'Second review' })).toContainText('Simulation review approved.')
    const persisted = await (await request.get(route)).json()
    expect(persisted.workflowSimulation.status).toBe('complete')
    expect(persisted.workflowSimulation.approvals).toHaveLength(2)
  } finally {
    if (runKey) expect((await request.delete('/api/agents/runs/' + encodeURIComponent(runKey))).ok()).toBeTruthy()
    expect((await request.delete(workflows + '/' + encodeURIComponent(id))).ok()).toBeTruthy()
  }
})
