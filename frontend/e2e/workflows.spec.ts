import { test, expect } from '@playwright/test'
import type { Locator, Page } from '@playwright/test'

const api = '/api/agents/workflows'
const prefix = 'E2E ' + Date.now() + ' '
const created = new Set<string>()

/**
 * Drags a palette item through the browser's native drag-and-drop implementation.
 */
async function dropStep(page: Page, label: string, x: number, y: number) {
  await page.getByRole('button', { name: 'Add ' + label, exact: true }).dragTo(
    page.locator('.react-flow__pane'), { targetPosition: { x, y } },
  )
}

/**

 * Selects one node by its visible kind rather than depending on generated UUIDs.

 */
function node(page: Page, kind: string) {
  return page.locator('.react-flow__node').filter({ has: page.locator('[data-kind="' + kind + '"]') })
}

/**

 * Draws a real pointer connection between source and target handles.

 */
async function connect(page: Page, source: Locator, target: Locator) {
  const from = await source.locator('.react-flow__handle.source').boundingBox()
  const to = await target.locator('.react-flow__handle.target').boundingBox()
  if (!from || !to) throw new Error('Connection handles are not visible.')
  await page.mouse.move(from.x + from.width / 2, from.y + from.height / 2)
  await page.mouse.down()
  await page.mouse.move(to.x + to.width / 2, to.y + to.height / 2, { steps: 20 })
  await page.mouse.up()
}

test.afterEach(async ({ request }) => {
  const response = await request.get(api)
  for (const workflow of await response.json()) {
    if (workflow.name.startsWith(prefix) || created.has(workflow.id)) {
      await request.delete(api + '/' + encodeURIComponent(workflow.id))
    }
  }
})

test('Workflow Creator opens editable role and goal drafts and saves only on request', async ({ page, request }) => {
  const writes: string[] = []
  page.on('request', event => {
    if (event.method() !== 'GET' && new URL(event.url()).pathname.startsWith(api)) writes.push(event.method())
  })
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation', exact: true })
  const tools = nav.getByRole('button', { name: 'Tools', exact: true })
  const openCreator = page.getByRole('button', { name: 'Open workflow creator', exact: true })
  const creator = page.getByRole('region', { name: 'Workflow creator', exact: true })
  const openEditor = creator.getByRole('button', { name: 'Open in Workflow Editor', exact: true })
  const role = creator.getByRole('combobox', { name: 'Role', exact: true })
  const goal = creator.getByRole('textbox', { name: 'Workflow goal', exact: true })
  const name = page.getByRole('textbox', { name: 'Workflow name', exact: true })
  const back = page.getByRole('button', { name: 'Back to workflows', exact: true })

  await tools.click()
  await openCreator.click()
  await expect(openEditor).toBeDisabled()
  await role.selectOption({ label: 'BA / Business analyst' })
  await openEditor.click()
  await expect(name).toHaveValue('Requirements and specification')
  await expect(page.getByRole('status')).toHaveText('Unsaved changes')
  await expect(page.locator('.react-flow__node')).toHaveCount(3)
  await expect(page.locator('.react-flow__edge')).toHaveCount(2)
  await expect(node(page, 'agent').filter({ hasText: 'Draft specification' })).toHaveCount(1)
  await expect(node(page, 'review')).toContainText('Human review')
  await expect(page.getByRole('button', { name: 'Use in new run', exact: true })).toBeDisabled()
  expect(writes).toEqual([])

  page.once('dialog', dialog => dialog.dismiss())
  await back.click()
  await expect(name).toBeVisible()
  page.once('dialog', dialog => dialog.accept())
  await back.click()
  await expect(page.getByRole('heading', { name: 'Workflows', exact: true })).toBeVisible()
  expect(writes).toEqual([])

  await tools.click()
  await openCreator.click()
  await goal.fill('   ')
  await expect(openEditor).toBeDisabled()
  const generatedGoal = 'Prepare a display announcement for a fictional library event.'
  await goal.fill(generatedGoal)
  await openEditor.click()
  const workflowName = prefix + 'Library announcement'
  await name.fill(workflowName)
  const delivery = node(page, 'agent').filter({ hasText: 'Complete the task' })
  await delivery.press('Enter')
  const instructions = page.getByRole('textbox', { name: 'Instructions', exact: true })
  await expect(instructions).toHaveValue(new RegExp(generatedGoal))
  await expect(page.getByRole('combobox', { name: 'Assigned agent', exact: true })).toHaveValue('')
  await page.getByRole('textbox', { name: 'Step name', exact: true }).fill('Draft the display announcement')
  const editedInstructions = generatedGoal + ' Keep it under 100 words.'
  await instructions.fill(editedInstructions)
  expect(writes).toEqual([])
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
  expect(writes).toEqual(['POST'])

  const workflows: Array<{ id: string; name: string; steps: unknown[]; connections: unknown[] }> = await (await request.get(api)).json()
  const saved = workflows.find(workflow => workflow.name === workflowName)!
  created.add(saved.id)
  expect(saved.steps).toHaveLength(3)
  expect(saved.connections).toHaveLength(2)
  expect(saved.steps).toContainEqual(expect.objectContaining({ name: 'Draft the display announcement', instructions: editedInstructions }))
  await back.click()
  await page.getByRole('button', { name: workflowName, exact: true }).click()
  await expect(node(page, 'agent').filter({ hasText: 'Draft the display announcement' })).toHaveCount(1)
  await expect(page.locator('.react-flow__edge')).toHaveCount(2)
})

