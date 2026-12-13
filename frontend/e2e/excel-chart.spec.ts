import { readFile } from 'node:fs/promises'
import { crc32, inflateRawSync } from 'node:zlib'
import { fileURLToPath } from 'node:url'
import { expect, test } from '@playwright/test'
import type { Locator, Page } from '@playwright/test'

test.skip(true, 'Report creator is no longer exposed in d9 Flow; retained for the separate reporting app.')

const workbook = fileURLToPath(new URL('./fixtures/workbook-chart-sample.xlsx', import.meta.url))
const more = fileURLToPath(new URL('./fixtures/workbook-chart-more.xlsx', import.meta.url))
const template = fileURLToPath(new URL('./fixtures/report-template.xlsx', import.meta.url))
const periodTwo = fileURLToPath(new URL('./fixtures/report-period-two.xlsx', import.meta.url))
const missingDashboard = fileURLToPath(new URL('./fixtures/report-template-missing-dashboard.xlsx', import.meta.url))

/**
 * Opens the Excel report from the shared Report Creator entry point.
 */
async function openExcelChart(page: Page): Promise<Locator> {
  await page.goto('/')
  await page.getByRole('navigation', { name: 'Main navigation', exact: true })
    .getByRole('button', { name: 'Tools', exact: true }).click()
  await page.getByRole('button', { name: 'Open report creator', exact: true }).click()
  return page.getByRole('region', { name: 'Excel chart', exact: true })
}

test('Excel chart selects columns, previews count and sum, exports, and restores its recipe', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 812 })
  await page.addInitScript(() => localStorage.setItem('d9.excel-chart-recipe.v1',
    JSON.stringify({ sheetName: 'Work items', groupColumn: 'Team', calculation: 'count' })))
  const mutations: string[] = []
  page.on('request', request => {
    if (request.method() !== 'GET' && new URL(request.url()).pathname.startsWith('/api/')) mutations.push(request.method())
  })
  const tool = await openExcelChart(page)
  const selectFile = tool.getByLabel('Excel workbooks', { exact: true })
  await selectFile.setInputFiles({ name: 'broken.xlsx', mimeType: 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet',
    buffer: Buffer.from('This is not an Excel file.') })
  await expect(tool.getByRole('alert')).toContainText('supported Excel workbook')
  await selectFile.setInputFiles(workbook)

  const sheet = tool.getByRole('combobox', { name: 'Worksheet', exact: true })
  const group = tool.getByRole('combobox', { name: 'Group by column', exact: true })
  const calculation = tool.getByRole('combobox', { name: 'Calculation', exact: true })
  const value = tool.getByRole('combobox', { name: 'Value column', exact: true })
  const preview = tool.getByRole('button', { name: 'Preview chart', exact: true })
  const chart = tool.getByRole('region', { name: 'Chart preview', exact: true })
  await expect(sheet.locator('option')).toHaveCount(2)
  await tool.getByText('Preview source rows', { exact: true }).click()
  await expect(tool.getByRole('table', { name: 'Source rows', exact: true })).toBeVisible()
  await expect(preview).toBeDisabled()

  await group.selectOption({ label: 'Team (A)' })
  await preview.click()
  await expect(chart.getByRole('heading', { name: 'Count rows by Team', exact: true })).toBeVisible()
  await expect(chart.getByRole('listitem').filter({ hasText: 'Platform' })).toHaveText('Platform2')
  await expect(chart.getByRole('listitem').filter({ hasText: 'Design' })).toHaveText('Design3')
  await expect(chart.getByText('7 rows included · 1 skipped', { exact: true })).toBeVisible()
  await expect(chart.getByText('<Sample & QA>', { exact: true })).toBeVisible()

  await calculation.selectOption('sum')
  await expect(chart).toHaveCount(0)
  await value.selectOption({ label: 'Hours (B)' })
  await preview.click()
  await expect(chart.getByRole('heading', { name: 'Sum Hours by Team', exact: true })).toBeVisible()
  for (const [label, total] of [['Platform', '6'], ['Design', '-2'], ['Ops', '0']]) {
    await expect(chart.getByRole('listitem').filter({ hasText: label })).toHaveText(label + total)
  }
  await expect(chart.getByText('5 rows included · 3 skipped', { exact: true })).toBeVisible()

  const started = page.waitForEvent('download')
  await tool.getByRole('button', { name: 'Export HTML', exact: true }).click()
  const download = await started
  expect(download.suggestedFilename()).toBe('excel-chart.html')
  const html = await readFile((await download.path())!, 'utf8')
  expect(html).toContain('Sum Hours by Team')
  expect(html).toContain('workbook-chart-sample.xlsx · Work items')
  expect(html).toContain('class="number">-2</td>')
  expect(html).toContain('5 rows included · 3 skipped')
  await expect(tool.getByRole('combobox', { name: 'Saved recipe', exact: true })).toHaveValue('Excel chart')
  await tool.getByRole('textbox', { name: 'Recipe name', exact: true }).fill('Hours by team')
  await tool.getByRole('button', { name: 'Save recipe', exact: true }).click()
  await expect(tool.getByText('Recipe saved in this browser.', { exact: true })).toBeVisible()

  await openExcelChart(page)
  const apply = tool.getByRole('button', { name: 'Apply saved recipe', exact: true })
  await expect(apply).toBeDisabled()
  const savedRecipe = tool.getByRole('combobox', { name: 'Saved recipe', exact: true })
  await expect(savedRecipe.locator('option')).toHaveText(['Excel chart', 'Hours by team'])
  await savedRecipe.selectOption('Hours by team')
  await selectFile.setInputFiles(workbook)
  await sheet.selectOption({ label: 'Other sheet' })
  await expect(group.locator('option')).toHaveCount(3)
  await apply.click()
  await expect(sheet.locator('option:checked')).toHaveText('Work items')
  await expect(group).toHaveValue('A')
  await expect(calculation).toHaveValue('sum')
  await expect(value).toHaveValue('B')
  await preview.click()
  await expect(chart.getByRole('listitem').filter({ hasText: 'Design' })).toHaveText('Design-2')
  expect(mutations).toEqual([])
  expect(await page.evaluate(() => document.querySelector('main')!.scrollWidth)).toBe(
    await page.evaluate(() => document.querySelector('main')!.clientWidth))
})

