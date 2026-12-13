import { writeFile } from 'node:fs/promises'
import { expect, test } from '@playwright/test'
import { dashboardFrame, dashboardTitle, dashboardUrl } from './fixtures/jira-report'

test.skip(true, 'Report creator is no longer exposed in d9 Flow; retained for the separate reporting app.')

test('Report Creator opens Excel chart and hides sample PR Feedback', async ({ page }) => {
  const sampleRequests: string[] = []
  page.on('request', request => {
    const path = new URL(request.url()).pathname
    if (path.startsWith('/api/reports/pr-feedback')) sampleRequests.push(path)
  })
  await page.goto('/')
  const nav = page.getByRole('navigation', { name: 'Main navigation', exact: true })
  await nav.getByRole('button', { name: 'Tools', exact: true }).click()
  await expect(page.getByText(/PR feedback/i)).toHaveCount(0)
  await page.getByRole('button', { name: 'Open report creator', exact: true }).click()
  const tool = page.getByRole('region', { name: 'Report creator', exact: true })
  await expect(tool.getByRole('heading', { name: 'Excel chart', exact: true })).toBeVisible()
  await expect(tool.getByLabel('Excel workbooks', { exact: true })).toBeVisible()
  const types = tool.getByRole('tablist', { name: 'Report type', exact: true })
  await expect(types.getByRole('tab', { name: 'Excel chart', exact: true })).toHaveAttribute('aria-selected', 'true')
  await expect(types.getByRole('tab', { name: 'Jira Reports', exact: true })).toBeVisible()
  await expect(tool.getByText(/PR feedback/i)).toHaveCount(0)
  expect(sampleRequests).toEqual([])
})