test('drag, join, edit, move, zoom, persist, reopen, and delete a workflow', async ({ page, request }) => {
  const errors: string[] = []
  page.on('pageerror', error => errors.push(error.message))
  await page.emulateMedia({ colorScheme: 'dark' })
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation', exact: true })
  await nav.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('system')
  await nav.getByRole('button', { name: 'Workflows', exact: true }).click()
  await page.getByRole('button', { name: 'Create workflow', exact: false }).first().click()
  await expect(page.locator('.react-flow__node')).toHaveCount(0)
  await expect(page.getByLabel('Step details')).toHaveCount(0)
  const paletteBox = await page.getByRole('complementary', { name: 'Step library' }).boundingBox()
  const helpBox = await page.locator('.canvas-help').boundingBox()
  expect(helpBox!.x).toBeGreaterThanOrEqual(paletteBox!.x + paletteBox!.width)
  await page.getByRole('textbox', { name: 'Workflow name', exact: true }).fill(prefix + 'BA workflow')
  await expect(page.getByRole('button', { name: 'Add Start', exact: true })).toHaveCount(0)
  await expect(page.getByRole('button', { name: 'Add Finish', exact: true })).toHaveCount(0)
  await dropStep(page, 'Jira ticket', 350, 130)
  await dropStep(page, 'Agent task', 670, 60)
  await dropStep(page, 'Custom step', 670, 340)
  await dropStep(page, 'Human review', 1000, 190)
  await expect(page.locator('.react-flow__node')).toHaveCount(4)

  await connect(page, node(page, 'jira'), node(page, 'agent'))
  await expect(node(page, 'jira').locator('.step-branches')).toHaveCount(0)
  await connect(page, node(page, 'jira'), node(page, 'custom'))
  await expect(node(page, 'jira')).toContainText('Splits into 2')
  await connect(page, node(page, 'agent'), node(page, 'review'))
  await expect(node(page, 'review').locator('.step-branches')).toHaveCount(0)
  await connect(page, node(page, 'custom'), node(page, 'review'))
  await expect(node(page, 'review')).toContainText('Waits for 2 steps')
  await expect(page.locator('.react-flow__edge')).toHaveCount(4)

  await node(page, 'agent').click()
  await page.getByLabel('Step name', { exact: true }).fill('Analyze requirements')
  await page.getByLabel('Instructions', { exact: true }).fill('Produce a specification and a presentation.')
  await page.getByLabel('Assigned agent', { exact: true }).selectOption('ba-analyst')

  const canvas = page.locator('.canvas .react-flow')
  const minimap = canvas.locator('.react-flow__minimap')
  const mask = minimap.locator('.react-flow__minimap-mask')
  const connector = canvas.locator('.react-flow__edge-path').first()
  await expect(canvas).toHaveClass(/\bdark\b/)
  await expect(canvas).toHaveCSS('background-color', 'rgb(11, 20, 28)')
  const darkMask = await mask.evaluate(element => getComputedStyle(element).fill)
  const pathBeforeTheme = await connector.getAttribute('d')
  await page.emulateMedia({ colorScheme: 'light' })
  await expect(canvas).toHaveClass(/\blight\b/)
  await expect(canvas).toHaveCSS('background-color', 'rgb(243, 248, 250)')
  await expect(minimap).toHaveCSS('background-color', 'rgb(243, 248, 250)')
  await expect(mask).not.toHaveCSS('fill', darkMask)
  await expect(connector).toHaveCSS('stroke', 'rgb(18, 98, 108)')
  await expect(canvas.locator('.react-flow__arrowhead polyline').first()).toHaveCSS('fill', 'rgb(18, 98, 108)')
  await expect(page.getByLabel('Step name', { exact: true })).toHaveValue('Analyze requirements')
  await expect(page.getByRole('textbox', { name: 'Instructions', exact: true })).toHaveValue('Produce a specification and a presentation.')
  await expect(page.getByRole('status')).toHaveText('Unsaved changes')
  await expect(connector).toHaveAttribute('d', pathBeforeTheme!)
  await page.emulateMedia({ colorScheme: 'dark' })
  await expect(canvas).toHaveClass(/\bdark\b/)
  await expect(page.getByLabel('Assigned agent', { exact: true })).toHaveValue('ba-analyst')
  console.log('D9_THEME_EDITOR system=dark-light-dark canvas=updated minimap=updated connector=updated draft=retained')

  const oldPath = await page.locator('.react-flow__edge-path').first().getAttribute('d')
  const card = await node(page, 'agent').boundingBox()
  if (!card) throw new Error('Agent node is not visible.')
  await page.mouse.move(card.x + 80, card.y + 20)
  await page.mouse.down()
  await page.mouse.move(card.x + 100, card.y + 100, { steps: 20 })
  await page.mouse.up()
  await expect(page.locator('.react-flow__edge-path').first()).not.toHaveAttribute('d', oldPath!)
  const oldViewport = await page.locator('.react-flow__viewport').getAttribute('style')
  await page.locator('.react-flow__controls-zoomin').click()
  await expect(page.locator('.react-flow__viewport')).not.toHaveAttribute('style', oldViewport!)

  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
  const catalog = await (await request.get(api)).json()
  const saved = catalog.find((workflow: { name: string }) => workflow.name === prefix + 'BA workflow')
  expect(saved.connections).toHaveLength(4)
  for (const link of saved.connections) expect(Object.keys(link).sort()).toEqual(['from', 'to'])
  expect(saved.steps.find((step: { type: string }) => step.type === 'agent')).toMatchObject({ agentId: 'ba-analyst', name: 'Analyze requirements' })
  created.add(saved.id)
  await page.reload()
  await page.getByRole('button', { name: prefix + 'BA workflow', exact: true }).click()
  await expect(page.locator('.react-flow__node')).toHaveCount(4)
  await expect(page.locator('.react-flow__edge')).toHaveCount(4)
  await expect(node(page, 'agent')).toContainText('Analyze requirements')
  await page.screenshot({ path: '../verification/workflow-editor.png' })
  await page.getByRole('button', { name: 'Back to workflows' }).click()
  page.once('dialog', dialog => dialog.accept())
  await page.getByRole('button', { name: 'Delete ' + prefix + 'BA workflow', exact: true }).click()
  await expect(page.getByRole('button', { name: prefix + 'BA workflow', exact: true })).toHaveCount(0)
  expect((await request.get(api + '/' + saved.id)).status()).toBe(404)
  expect(errors).toEqual([])
})