/**
 * Opens the downloaded ZIP independently of the app reader and checks each part's checksum.
 */
async function readExportParts(path: string) {
  const buffer = await readFile(path)
  const parts: Record<string, string> = {}
  let offset = 0
  while (buffer.readUInt32LE(offset) === 0x04034b50) {
    const method = buffer.readUInt16LE(offset + 8)
    const storedCrc = buffer.readUInt32LE(offset + 14)
    const size = buffer.readUInt32LE(offset + 18)
    const expanded = buffer.readUInt32LE(offset + 22)
    const nameSize = buffer.readUInt16LE(offset + 26)
    const extraSize = buffer.readUInt16LE(offset + 28)
    const name = buffer.toString('utf8', offset + 30, offset + 30 + nameSize)
    const start = offset + 30 + nameSize + extraSize
    expect([0, 8]).toContain(method)
    const compressed = buffer.subarray(start, start + size)
    const bytes = method === 0 ? compressed : inflateRawSync(compressed)
    expect(bytes.length).toBe(expanded)
    expect(crc32(bytes)).toBe(storedCrc)
    parts[name] = bytes.toString('utf8')
    offset = start + size
  }
  expect(buffer.readUInt32LE(offset)).toBe(0x02014b50)
  return parts
}

test('Excel chart combines workbooks by matching headers and exports the combined results', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 375, height: 812 })
  const tool = await openExcelChart(page)
  await tool.getByLabel('Excel workbooks', { exact: true }).setInputFiles([workbook, more])
  const preview = tool.getByRole('button', { name: 'Preview chart', exact: true })
  const group = tool.getByRole('combobox', { name: 'Group by column', exact: true })
  const calculation = tool.getByRole('combobox', { name: 'Calculation', exact: true })
  const value = tool.getByRole('combobox', { name: 'Value column', exact: true })
  const chart = tool.getByRole('region', { name: 'Chart preview', exact: true })
  const secondSheet = tool.getByRole('combobox', { name: 'Worksheet for workbook-chart-more.xlsx', exact: true })
  await expect(tool.getByText('13 rows from 2 workbooks', { exact: true })).toBeVisible()

  await group.selectOption({ label: 'Team (A)' })
  await preview.click()
  await expect(chart.getByText('12 rows included · 1 skipped', { exact: true })).toBeVisible()
  await expect(chart.getByRole('listitem').filter({ hasText: 'Design' })).toHaveText('Design5')
  await expect(chart.getByRole('listitem').filter({ hasText: 'Platform' })).toHaveText('Platform3')
  await expect(chart.getByRole('listitem').filter({ hasText: 'Ops' })).toHaveText('Ops2')
  await expect(chart.getByRole('listitem').filter({ hasText: 'Support' })).toHaveText('Support1')

  await secondSheet.selectOption({ label: 'Different headers' })
  await expect(tool.getByRole('alert')).toContainText('workbook-chart-more.xlsx · Different headers has different column headers. Missing Hours, extra Points.')
  await expect(chart).toHaveCount(0)
  await expect(preview).toHaveCount(0)
  await expect(tool.getByRole('button', { name: 'Export HTML', exact: true })).toHaveCount(0)
  await secondSheet.selectOption({ label: 'More work items' })
  await expect(tool.getByRole('alert')).toHaveCount(0)
  await group.selectOption({ label: 'Team (A)' })
  await calculation.selectOption('sum')
  await value.selectOption({ label: 'Hours (B)' })
  await preview.click()
  await expect(chart.getByRole('heading', { name: 'Sum Hours by Team', exact: true })).toBeVisible()
  for (const [label, total] of [['Platform', '11'], ['Design', '6'], ['Ops', '-1'], ['Support', '2']]) {
    await expect(chart.getByRole('listitem').filter({ hasText: label })).toHaveText(label + total)
  }
  await expect(chart.getByText('9 rows included · 4 skipped', { exact: true })).toBeVisible()

  const started = page.waitForEvent('download')
  await tool.getByRole('button', { name: 'Export HTML', exact: true }).click()
  const download = await started
  const html = await readFile((await download.path())!, 'utf8')
  expect(html).toContain('workbook-chart-sample.xlsx · Work items<br>workbook-chart-more.xlsx · More work items')
  expect(html).toContain('9 rows included · 4 skipped')
  for (const [label, total] of [['Platform', '11'], ['Design', '6'], ['Ops', '-1'], ['Support', '2']]) {
    expect(html).toMatch(new RegExp('<th scope="row">' + label + '</th>.*?<td class="number">' + total + '</td></tr>'))
  }
  const workbookDownload = page.waitForEvent('download')
  await tool.getByRole('button', { name: 'Export Excel', exact: true }).click()
  const exported = await workbookDownload
  expect(exported.suggestedFilename()).toBe('excel-chart.xlsx')
  const workbookPath = testInfo.outputPath('combined-excel-chart.xlsx')
  await exported.saveAs(workbookPath)
  const parts = await readExportParts(workbookPath)
  const content = await page.evaluate(files => {
    const xml = (path: string) => {
      const parsed = new DOMParser().parseFromString(files[path], 'application/xml')
      if (parsed.querySelector('parsererror')) throw new Error('Invalid workbook XML in ' + path)
      return parsed
    }
    const elements = (root: Document | Element, tag: string) => Array.from(root.getElementsByTagNameNS('*', tag))
    const data = xml('xl/worksheets/sheet1.xml')
    const summary = xml('xl/worksheets/sheet2.xml')
    const series = elements(xml('xl/charts/chart1.xml'), 'ser')[0]
    const cell = (root: Document, ref: string) => elements(root, 'c').find(item => item.getAttribute('r') === ref)?.textContent
    const cache = elements(series, 'numCache')[0]
    return {
      sheets: elements(xml('xl/workbook.xml'), 'sheet').map(sheet => sheet.getAttribute('name')),
      dataRowCount: elements(data, 'row').length - 1,
      dataHeader: ['A1', 'B1', 'C1'].map(ref => cell(data, ref)),
      alignedRow: ['A10', 'B10', 'C10'].map(ref => cell(data, ref)),
      specialGroup: cell(data, 'A9'),
      totals: ['B2', 'B3', 'B4', 'B5'].map(ref => cell(summary, ref)),
      rowCounts: ['E1', 'E2'].map(ref => cell(summary, ref)),
      workbooks: ['D5', 'D6'].map(ref => cell(summary, ref)),
      chartLinked: elements(summary, 'drawing').length === 1 &&
        elements(xml('xl/drawings/drawing1.xml'), 'chart').length === 1,
      formulas: elements(series, 'f').map(item => item.textContent),
      seriesValues: elements(cache, 'v').map(item => item.textContent),
    }
  }, parts)
  expect(content).toEqual({
    sheets: ['Data', 'Summary'], dataRowCount: 13, dataHeader: ['Team', 'Hours', 'Status'],
    alignedRow: ['Platform', '5', 'Done'], specialGroup: '<Sample & QA>',
    totals: ['11', '6', '-1', '2'], rowCounts: ['9', '4'], workbooks: ['workbook-chart-sample.xlsx', 'workbook-chart-more.xlsx'],
    chartLinked: true, formulas: ['Summary!$A$2:$A$5', 'Summary!$B$2:$B$5'], seriesValues: ['11', '6', '-1', '2'],
  })
  expect(await page.evaluate(() => document.querySelector('main')!.scrollWidth)).toBe(
    await page.evaluate(() => document.querySelector('main')!.clientWidth))
})

