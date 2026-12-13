import type { Cell, Column, SheetTable } from './workbook'

export type Calculation = 'count' | 'sum'
export type ChartSelection = { calculation: Calculation; groupId: string; valueId: string }
export type ChartRecipe = { sheetName: string; groupColumn: string; calculation: Calculation; valueColumn?: string }
export type RecipeDestination = { sheetName: string; start: string }
export type RecipeTemplate = { data: RecipeDestination; summary: RecipeDestination; columns: string[] }
export type NamedChartRecipe = ChartRecipe & { name: string; template?: RecipeTemplate }
type ChartBar = { label: string; value: number; start: number; width: number }
export type ChartSummary = { title: string; bars: ChartBar[]; included: number; skipped: number }
export type ChartSource = { workbook: string; sheet: string }

const legacyRecipeKey = 'd9.excel-chart-recipe.v1'
const recipesKey = 'd9.excel-chart-recipes.v2'
const legacyRecipeName = 'Excel chart'
const maxGroups = 100
const maxSignificantDigits = 15
const numberFormat = new Intl.NumberFormat(undefined, { maximumSignificantDigits: maxSignificantDigits })

/**
 * Aligns worksheet rows by unique header names, using the first worksheet's column identities.
 */
export function combineTables(first: { label: string; table: SheetTable }, rest: Array<{ label: string; table: SheetTable }>): SheetTable {
  if (!rest.length) return first.table
  const columns = first.table.columns
  const expected = new Set(columns.map(column => column.name))
  const rows: ReadonlyMap<string, Cell>[] = []
  for (const source of [first, ...rest]) {
    const byName = new Map(source.table.columns.map(column => [column.name, column.id]))
    if (!byName.size) throw new Error(source.label + ' has no column headers.')
    if (byName.size !== source.table.columns.length) throw new Error(source.label + ' has duplicate column headers.')
    const missing = columns.filter(column => !byName.has(column.name)).map(column => column.name)
    const extra = [...byName.keys()].filter(name => !expected.has(name))
    if (missing.length || extra.length) {
      const details = [missing.length && 'Missing ' + missing.join(', '), extra.length && 'extra ' + extra.join(', ')]
        .filter(Boolean).join(', ')
      throw new Error(source.label + ' has different column headers. ' + details + '.')
    }
    for (const row of source.table.rows) {
      const aligned = new Map<string, Cell>()
      for (const column of columns) {
        const value = row.get(byName.get(column.name)!)
        if (value !== undefined) aligned.set(column.id, value)
      }
      rows.push(aligned)
    }
  }
  return { columns, rows }
}

/**
 * Summarizes selected worksheet rows with an explicit count or sum and a zero-based bar scale.
 */
export function summarizeChart(table: SheetTable, selection: ChartSelection): ChartSummary {
  const group = table.columns.find(item => item.id === selection.groupId)
  const value = table.columns.find(item => item.id === selection.valueId)
  const count = selection.calculation === 'count'
  if (!group || (!count && !value)) throw new Error('Choose the columns for this calculation.')
  const totals = new Map<string, number>()
  let included = 0
  for (const row of table.rows) {
    const label = String(row.get(group.id) ?? '').trim()
    const amount = count ? 1 : row.get(value!.id)
    if (!label || typeof amount !== 'number' || !Number.isFinite(amount)) continue
    const total = (totals.get(label) ?? 0) + amount
    if (!Number.isFinite(total)) throw new Error('A total is too large to chart. Check the selected values.')
    totals.set(label, total)
    if (totals.size > maxGroups) throw new Error('Choose a group column with ' + maxGroups + ' or fewer distinct values.')
    included++
  }
  if (!included) throw new Error('No usable rows for these columns. Check the group and value cells.')
  const values = [...totals.values()]
  const min = Math.min(0, ...values)
  const max = Math.max(0, ...values)
  const divisor = Math.max(-min, max) || 1
  const range = max / divisor - min / divisor || 1
  const zero = -min / divisor / range * 100
  const bars = [...totals].map(([label, value]) => {
    const position = (value / divisor - min / divisor) / range * 100
    return { label, value, start: Math.min(zero, position), width: Math.abs(position - zero) }
  })
  return {
    title: (count ? 'Count rows' : 'Sum ' + value!.name) + ' by ' + group.name,
    bars, included, skipped: table.rows.length - included,
  }
}

/**
 * Finds an exact and unique header in the selected worksheet.
 */
function namedColumn(columns: Column[], name: string): Column {
  const matches = columns.filter(item => item.name === name)
  if (matches.length !== 1) throw new Error('Make sure “' + name + '” is present as a unique worksheet header.')
  return matches[0]
}

/**
 * Captures the selected names so recipes can survive columns being reordered.
 */
export function makeRecipe(sheetName: string, columns: Column[], selection: ChartSelection): ChartRecipe {
  const group = columns.find(item => item.id === selection.groupId)
  const value = columns.find(item => item.id === selection.valueId)
  if (!group || (selection.calculation === 'sum' && !value)) throw new Error('Choose the columns before saving a recipe.')
  namedColumn(columns, group.name)
  if (selection.calculation === 'sum') return {
    sheetName, groupColumn: group.name, calculation: 'sum', valueColumn: namedColumn(columns, value!.name).name,
  }
  return { sheetName, groupColumn: group.name, calculation: 'count' }
}