test('BA agent work, human review, splits, and joins are distinct in both themes', async ({ page, request }) => {
  const id = 'ba-review-' + Date.now()
  const name = prefix + 'BA requirements approval'
  const ba = { agentId: 'ba-analyst', agentRole: 'BA / Analyst' }
  const steps = [
    { id: 'analysis', type: 'agent', name: 'Analyze requirements', x: 320, y: 220, ...ba },
    { id: 'spec', type: 'agent', name: 'Review', x: 620, y: 64, ...ba },
    { id: 'report', type: 'custom', name: 'Write report', x: 620, y: 380, ...ba },
    { id: 'approval', type: 'review', name: 'Approve requirements', x: 920, y: 220 },
  ]
  const connections = [
    { from: 'analysis', to: 'spec' }, { from: 'analysis', to: 'report' },
    { from: 'spec', to: 'approval' }, { from: 'report', to: 'approval' },
  ]
  const response = await request.post(api, { data: { id, name, steps, connections } })
  expect(response.status()).toBe(200)
  created.add(id)

  await page.emulateMedia({ colorScheme: 'light' })
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation', exact: true })
  await nav.getByRole('button', { name: 'Settings', exact: true }).click()
  await page.getByRole('combobox', { name: 'Theme', exact: true }).selectOption('system')
  await nav.getByRole('button', { name: 'Workflows', exact: true }).click()
  await page.getByRole('button', { name, exact: true }).click()

  const canvas = page.locator('.canvas .react-flow')
  const split = page.getByTestId('rf__node-analysis')
  const agentReview = page.getByTestId('rf__node-spec')
  const humanReview = page.getByTestId('rf__node-approval')
  const inspector = page.getByRole('complementary', { name: 'Step details', exact: true })
  const highlighted = canvas.locator('.workflow-branch-edge')
  const outgoing = page.getByTestId('rf__edge-analysis:spec')
  const incoming = page.getByTestId('rf__edge-spec:approval')
  await expect(split).toContainText('Splits into 2')
  await expect(humanReview).toContainText('Waits for 2 steps')
  await expect(agentReview.locator('.step-kind')).toContainText('Agent task')
  await expect(agentReview.locator('.step-assignee')).toContainText('BA / Analyst')
  await expect(humanReview.locator('.step-kind')).toContainText('Human review')
  await expect(humanReview.locator('.step-assignee')).toHaveCount(0)

  await split.click()
  await expect(highlighted).toHaveCount(2)
  await expect(outgoing).toHaveClass(/workflow-branch-edge/)
  await expect(incoming).not.toHaveClass(/workflow-branch-edge/)
  await humanReview.press('Enter')
  await expect(inspector).toContainText('Pauses for a person to review')
  await expect(inspector.getByLabel('Assigned agent', { exact: true })).toHaveCount(0)
  await expect(highlighted).toHaveCount(2)
  await expect(incoming).toHaveClass(/workflow-branch-edge/)
  await expect(outgoing).not.toHaveClass(/workflow-branch-edge/)

  for (const [mode, blue, amber] of [
    ['light', 'rgb(18, 98, 108)', 'rgb(128, 81, 0)'],
    ['dark', 'rgb(122, 229, 223)', 'rgb(246, 200, 121)'],
  ] as const) {
    await page.emulateMedia({ colorScheme: mode })
    await expect(canvas).toHaveClass(new RegExp('\\b' + mode + '\\b'))
    await expect(agentReview.locator('.step-kind')).toHaveCSS('color', blue)
    await expect(humanReview.locator('.step-kind')).toHaveCSS('color', amber)
    await expect(inspector.locator('.step-kind')).toHaveCSS('color', amber)
    await expect(page.getByRole('button', { name: 'Add Human review', exact: true }).locator('.palette-title')).toHaveCSS('color', amber)
    await expect(incoming.locator('.react-flow__edge-path')).toHaveCSS('stroke-width', '3px')
    await expect(page.getByRole('status')).toHaveText('Saved')
  }
  expect((await (await request.get(api + '/' + id)).json()).connections).toEqual(connections)

  await incoming.press('Enter')
  await incoming.press('Delete')
  await expect(humanReview.locator('.step-branches')).toHaveCount(0)
  await expect(split).toContainText('Splits into 2')
  await outgoing.press('Enter')
  await outgoing.press('Delete')
  await expect(split.locator('.step-branches')).toHaveCount(0)
  await expect(highlighted).toHaveCount(0)
  await expect(page.getByRole('status')).toHaveText('Unsaved changes')
  console.log('D9_EDITOR_DESIGN themes=light,dark agentReview=agent-task humanReview=gate split=live join=live keyboard=highlighted viewOnly=saved')
})