test('Excel chart fills a template copy and preserves formulas, formatting, and charts', async ({ page }, testInfo) => {
  await page.setViewportSize({ width: 375, height: 812 })
  const tool = await openExcelChart(page)
  await tool.getByLabel('Excel workbooks', { exact: true }).setInputFiles([workbook, more])
  await tool.getByRole('combobox', { name: 'Group by column', exact: true }).selectOption({ label: 'Team (A)' })
  await tool.getByRole('combobox', { name: 'Calculation', exact: true }).selectOption('sum')
  await tool.getByRole('combobox', { name: 'Value column', exact: true }).selectOption({ label: 'Hours (B)' })
  await tool.getByRole('button', { name: 'Preview chart', exact: true }).click()

  const exportExcel = tool.getByRole('button', { name: 'Export Excel', exact: true })
  await expect(exportExcel).toBeEnabled()
  await tool.getByText('Use an Excel template (optional)', { exact: true }).click()
  await tool.getByLabel('Template workbook', { exact: true }).setInputFiles(template)
  const dataStart = tool.getByRole('textbox', { name: 'Combined data starting cell', exact: true })
  const summaryStart = tool.getByRole('textbox', { name: 'Summary starting cell', exact: true })
  const summarySheet = tool.getByRole('combobox', { name: 'Summary worksheet', exact: true })
  await expect(dataStart).toBeVisible()
  await expect(exportExcel).toBeDisabled()
  await dataStart.fill('C3')
  await summarySheet.selectOption({ label: 'Imported' })
  await summaryStart.fill('C3')
  await exportExcel.click()
  await expect(tool.getByRole('alert')).toContainText('destinations overlap')

  await summarySheet.selectOption({ label: 'Dashboard' })
  await summaryStart.fill('E4')
  await exportExcel.click()
  await expect(tool.getByRole('alert')).toContainText('Dashboard!E4:F8 would overwrite a formula')
  await summaryStart.fill('$B$4')
  await expect(tool.getByText('Fills Imported!C3:E16', { exact: true })).toBeVisible()
  await expect(tool.getByText('Fills Dashboard!B4:C8', { exact: true })).toBeVisible()

  const reading = page.waitForEvent('download')
  await exportExcel.click()
  const downloaded = await reading
  expect(downloaded.suggestedFilename()).toBe('excel-chart-filled.xlsx')
  const output = testInfo.outputPath('filled-report-template.xlsx')
  await downloaded.saveAs(output)
  const [before, after] = await Promise.all([readExportParts(template), readExportParts(output)])
  expect(Object.keys(after).sort()).toEqual(Object.keys(before).sort())
  expect(Object.keys(before).filter(path => before[path] !== after[path]).sort()).toEqual([
    'xl/workbook.xml', 'xl/worksheets/sheet1.xml', 'xl/worksheets/sheet2.xml',
  ])
  expect(after['xl/worksheets/sheet1.xml']).toContain('SUM(D4:D16)')
  expect(after['xl/worksheets/sheet2.xml']).toContain('SUM(C5:C8)')
  expect(after['xl/worksheets/sheet2.xml']).toMatch(/r="C6" s="\d+"[^>]*><(?:\w+:)?v>6<\/(?:\w+:)?v>/)
  expect(after['xl/workbook.xml']).toContain('fullCalcOnLoad="1"')

  await tool.getByRole('button', { name: 'Remove template', exact: true }).click()
  await expect(dataStart).toHaveCount(0)
  await expect(exportExcel).toBeEnabled()
})