test('Report Creator verifies a Jira dashboard, captures one tab frame, and exports only the chart crop', async ({ page }, testInfo) => {
  const traffic: string[] = []
  let connected = false
  let appOrigin = ''
  await page.route('**/api/reports/jira/**', async route => {
    const url = new URL(route.request().url())
    traffic.push(url.pathname)
    if (url.pathname.endsWith('/oauth/start')) {
      await route.fulfill({ json: { authorizationUrl: 'https://auth.atlassian.com/authorize?fixture=1' } })
    } else if (url.pathname.endsWith('/connection')) {
      await route.fulfill({ json: { connected } })
    } else if (url.pathname.endsWith('/dashboard')) {
      const { url: source } = route.request().postDataJSON()
      if (source !== dashboardUrl) {
        await route.fulfill({ status: 403, json: { message: 'This Atlassian account cannot read Jira dashboards on that site.' } })
      } else {
        await route.fulfill({ json: { reportTitle: dashboardTitle, sourceUrl: dashboardUrl } })
      }
    } else {
      await route.abort()
    }
  })
  await page.route('https://auth.atlassian.com/authorize?fixture=1', async route => {
    connected = true
    await route.fulfill({ status: 302, headers: { location: appOrigin + '/?jiraConnection=ready' } })
  })
  await page.addInitScript(({ width, height, region }) => {
    let attempts = 0
    let stops = 0
    Object.defineProperty(window, 'jiraFixtureStops', { get: () => stops })
    Object.defineProperty(navigator.mediaDevices, 'getDisplayMedia', { configurable: true, value: async (options: DisplayMediaStreamOptions) => {
      if (options.audio !== false) throw new Error('Expected a video-only capture')
      attempts++
      if (attempts === 1) throw new DOMException('Fixture picker cancelled', 'NotAllowedError')
      const canvas = document.createElement('canvas')
      canvas.width = width
      canvas.height = height
      const paint = canvas.getContext('2d')!
      /**
       * Draws a generated dashboard with unrelated pixels around the chart.
       */
      function draw() {
        paint.fillStyle = '#b42838'
        paint.fillRect(0, 0, width, height)
        paint.fillStyle = '#f4f7fb'
        paint.fillRect(region.x, region.y, region.width, region.height)
        paint.fillStyle = '#172b4d'
        paint.font = '22px system-ui'
        paint.fillText('Work items by status', region.x + 20, region.y + 38)
        paint.fillStyle = '#2360a9'
        paint.fillRect(region.x + 147, region.y + 72, 190, 23)
      }
      draw()
      const stream = canvas.captureStream(30)
      const track = stream.getVideoTracks()[0]
      Object.defineProperty(track, 'getSettings', {
        value: () => ({ displaySurface: attempts === 2 ? 'monitor' : 'browser' }),
      })
      const nativeStop = track.stop.bind(track)
      Object.defineProperty(track, 'stop', { value: () => { stops++; nativeStop() } })
      setTimeout(draw, 100)
      return stream
    } })
  }, { width: dashboardFrame.width, height: dashboardFrame.height, region: dashboardFrame.region })

  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/')
  appOrigin = new URL(page.url()).origin
  await page.getByRole('navigation', { name: 'Main navigation', exact: true })
    .getByRole('button', { name: 'Tools', exact: true }).click()
  await page.getByRole('button', { name: 'Open report creator', exact: true }).click()

  const excel = page.getByRole('tab', { name: 'Excel chart', exact: true })
  const jira = page.getByRole('tab', { name: 'Jira Reports', exact: true })
  await excel.focus()
  await excel.press('ArrowRight')
  await expect(jira).toBeFocused()
  await expect(jira).toHaveAttribute('aria-selected', 'true')

  const tool = page.getByRole('tabpanel', { name: 'Jira Reports', exact: true })
  const link = tool.getByRole('textbox', { name: 'Jira dashboard or project Reports link', exact: true })
  const check = tool.getByRole('button', { name: 'Check report link', exact: true })
  const capture = tool.getByRole('button', { name: 'Capture chart', exact: true })
  const exportExcel = tool.getByRole('button', { name: 'Export Excel', exact: true })
  const alert = tool.getByRole('alert')

  await link.fill(dashboardUrl)
  await expect(check).toBeDisabled()
  await expect(tool.getByRole('button', { name: 'Use sample connection' })).toHaveCount(0)
  await tool.getByRole('button', { name: 'Connect Atlassian', exact: true }).click()
  await expect(tool.getByText('Atlassian MCP connected for read-only Jira access.', { exact: true })).toBeVisible()
  await expect(page).toHaveURL(appOrigin + '/')

  await link.fill('https://other.atlassian.net/jira/dashboards/43')
  await check.click()
  await expect(alert).toContainText('cannot read Jira dashboards on that site')
  await expect(capture).toHaveCount(0)
  await link.fill(dashboardUrl)
  await check.click()
  await expect(tool.getByRole('link', { name: 'Open checked link' })).toHaveAttribute('href', dashboardUrl)

  await capture.click()
  await expect(alert).toContainText('Tab sharing was cancelled or blocked.')
  await capture.click()
  await expect(alert).toContainText('choose the Jira browser tab')
  await capture.click()
  await expect(tool.getByRole('img', { name: 'Captured Jira tab' })).toBeVisible()
  const confirm = tool.getByRole('button', { name: 'Confirm chart crop', exact: true })
  await expect(confirm).toBeDisabled()
  const { x, y, width, height } = dashboardFrame.region
  for (const [label, value] of [['Left', x], ['Top', y], ['Width', width], ['Height', height]] as const) {
    await tool.getByRole('spinbutton', { name: label + ' (pixels)', exact: true }).fill(String(value))
  }
  await confirm.click()
  await expect(tool.getByRole('img', { name: 'Captured Jira tab' })).toHaveCount(0)
  const image = tool.getByRole('img', { name: 'Jira chart capture', exact: true })
  await expect(image).toHaveJSProperty('naturalWidth', width)
  await expect(image).toHaveJSProperty('naturalHeight', height)
  expect(await page.evaluate(() => Reflect.get(window, 'jiraFixtureStops'))).toBe(2)

  const preview = await image.evaluate(async (element: HTMLImageElement) =>
    Array.from(new Uint8Array(await (await fetch(element.src)).arrayBuffer())))
  await writeFile(testInfo.outputPath('jira-chart-preview.png'), Buffer.from(preview))
  const waiting = page.waitForEvent('download')
  await exportExcel.click()
  const workbook = await waiting
  expect(workbook.suggestedFilename()).toBe('jira-report.xlsx')
  await workbook.saveAs(testInfo.outputPath('jira-report.xlsx'))
  expect(traffic.filter(path => path.endsWith('/oauth/start'))).toHaveLength(1)
  expect(traffic.filter(path => path.endsWith('/dashboard'))).toHaveLength(2)
})