test('duplicate name rejection retains the editable draft and node deletion removes links', async ({ page, request }) => {
  const id = 'duplicate-' + Date.now()
  created.add(id)
  await request.post(api, { data: {
    id, name: prefix + 'Duplicate', steps: [{ id: 's', type: 'start', name: 'Start', x: 0, y: 0 }], connections: [],
  } })
  await page.goto('/')
  await page.getByRole('button', { name: 'Create workflow', exact: false }).first().click()
  await page.getByRole('textbox', { name: 'Workflow name', exact: true }).fill(prefix + 'Duplicate')
  await dropStep(page, 'Jira ticket', 350, 160)
  await dropStep(page, 'Human review', 750, 160)
  await connect(page, node(page, 'jira'), node(page, 'review'))
  await expect(page.locator('.react-flow__edge')).toHaveCount(1)
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('alert')).toContainText('already exists')
  await expect(page.getByRole('textbox', { name: 'Workflow name', exact: true })).toHaveValue(prefix + 'Duplicate')
  await expect(page.locator('.react-flow__node')).toHaveCount(2)
  await node(page, 'review').click()
  await page.getByRole('button', { name: 'Remove step', exact: true }).click()
  await expect(page.locator('.react-flow__node')).toHaveCount(1)
  await expect(page.locator('.react-flow__edge')).toHaveCount(0)
  await page.getByRole('textbox', { name: 'Workflow name', exact: true }).fill(prefix + 'Recovered')
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
})

