import { expect, test } from '@playwright/test'

test('analysis input points to the saved context instead of pretending to resume an agent', async ({ page, request }) => {
  const workflowId = 'input-review-' + Date.now()
  const workflowRoute = '/api/agents/workflows/' + workflowId
  expect((await request.post('/api/agents/workflows', { data: { id: workflowId, name: 'Synthetic input workflow', steps: [{ id: 'task', type: 'custom', name: 'Task' }], connections: [] } })).ok()).toBeTruthy()
  const created = await request.post('/api/agents/runs', { data: {
    source: 'Manual', ticket: workflowId, ticketText: 'Synthetic request for clarification.',
    workflowId, maxConcurrentWorkers: 1,
  } })
  expect(created.ok()).toBeTruthy()
  const run = await created.json()
  const route = '/api/agents/runs/' + encodeURIComponent(run.ticketKey)
  try {
    await page.route('**' + route, async intercepted => {
      if (intercepted.request().method() !== 'GET') return intercepted.continue()
      const response = await intercepted.fetch()
      const detail = await response.json()
      await intercepted.fulfill({ response, json: { ...detail, actionNeeded: 'analysis-input', outputsStale: false,
        execution: { executionId: 'synthetic-input', kind: 'analysis', dryRun: false, state: 'completed', startedAt: '', endedAt: null, exitCode: 0, diagnostic: '', analysisOutcome: 'needs-user-input' } } })
    })
    await page.goto('/?view=details&run=' + encodeURIComponent(run.ticketKey))
    const panel = page.getByRole('region', { name: 'Action needed' })
    await expect(panel).toContainText('start a new analysis attempt')
    await expect(panel).toContainText('does not resume the previous agent')
    await expect(panel).toContainText('questions file is not available')
    await panel.getByRole('button', { name: 'Edit run context' }).click()
    await expect(page.getByLabel('Ticket details', { exact: true })).toHaveValue('Synthetic request for clarification.')
  } finally {
    expect((await request.delete(route)).ok()).toBeTruthy()
    expect((await request.delete(workflowRoute)).ok()).toBeTruthy()
  }
})