test('Report Creator checks a Jira dashboard through the Windows Codex helper without OAuth', async ({ page }) => {
  const sessionId = 'a'.repeat(64)
  const outsideUrl = 'https://other.atlassian.net/jira/dashboards/43'
  const projectUrl = new URL('/jira/software/c/projects/QA2/reports', dashboardUrl).href
  const projectTitle = 'Generated QA Reports'
  const helperCalls: string[] = []
  const directCalls: string[] = []
  let helperAvailable = false
  await page.route('**/api/reports/jira/**', async route => {
    const path = new URL(route.request().url()).pathname
    if (path.endsWith('/connection')) {
      await route.fulfill({ json: { connected: false } })
    } else {
      directCalls.push(path)
      await route.abort()
    }
  })
  await page.route('http://127.0.0.1:5199/jira/**', async route => {
    const request = route.request()
    const action = new URL(request.url()).pathname.split('/').pop()
    const headers = {
      'access-control-allow-origin': new URL(page.url()).origin,
      'access-control-allow-methods': 'POST',
      'access-control-allow-headers': 'Content-Type',
    }
    if (!helperAvailable) { await route.abort('connectionrefused'); return }
    if (request.method() === 'OPTIONS') { await route.fulfill({ status: 204, headers }); return }
    expect(request.method()).toBe('POST')
    expect(request.headers().cookie).toBeUndefined()
    helperCalls.push(action!)
    if (action === 'connect') {
      expect(request.postDataJSON()).toEqual({})
      await route.fulfill({ headers, json: { sessionId, siteCount: 1 } })
    } else if (action === 'dashboard') {
      const { sessionId: id, url } = request.postDataJSON()
      expect(id).toBe(sessionId)
      if (url === outsideUrl) {
        await route.fulfill({ headers, status: 403, json: { message: 'Your Codex Atlassian connection cannot access this Jira site.' } })
      } else if (url === projectUrl) {
        await route.fulfill({ headers, json: { reportTitle: projectTitle, sourceUrl: projectUrl } })
      } else {
        expect(url).toBe(dashboardUrl)
        await route.fulfill({ headers, json: { reportTitle: dashboardTitle, sourceUrl: dashboardUrl } })
      }
    } else {
      expect(action).toBe('disconnect')
      expect(request.postDataJSON()).toEqual({ sessionId })
      await route.fulfill({ headers, json: { connected: false } })
    }
  })

  await page.setViewportSize({ width: 375, height: 812 })
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Main navigation', exact: true })
    .getByRole('button', { name: 'Tools', exact: true }).click()
  await page.getByRole('button', { name: 'Open report creator', exact: true }).click()
  await page.getByRole('tab', { name: 'Jira Reports', exact: true }).click()

  const tool = page.getByRole('tabpanel', { name: 'Jira Reports', exact: true })
  const choose = tool.getByRole('button', { name: 'Use Codex connection', exact: true })
  const check = tool.getByRole('button', { name: 'Check report link', exact: true })
  const capture = tool.getByRole('button', { name: 'Capture chart', exact: true })
  const link = tool.getByRole('textbox', { name: 'Jira dashboard or project Reports link', exact: true })
  await choose.click()
  await expect(tool.getByRole('alert')).toContainText('Start-JiraHelper.cmd')
  await expect(check).toBeDisabled()

  helperAvailable = true
  await choose.click()
  await expect(tool.getByRole('status')).toHaveText('Codex connected for read-only Jira access · 1 site')
  await expect(check).toBeDisabled()
  await link.fill(outsideUrl)
  await check.click()
  await expect(tool.getByRole('alert')).toContainText('cannot access this Jira site')
  await expect(capture).toHaveCount(0)
  await link.fill(dashboardUrl)
  await check.click()
  await expect(tool.getByRole('heading', { name: dashboardTitle })).toBeVisible()
  await expect(tool.getByRole('link', { name: 'Open checked link' })).toHaveAttribute('href', dashboardUrl)
  await expect(capture).toBeEnabled()

  await link.fill(projectUrl)
  await expect(capture).toHaveCount(0)
  await check.click()
  await expect(tool.getByRole('heading', { name: projectTitle })).toBeVisible()
  await expect(tool.getByRole('link', { name: 'Open checked link' })).toHaveAttribute('href', projectUrl)
  await expect(capture).toBeEnabled()

  await tool.getByRole('button', { name: 'Disconnect Codex', exact: true }).click()
  await expect(choose).toBeVisible()
  await expect(tool.getByRole('button', { name: 'Connect Atlassian', exact: true })).toBeVisible()
  await expect(capture).toHaveCount(0)
  await expect(check).toBeDisabled()
  expect(helperCalls).toEqual(['connect', 'dashboard', 'dashboard', 'dashboard', 'disconnect'])
  expect(directCalls).toEqual([])
})