test('existing Start and Finish markers remain editable and keep their connections', async ({ page, request }) => {
  const id = 'legacy-markers-' + Date.now(), name = prefix + 'Existing markers'
  const steps = [{ id: 'start', type: 'start', name: 'Start', x: 300, y: 100 },
    { id: 'work', type: 'agent', name: 'Work', agentId: 'ba-analyst', x: 600, y: 100 },
    { id: 'finish', type: 'end', name: 'Finish', x: 900, y: 100 }]
  const connections = [{ from: 'start', to: 'work' }, { from: 'work', to: 'finish' }]
  expect((await request.post(api, { data: { id, name, steps, connections } })).ok()).toBeTruthy()
  created.add(id)
  await page.goto('/')
  await page.getByRole('button', { name, exact: true }).click()
  await expect(node(page, 'start')).toBeVisible()
  await expect(node(page, 'end')).toBeVisible()
  await node(page, 'start').click()
  await expect(page.getByRole('complementary', { name: 'Step details', exact: true })).toContainText('Optional marker from an existing workflow')
  await page.getByLabel('Step name', { exact: true }).fill('Existing start')
  await page.getByRole('button', { name: 'Save workflow', exact: true }).click()
  await expect(page.getByRole('status')).toHaveText('Saved')
  const saved = await (await request.get(api + '/' + id)).json()
  expect(saved.steps.map((step: { type: string }) => step.type)).toEqual(['start', 'agent', 'end'])
  expect(saved.connections).toEqual(connections)
})

test('role suggestions add an editable task without creating an agent', async ({ page }) => {
  const writes: string[] = []
  await page.route('**/api/agents/configurations', route => {
    if (route.request().method() !== 'GET') writes.push(route.request().method())
    return route.fulfill({ json: [] })
  })
  await page.goto('/')
  await page.getByRole('button', { name: /Create workflow/ }).first().click()
  const library = page.getByRole('complementary', { name: 'Step library' })
  await library.getByLabel('Suggested tasks by role').selectOption({ label: 'Marketer' })
  await expect(library.getByRole('button', { name: 'Add Jira ticket' })).toHaveCount(0)
  await expect(library.getByRole('button', { name: /Prepare a practice plan/ })).toHaveCount(0)
  await expect(library.getByRole('button', { name: /Review campaign results/ })).toBeVisible()
  await library.getByRole('button', { name: 'Show all steps' }).click()
  await expect(library.getByRole('button', { name: 'Add Jira ticket' })).toBeVisible()
  await expect(library.getByRole('button', { name: /Prepare a practice plan for Singer/ })).toHaveCount(1)
  await library.getByLabel('Suggested tasks by role').selectOption({ label: 'Marketer' })
  await library.getByRole('button', { name: /Plan a campaign/ }).click()
  await expect(page.getByLabel('Step name', { exact: true })).toHaveValue('Plan a campaign')
  await expect(page.getByRole('textbox', { name: 'Instructions', exact: true })).toHaveValue(/audience, objective/)
  await expect(page.getByLabel('Assigned agent', { exact: true })).toHaveValue('')
  await page.getByLabel('Step name', { exact: true }).fill('Plan a launch campaign')
  await expect(page.getByRole('status')).toHaveText('Unsaved changes')
  expect(writes).toEqual([])
})

test('suggested role cards support drag and drop', async ({ page }) => {
  await page.goto('/')
  await page.getByRole('button', { name: /Create workflow/ }).first().click()
  const library = page.getByRole('complementary', { name: 'Step library' })
  await library.getByLabel('Suggested tasks by role').selectOption({ label: 'Content creator' })
  await library.getByRole('button', { name: 'Add Draft content for Content creator' }).dragTo(page.locator('.react-flow__pane'), { targetPosition: { x: 450, y: 150 } })
  await expect(page.getByLabel('Step name', { exact: true })).toHaveValue('Draft content')
  await expect(page.getByRole('textbox', { name: 'Instructions', exact: true })).toHaveValue(/editorial review/)
})