test('Excel chart reuses named template recipes with a fresh reporting period', async ({ page }, testInfo) => {
  const mutations: string[] = []
  page.on('request', request => {
    if (request.method() !== 'GET' && new URL(request.url()).pathname.startsWith('/api/')) mutations.push(request.method())
  })
  const tool = await openExcelChart(page)
  const inputs = tool.getByLabel('Excel workbooks', { exact: true })
  const templateInput = tool.getByLabel('Template workbook', { exact: true })
  const preview = tool.getByRole('button', { name: 'Preview chart', exact: true })
  const exportExcel = tool.getByRole('button', { name: 'Export Excel', exact: true })
  const name = tool.getByRole('textbox', { name: 'Recipe name', exact: true })
  const save = tool.getByRole('button', { name: 'Save recipe', exact: true })
  const chart = tool.getByRole('region', { name: 'Chart preview', exact: true })

  await inputs.setInputFiles([workbook, more])
  await tool.getByRole('combobox', { name: 'Group by column', exact: true }).selectOption({ label: 'Team (A)' })
  await tool.getByRole('combobox', { name: 'Calculation', exact: true }).selectOption('sum')
  await tool.getByRole('combobox', { name: 'Value column', exact: true }).selectOption({ label: 'Hours (B)' })
  await preview.click()
  await expect(chart.getByRole('listitem').filter({ hasText: 'Platform' })).toHaveText('Platform11')
  await tool.getByText('Use an Excel template (optional)', { exact: true }).click()
  await templateInput.setInputFiles(template)
  const dataStart = tool.getByRole('textbox', { name: 'Combined data starting cell', exact: true })
  const summaryStart = tool.getByRole('textbox', { name: 'Summary starting cell', exact: true })
  await dataStart.fill('C3')
  await summaryStart.fill('B4')
  await name.fill('Weekly capacity')
  await save.click()
  await expect(tool.getByText('Recipe saved in this browser.', { exact: true })).toBeVisible()

  await tool.getByRole('button', { name: 'Remove template', exact: true }).click()
  await name.fill('Quick hours')
  await save.click()

  await openExcelChart(page)
  await inputs.setInputFiles(periodTwo)
  const recipes = tool.getByRole('combobox', { name: 'Saved recipe', exact: true })
  await expect(recipes.locator('option')).toHaveText(['Weekly capacity', 'Quick hours'])
  await recipes.selectOption('Weekly capacity')
  await tool.getByRole('button', { name: 'Apply saved recipe', exact: true }).click()
  await preview.click()
  await expect(chart.getByRole('listitem').filter({ hasText: 'Platform' })).toHaveText('Platform20')
  await expect(tool.getByText('Upload an Excel template to use the saved destinations.', { exact: true })).toBeVisible()
  await expect(exportExcel).toBeDisabled()

  await templateInput.setInputFiles(missingDashboard)
  await expect(tool.getByRole('alert')).toHaveText('The template is missing the saved worksheet “Dashboard”.')
  await expect(exportExcel).toBeDisabled()

  await templateInput.setInputFiles(template)
  await expect(tool.getByRole('alert')).toHaveCount(0)
  await expect(tool.getByText('Fills Imported!C3:E16', { exact: true })).toBeVisible()
  await expect(tool.getByText('Fills Dashboard!B4:C8', { exact: true })).toBeVisible()
  const waiting = page.waitForEvent('download')
  await exportExcel.click()
  const download = await waiting
  const path = testInfo.outputPath('weekly-capacity-period-two.xlsx')
  await download.saveAs(path)
  const parts = await readExportParts(path)
  expect(parts['xl/worksheets/sheet1.xml']).toMatch(/r="D4"[^>]*><(?:\w+:)?v>12<\/(?:\w+:)?v>/)
  expect(parts['xl/worksheets/sheet2.xml']).toMatch(/r="C5"[^>]*><(?:\w+:)?v>20<\/(?:\w+:)?v>/)
  expect(parts['xl/worksheets/sheet2.xml']).toContain('SUM(C5:C8)')
  expect(mutations).toEqual([])
})
