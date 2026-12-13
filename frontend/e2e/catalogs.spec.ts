import { test, expect } from '@playwright/test'
import type { AgentConfiguration } from '../src/lib/catalogs'
import type { Workflow } from '../src/features/workflows/graph'

const prefix = 'Catalog E2E ' + Date.now() + ' '
const configs = '/api/agents/configurations'
const workflows = '/api/agents/workflows'
const repositories = '/api/repositories'
const createdRepositories = new Set<string>()

test.afterEach(async ({ request }) => {
  for (const workflow of await (await request.get(workflows)).json()) {
    if (workflow.name.startsWith(prefix)) await request.delete(workflows + '/' + workflow.id)
  }
  for (const item of await (await request.get(configs)).json()) {
    if (item.agent.name.startsWith(prefix)) await request.delete('/api/agents/catalog/' + item.agent.id)
  }
  for (const id of createdRepositories) await request.delete(repositories + '/' + id)
  createdRepositories.clear()
})

test('agent editor saves instructions and execution settings together and protects workflow references', async ({ page, request }) => {
  const name = prefix + 'Analyst'
  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Edit BA / Analyst', exact: true })).toBeVisible()
  await page.getByRole('button', { name: 'Create agent', exact: true }).click()
  await page.getByLabel('Agent name', { exact: true }).fill(name)
  await page.getByLabel('Context', { exact: true }).fill('Analyze supplied requirements.')
  await page.getByLabel('Scope', { exact: true }).fill('Specifications only.')
  await page.getByLabel('Must do', { exact: true }).fill('Check acceptance criteria.')
  await page.getByLabel('Must not do', { exact: true }).fill('Commit or push.')
  await page.getByLabel('Allowed file or folder prefixes', { exact: true }).fill('src/feature\ntests/feature')
  await page.getByLabel('Model', { exact: true }).selectOption('gpt-6-luna')
  await page.getByLabel('Reasoning effort', { exact: true }).selectOption('high')
  await page.getByRole('button', { name: 'Save agent', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
  let saved = (await (await request.get(configs)).json()).find((item: { agent: { name: string } }) => item.agent.name === name)
  const identity = saved.agent.id
  expect(saved).toMatchObject({ model: 'gpt-6-luna', reasoningEffort: 'high', agent: { context: 'Analyze supplied requirements.', allowedPaths: ['src/feature', 'tests/feature'] } })

  await page.getByLabel('Agent name', { exact: true }).fill(name + ' renamed')
  await page.getByRole('button', { name: 'Save agent', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
  saved = (await (await request.get(configs)).json()).find((item: { agent: { id: string } }) => item.agent.id === identity)
  expect(saved.agent.name).toBe(name + ' renamed')

  await page.getByRole('button', { name: 'Workflows', exact: true }).click()
  await page.getByRole('button', { name: 'Create workflow', exact: false }).first().click()
  await page.getByRole('textbox', { name: 'Workflow name', exact: true }).fill(prefix + 'Assignment')
  await page.getByRole('button', { name: 'Add Agent task', exact: true }).click()
  await page.getByLabel('Assigned agent', { exact: true }).selectOption(identity)
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
  await page.getByRole('button', { name: 'Back to workflows' }).click()
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Delete ' + name + ' renamed', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('Reassign this agent')
  await expect(page.getByRole('button', { name: 'Edit ' + name + ' renamed', exact: true })).toBeVisible()

  await page.getByRole('button', { name: 'Workflows', exact: true }).click()
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Delete ' + prefix + 'Assignment', exact: true }).click()
  await expect(page.getByRole('button', { name: prefix + 'Assignment', exact: true })).toHaveCount(0)
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Delete ' + name + ' renamed', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Edit ' + name + ' renamed', exact: true })).toHaveCount(0)
})

test('Agent Creator opens editable role and goal drafts with the standard defaults', async ({ page, request }) => {
  const before: AgentConfiguration[] = await (await request.get(configs)).json()
  const name = prefix + 'Tool-generated test planner'
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation' })
  await nav.getByRole('button', { name: 'Tools', exact: true }).click()
  await page.getByRole('button', { name: 'Open agent creator', exact: true }).click()
  const creator = page.getByRole('region', { name: 'Agent creator', exact: true })
  const choice = creator.getByRole('combobox', { name: 'Role or goal', exact: true })
  const open = creator.getByRole('button', { name: 'Open in Agents', exact: true })
  await expect(open).toBeDisabled()
  await choice.selectOption({ label: 'BA / Business analyst' })
  await creator.getByRole('textbox', { name: 'Team or project context (optional)', exact: true })
    .fill('Generated team term: validation memo.')
  await open.click()
  await expect(page.getByRole('heading', { name: 'New agent', exact: true })).toBeVisible()
  await expect(page.getByLabel('Agent name', { exact: true })).toHaveValue('Requirements analyst')
  await expect(page.getByLabel('Context', { exact: true })).toHaveValue(/Generated team term/)
  await expect(page.getByLabel('Scope', { exact: true })).toHaveValue(/Requirements analysis/)
  await expect(page.getByLabel('Must do', { exact: true })).toHaveValue(/ask the product owner/)
  await expect(page.getByLabel('Must not do', { exact: true })).toHaveValue(/Invent requirements/)
  expect(await (await request.get(configs)).json()).toEqual(before)

  page.once('dialog', dialog => dialog.dismiss())
  await nav.getByRole('button', { name: 'Tools', exact: true }).click()
  await expect(page.getByRole('heading', { name: 'New agent', exact: true })).toBeVisible()
  page.once('dialog', dialog => dialog.accept())
  await nav.getByRole('button', { name: 'Tools', exact: true }).click()
  await page.getByRole('button', { name: 'Open agent creator', exact: true }).click()
  await choice.selectOption({ label: 'Test a feature' })
  await open.click()
  await expect(page.getByLabel('Agent name', { exact: true })).toHaveValue('Feature test planner')
  await expect(page.getByLabel('Must do', { exact: true })).toHaveValue(/Specify expected results/)
  await expect(page.getByLabel('Model', { exact: true })).toHaveValue('')
  await expect(page.getByLabel('Reasoning effort', { exact: true })).toBeDisabled()
  await expect(page.getByLabel('Reasoning effort', { exact: true })).toHaveValue('')
  expect(await (await request.get(configs)).json()).toEqual(before)

  await page.getByLabel('Agent name', { exact: true }).fill(name)
  await page.getByLabel('Scope', { exact: true }).fill('Generated test scenarios for report export.')
  const response = page.waitForResponse(response => response.url().endsWith(configs) && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Save agent', exact: true }).click()
  const savedResponse = await response
  expect(savedResponse.ok()).toBeTruthy()
  const saved: AgentConfiguration = await savedResponse.json()
  expect(saved).toMatchObject({
    model: '', reasoningEffort: '', agent: { name, scope: 'Generated test scenarios for report export.', isBuiltIn: false, allowedPaths: [] },
  })
  await expect(page.getByRole('button', { name: 'Edit ' + name, exact: true })).toBeVisible()
})

test('duplicating an agent saves an independent configuration that can be assigned to a workflow', async ({ page, request }) => {
  const runtime = await request.get('/api/agents/runtime')
  expect(runtime.ok()).toBeTruthy()
  expect(await runtime.json()).toMatchObject({ analysisAvailable: false, liveExecutionAvailable: false, implementationAvailable: false })

  const name = prefix + 'BA source'
  const originalResponse = await request.post(configs, { data: {
    agent: {
      id: crypto.randomUUID(), name, description: 'Generated BA profile', context: 'Read generated requirements.',
      scope: 'Requirements review.', mustDo: 'Check every criterion.', mustNotDo: 'Edit source files.',
      allowedPaths: ['docs/requirements', 'docs/reviews'], isBuiltIn: false,
    },
    model: 'gpt-6-luna', reasoningEffort: 'high',
  } })
  expect(originalResponse.ok()).toBeTruthy()
  const original: AgentConfiguration = await originalResponse.json()
  const originalWorkflowResponse = await request.post(workflows, { data: {
    id: crypto.randomUUID(), name: prefix + 'Original assignment',
    steps: [{ id: 'review', type: 'agent', name: 'Review requirements', instructions: '',
      agentId: original.agent.id, agentRole: name, x: 16, y: 32 }],
    connections: [],
  } })
  expect(originalWorkflowResponse.ok()).toBeTruthy()
  const originalWorkflow: Workflow = await originalWorkflowResponse.json()

  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Duplicate ' + name, exact: true }).click()
  await expect(page.getByRole('heading', { name: 'Duplicate agent', exact: true })).toBeVisible()
  await expect(page.getByLabel('Agent name', { exact: true })).toHaveValue(name + ' copy')
  await expect(page.getByLabel('Description', { exact: true })).toHaveValue(original.agent.description)
  await expect(page.getByLabel('Context', { exact: true })).toHaveValue(original.agent.context)
  await expect(page.getByLabel('Scope', { exact: true })).toHaveValue(original.agent.scope)
  await expect(page.getByLabel('Must do', { exact: true })).toHaveValue(original.agent.mustDo)
  await expect(page.getByLabel('Must not do', { exact: true })).toHaveValue(original.agent.mustNotDo)
  await expect(page.getByLabel('Allowed file or folder prefixes', { exact: true })).toHaveValue(original.agent.allowedPaths.join('\n'))
  await expect(page.getByLabel('Model', { exact: true })).toHaveValue(original.model)
  await expect(page.getByLabel('Reasoning effort', { exact: true })).toHaveValue(original.reasoningEffort)

  const beforeSave: AgentConfiguration[] = await (await request.get(configs)).json()
  expect(beforeSave.some(item => item.agent.name === name + ' copy')).toBe(false)
  const copyContext = 'Review the second team’s generated requirements.'
  await page.getByLabel('Context', { exact: true }).fill(copyContext)
  const savedResponse = page.waitForResponse(response => response.url().endsWith(configs) && response.request().method() === 'POST')
  await page.getByRole('button', { name: 'Save agent', exact: true }).click()
  const response = await savedResponse
  expect(response.ok()).toBeTruthy()
  const copy: AgentConfiguration = await response.json()
  await expect(page.getByRole('status')).toHaveText('Saved')
  expect(copy.agent.id).not.toBe(original.agent.id)
  expect(copy).toEqual({ ...original, agent: {
    ...original.agent, id: copy.agent.id, name: name + ' copy', context: copyContext, isBuiltIn: false,
  } })

  await page.getByRole('button', { name: 'Workflows', exact: true }).click()
  await page.getByRole('button', { name: 'Create workflow', exact: false }).first().click()
  await page.getByRole('textbox', { name: 'Workflow name', exact: true }).fill(prefix + 'Copy assignment')
  await page.getByRole('button', { name: 'Add Agent task', exact: true }).click()
  await page.getByLabel('Assigned agent', { exact: true }).selectOption(copy.agent.id)
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')

  const savedWorkflows: Workflow[] = await (await request.get(workflows)).json()
  expect(savedWorkflows.find(item => item.name === prefix + 'Copy assignment')?.steps).toEqual([
    expect.objectContaining({ agentId: copy.agent.id, agentRole: copy.agent.name }),
  ])
  expect(savedWorkflows.find(item => item.id === originalWorkflow.id)).toEqual(originalWorkflow)
  const agentsAfter: AgentConfiguration[] = await (await request.get(configs)).json()
  expect(agentsAfter.find(item => item.agent.id === original.agent.id)).toEqual(original)
  expect(agentsAfter.find(item => item.agent.id === copy.agent.id)).toEqual(copy)
})

test('duplicate agent names retain the draft and default model clears effort overrides', async ({ page, request }) => {
  const name = prefix + 'Duplicate'
  await request.post(configs, { data: { agent: { id: 'agent-' + Date.now(), name }, model: '', reasoningEffort: '' } })
  await page.goto('/')
  await page.getByRole('button', { name: 'Agents', exact: true }).click()
  await page.getByRole('button', { name: 'Create agent', exact: true }).click()
  await page.getByLabel('Agent name', { exact: true }).fill(name)
  await page.getByLabel('Context', { exact: true }).fill('Retain this edited context.')
  await page.getByLabel('Model', { exact: true }).selectOption('gpt-6.1-sol')
  await page.getByLabel('Reasoning effort', { exact: true }).selectOption('high')
  await page.getByLabel('Model', { exact: true }).selectOption('')
  await expect(page.getByLabel('Reasoning effort', { exact: true })).toBeDisabled()
  await expect(page.getByLabel('Reasoning effort', { exact: true })).toHaveValue('')
  await page.getByRole('button', { name: 'Save agent', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('unique agent name')
  await expect(page.getByLabel('Context', { exact: true })).toHaveValue('Retain this edited context.')
  await page.getByLabel('Agent name', { exact: true }).fill(name + ' recovered')
  await page.getByRole('button', { name: 'Save agent', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
})

test('repository catalog respects sharing configuration and persists metadata selection', async ({ page, request }) => {
  await page.goto('/')
  await page.getByRole('button', { name: 'Repositories', exact: true }).click()
  const location = await (await request.post(repositories + '/browse', { data: {} })).json()
  if (!location.available) {
    await page.getByRole('button', { name: 'Add repository', exact: true }).click()
    await expect(page.getByRole('button', { name: 'Choose Windows folder in browser', exact: true })).toBeVisible()
    await expect(page.getByRole('button', { name: 'Save repository', exact: true })).toBeDisabled()
    return
  }
  const directory = location.directories.find((entry: { name: string }) => entry.name === 'fixture-project-a')
  expect(directory).toBeTruthy()
  await page.getByRole('button', { name: 'Add repository', exact: true }).click()
  await page.getByRole('button', { name: 'Open folder fixture-project-a', exact: true }).click()
  await page.getByRole('button', { name: 'Use this folder', exact: true }).click()
  await page.getByRole('button', { name: 'Save repository', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Select fixture-project-a', exact: true })).toBeVisible()
  const saved = (await (await request.get(repositories)).json()).find((item: { path: string }) => item.path === directory.path)
  createdRepositories.add(saved.id)
  await page.getByRole('button', { name: 'Select fixture-project-a', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Select fixture-project-a', exact: true })).toBeDisabled()
  await page.reload()
  await page.getByRole('button', { name: 'Repositories', exact: true }).click()
  expect((await (await request.get(repositories)).json()).find((item: { id: string }) => item.id === saved.id).selected).toBe(true)
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Remove fixture-project-a', exact: true }).click()
  await expect(page.getByRole('button', { name: 'Remove fixture-project-a', exact: true })).toHaveCount(0)
  const after = await (await request.post(repositories + '/browse', { data: {} })).json()
  expect(after.directories.some((entry: { name: string }) => entry.name === 'fixture-project-a')).toBe(true)
})