/**
 * Applies the saved header names to the current workbook's column identities.
 */
export function applyRecipe(columns: Column[], recipe: ChartRecipe): ChartSelection {
  return {
    groupId: namedColumn(columns, recipe.groupColumn).id, calculation: recipe.calculation,
    valueId: recipe.calculation === 'sum' ? namedColumn(columns, recipe.valueColumn ?? '').id : '',
  }
}

/**
 * Keeps the mapped data columns in template order when the latest source has reordered headers.
 */
export function arrangeTemplateColumns(table: SheetTable, columns: string[]): SheetTable {
  const ordered = columns.map(name => namedColumn(table.columns, name))
  if (ordered.length !== table.columns.length || new Set(ordered).size !== ordered.length) {
    throw new Error('Use the same column headers as the saved template recipe.')
  }
  return { ...table, columns: ordered }
}

/**
 * Verifies stored calculation settings before offering a recipe.
 */
function isChartRecipe(value: Partial<ChartRecipe> | null): value is ChartRecipe {
  return !!value && typeof value.sheetName === 'string' && typeof value.groupColumn === 'string' &&
    (value.calculation === 'count' || (value.calculation === 'sum' && typeof value.valueColumn === 'string'))
}

/**
 * Checks the worksheet and starting cell saved for one destination.
 */
function isDestination(value: Partial<RecipeDestination> | undefined): value is RecipeDestination {
  return !!value && typeof value.sheetName === 'string' && !!value.sheetName &&
    typeof value.start === 'string' && !!value.start
}

/**
 * Keeps only valid named recipes, including both destinations when a template is used.
 */
function isNamedRecipe(value: Partial<NamedChartRecipe> | null): value is NamedChartRecipe {
  const template = value?.template
  return !!value && typeof value.name === 'string' && !!value.name.trim() && isChartRecipe(value) &&
    (template === undefined || (!!template && isDestination(template.data) && isDestination(template.summary) &&
      Array.isArray(template.columns) && template.columns.length > 0 && template.columns.every(name => typeof name === 'string')))
}

/**
 * Reads the available recipes and gives the previously saved chart recipe a default name.
 */
export function readRecipes(): NamedChartRecipe[] {
  try {
    const saved = localStorage.getItem(recipesKey)
    if (saved !== null) {
      const recipes = JSON.parse(saved)
      return Array.isArray(recipes) ? recipes.filter(isNamedRecipe) : []
    }
    const legacy = JSON.parse(localStorage.getItem(legacyRecipeKey) ?? 'null')
    if (isChartRecipe(legacy)) return [{ ...legacy, name: legacyRecipeName }]
  } catch { /* Local storage can be unavailable in restricted browsers. */ }
  return []
}

/**
 * Saves recipe settings in this browser, while the selected files stay in the current session.
 */
export function writeRecipes(recipes: NamedChartRecipe[]) {
  localStorage.setItem(recipesKey, JSON.stringify(recipes))
}

/**
 * Formats the same chart values in the preview and exported report.
 */
export function chartNumber(value: number) {
  return numberFormat.format(value)
}

const entities: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' }

/**
 * Escapes workbook-derived text before including it in a standalone HTML report.
 */
function escapeHtml(value: string) {
  return value.replace(/[&<>"]/g, char => entities[char])
}

/**
 * Exports the preview as a self-contained report with the chart, values, and source worksheet.
 */
export function chartHtml(chart: ChartSummary, sources: ChartSource[]) {
  const rows = chart.bars.map(bar =>
    '<tr><th scope="row">' + escapeHtml(bar.label) + '</th><td class="bar" aria-hidden="true"><div><span style="margin-inline-start:' +
    bar.start + '%;width:' + bar.width + '%"></span></div></td><td class="number">' + chartNumber(bar.value) + '</td></tr>',
  ).join('')
  const provenance = sources.map(source => escapeHtml(source.workbook) + ' · ' + escapeHtml(source.sheet)).join('<br>')
  return '<!doctype html><html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1">' +
    '<title>' + escapeHtml(chart.title) + '</title><style>' +
    'body{font:16px/1.5 system-ui,sans-serif;max-width:850px;margin:2rem auto;padding:0 1rem;color:#16263d;background:#fff}' +
    'table{border-collapse:collapse;width:100%}th,td{padding:.65rem .4rem;text-align:left;border-bottom:1px solid #c6d5ea;overflow-wrap:anywhere}' +
    '.bar{width:45%}.bar div{background:#edf3fb}.bar span{height:.9rem;display:block;background:#1d56b3}.number{text-align:right}' +
    '</style><body><h1>' + escapeHtml(chart.title) + '</h1><p>' + provenance + '</p>' +
    '<p>' + chart.included + ' rows included · ' + chart.skipped + ' skipped</p>' +
    '<table><thead><tr><th>Group</th><th aria-hidden="true">Chart</th><th class="number">Value</th></tr></thead><tbody>' + rows + '</tbody></table></body></html>'
}
