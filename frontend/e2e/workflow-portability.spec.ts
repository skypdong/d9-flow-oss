import { expect, test } from '@playwright/test'
import { readFile } from 'node:fs/promises'

test('export and review a workflow, explicitly map references, then save a new copy', async ({ page, request }) => {
  const source = { id: 'portable-test', name: 'Portable source', steps: [
    { id: 'review', type: 'agent', name: 'Review task', instructions: 'Inspect the changes', agentId: 'ba-analyst', agentRole: 'BA / Analyst', skillIds: ['builtin-test-cases'], x: 100, y: 100 },
    { id: 'approval', type: 'review', name: 'Approval', instructions: '', agentId: '', agentRole: '', x: 400, y: 100 },
  ], connections: [{ from: 'review', to: 'approval' }] }
  expect((await request.post('/api/agents/workflows', { data: source })).ok()).toBeTruthy()
  await page.goto('/')
  const [download] = await Promise.all([page.waitForEvent('download'), page.getByRole('button', { name: 'Export Portable source as JSON' }).click()])
  const file = await readFile((await download.path())!)
  const exported = JSON.parse(file.toString('utf8'))
  expect(exported.data).not.toHaveProperty('id')
  await page.getByRole('button', { name: 'Import workflow' }).click()
  const importer = page.getByRole('region', { name: 'Import workflow' })
  await importer.locator('input[type=file]').setInputFiles({ name: 'workflow.json', mimeType: 'application/json', buffer: file })
  await importer.getByRole('button', { name: 'Review import' }).click()
  const preview = importer.getByRole('region', { name: 'Workflow import preview' })
  await expect(preview).toContainText('Inspect the changes')
  await expect(preview).toContainText('Review task (review) → Approval (approval)')
  await expect(preview).toContainText('already exists')
  await expect(preview.getByRole('button', { name: 'Use as draft' })).toBeDisabled()
  await preview.getByRole('combobox', { name: /Agent from file/ }).selectOption('ba-analyst')
  await expect(preview.getByRole('button', { name: 'Use as draft' })).toBeDisabled()
  await preview.getByRole('combobox', { name: /Skill from file/ }).selectOption('builtin-test-cases')
  const before = await (await request.get('/api/agents/workflows')).json()
  expect(before.some((item: { name: string }) => item.name === 'Portable copy')).toBeFalsy()
  await preview.getByRole('button', { name: 'Use as draft' }).click()
  await page.getByLabel('Workflow name').fill('Portable copy')
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status').filter({ hasText: 'Saved' })).toBeVisible()
  const list = await (await request.get('/api/agents/workflows')).json()
  expect(list).toHaveLength(before.length + 1)
  const copy = list.find((item: { name: string }) => item.name === 'Portable copy')
  expect(copy.id).not.toBe(source.id)
  expect(copy.steps[0]).toMatchObject({ name: 'Review task', agentId: 'ba-analyst', skillIds: ['builtin-test-cases'] })
  expect(copy.connections).toEqual([{ from: copy.steps[0].id, to: copy.steps[1].id }])
})

test('workflow preview remains usable on a narrow screen', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 780 })
  await page.goto('/')
  await page.getByRole('button', { name: 'Import workflow' }).click()
  const input = page.getByRole('region', { name: 'Import workflow' })
  await input.getByLabel('Paste workflow JSON').fill(JSON.stringify({ format: 'd9-flow-workflow', version: 1, data: { name: 'Small screen', steps: [{ id: 'step', type: 'review', name: 'Review', instructions: 'A long instruction '.repeat(20), x: 0, y: 0, agent: null, skills: [] }], connections: [] } }))
  await input.getByRole('button', { name: 'Review import' }).click()
  await expect(input.getByRole('button', { name: 'Use as draft' })).toBeEnabled()
  expect(await page.evaluate(() => document.documentElement.scrollWidth <= window.innerWidth)).toBeTruthy()
})
