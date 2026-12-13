import { expect, test } from '@playwright/test'
import { suggestedRoles } from '../src/features/tools/creator-presets'
import { draftForRole } from '../src/features/tools/role-templates'

test('role suggestions are consistent across agent and workflow creators', async ({ page }) => {
  await page.goto('/')
  const tools = page.getByRole('button', { name: 'Tools', exact: true })
  await tools.click()
  await page.getByRole('button', { name: 'Open agent creator' }).click()
  const agent = page.getByRole('region', { name: 'Agent creator' })
  const choice = agent.getByRole('combobox', { name: 'Role or goal' })
  const roles = await choice.locator('optgroup:not([label="Goals"]):not([label="Development and QA templates"]) option').allTextContents()
  for (const label of ['Development lead', 'QA lead', 'Engineering manager', 'Technical architect', 'Lawyer', 'Doctor', 'Singer', 'Content creator', 'Marketer']) expect(roles).toContain(label)
  await choice.selectOption({ label: 'Development lead' })
  await agent.getByRole('button', { name: 'Open in Agents' }).click()
  await expect(page.getByLabel('Agent name', { exact: true })).toHaveValue('Development lead')
  await expect(page.getByLabel('Scope', { exact: true })).toHaveValue(/coordinate dependencies/)
  await expect(page.getByRole('button', { name: 'Save agent' })).toBeVisible()

  await page.reload()
  await tools.click()
  await page.getByRole('button', { name: 'Open workflow creator' }).click()
  const workflow = page.getByRole('region', { name: 'Workflow creator' })
  const workflowRole = workflow.getByRole('combobox', { name: 'Role', exact: true })
  expect(await workflowRole.locator('optgroup option').allTextContents()).toEqual(roles)
  await workflowRole.selectOption({ label: 'Singer' })
  await workflow.getByRole('button', { name: 'Open in Workflow Editor' }).click()
  await expect(page.getByLabel('Workflow name')).toHaveValue('Singer workflow')
  await expect(page.locator('.react-flow__node')).toHaveCount(3)
})

test('a suggested role can be saved and assigned to a workflow', async ({ page, request }) => {
  test.skip(process.env.D9_TEST_ROLE_LIVE !== 'true', 'Requires an explicitly selected local preview for a temporary agent')
  const name = 'Temporary development lead ' + Date.now()
  let agentId = ''
  try {
    await page.goto('/')
    await page.getByRole('button', { name: 'Tools', exact: true }).click()
    await page.getByRole('button', { name: 'Open agent creator' }).click()
    await page.getByRole('combobox', { name: 'Role or goal' }).selectOption({ label: 'Development lead' })
    await page.getByRole('button', { name: 'Open in Agents' }).click()
    await page.getByLabel('Agent name', { exact: true }).fill(name)
    const saving = page.waitForResponse(response => response.url().endsWith('/api/agents/configurations') && response.request().method() === 'POST')
    await page.getByRole('button', { name: 'Save agent' }).click()
    const response = await saving
    expect(response.ok()).toBeTruthy()
    const saved = await response.json()
    agentId = saved.agent.id
    expect(saved.agent.scope).toContain('coordinate dependencies')
    await page.getByRole('button', { name: 'Workflows', exact: true }).click()
    await page.getByRole('button', { name: /Create workflow/ }).click()
    await page.getByRole('button', { name: 'Add Agent task' }).click()
    const assignment = page.getByRole('combobox', { name: 'Assigned agent' })
    await expect(assignment.locator('option', { hasText: name })).toHaveCount(1)
    await assignment.selectOption(agentId)
    await expect(assignment).toHaveValue(agentId)
  } finally {
    if (agentId) expect((await request.delete('/api/agents/catalog/' + encodeURIComponent(agentId))).ok()).toBeTruthy()
  }
})

test('suggestions open in Agents and can be created and assigned inside the workflow editor', async ({ page, request }) => {
  test.skip(process.env.D9_TEST_ROLE_LIVE !== 'true', 'Requires an explicitly selected local preview for temporary records')
  const existing = await (await request.get('/api/agents/configurations')).json()
  const usedNames = new Set(existing.map((item: { agent: { name: string } }) => item.agent.name.trim().toLocaleLowerCase()))
  const role = suggestedRoles.find(item => !usedNames.has(draftForRole(item.id)!.name.toLocaleLowerCase()))
  test.skip(!role, 'Every suggested role already has a saved agent')
  let workflowId = ''
  let createdAgentId = ''
  try {
    await page.goto('/')
    await page.getByRole('button', { name: 'Agents', exact: true }).click()
    const suggestions = page.getByRole('region', { name: 'Suggested roles' })
    await suggestions.getByLabel('Suggested role').selectOption(role!.id)
    await suggestions.getByRole('button', { name: 'Create from role' }).click()
    await expect(page.getByLabel('Agent name', { exact: true })).toHaveValue(draftForRole(role!.id)!.name)
    await expect(page.getByRole('status').filter({ hasText: 'Unsaved changes' })).toBeVisible()
    page.once('dialog', dialog => dialog.accept())
    await page.getByRole('button', { name: 'Workflows', exact: true }).click()
    await page.getByRole('button', { name: /Create workflow/ }).click()
    await page.getByRole('textbox', { name: 'Workflow name' }).fill('Temporary direct role ' + Date.now())
    await page.getByRole('button', { name: 'Add Agent task' }).click()
    const inspector = page.getByRole('complementary', { name: 'Step details' })
    await inspector.getByLabel('Suggested role').selectOption(role!.id)
    const responsePromise = page.waitForResponse(response => response.url().endsWith('/api/agents/configurations') && response.request().method() === 'POST')
    await inspector.getByRole('button', { name: 'Create and assign agent' }).click()
    const response = await responsePromise
    expect(response.ok()).toBeTruthy()
    createdAgentId = (await response.json()).agent.id
    await expect(inspector.getByLabel('Assigned agent')).toHaveValue(createdAgentId)
    await inspector.getByLabel('Suggested role').selectOption(role!.id)
    await expect(inspector).toContainText('An agent with this name already exists')
    await expect(inspector.getByRole('button', { name: 'Create and assign agent' })).toHaveCount(0)
    const savedResponse = page.waitForResponse(response => response.url().endsWith('/api/agents/workflows') && response.request().method() === 'POST')
    await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
    const workflowResponse = await savedResponse
    expect(workflowResponse.ok()).toBeTruthy()
    const saved = await workflowResponse.json()
    workflowId = saved.id
    expect(saved.steps[0].agentId).toBe(createdAgentId)
  } finally {
    if (workflowId) expect((await request.delete('/api/agents/workflows/' + encodeURIComponent(workflowId))).ok()).toBeTruthy()
    if (createdAgentId) expect((await request.delete('/api/agents/catalog/' + encodeURIComponent(createdAgentId))).ok()).toBeTruthy()
  }
})
