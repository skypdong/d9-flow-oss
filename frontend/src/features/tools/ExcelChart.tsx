import { useMemo, useState } from 'react'
import { errorMessage } from '../../lib/api'
import { openWorkbook } from './workbook'
import { chartWorkbook } from './workbook-export'
import { fillTemplate, openTemplate, templateRange } from './workbook-template'
import type { TemplateWorkbook } from './workbook-template'
import type { SheetTable, Workbook } from './workbook'
import { workbookUploadBytes, workbookUploadMiB } from './workbook-zip'
import { applyRecipe, arrangeTemplateColumns, chartHtml, chartNumber, combineTables, makeRecipe, readRecipes, summarizeChart, writeRecipes } from './chart-report'
import type { Calculation, ChartSelection, ChartSummary, RecipeDestination } from './chart-report'

const defaultSelection: ChartSelection = { calculation: 'count', groupId: '', valueId: '' }
const emptyDestination: RecipeDestination = { sheetName: '', start: '' }
const uiText = {
  title: 'Excel chart', file: 'Excel workbooks', group: 'Group by column', calculation: 'Calculation',
  value: 'Value column', preview: 'Preview chart', exportHtml: 'Export HTML', exportExcel: 'Export Excel', exporting: 'Exporting Excel…', recipe: 'Save recipe',
  recipeName: 'Recipe name', savedRecipe: 'Saved recipe', apply: 'Apply saved recipe',
  replace: 'Replace the saved recipe “', missingRecipeName: 'Enter a name for this recipe.',
  templateNeeded: 'Upload an Excel template to use the saved destinations.',
  completed: 'Recipe saved in this browser.', applied: 'Saved recipe applied. Preview the chart to see the selected workbook results.',
  recipeFailed: 'This browser could not save the recipe.',
}
const previewRows = 5
type WorkbookSource = { workbook: Workbook; sheetId: string; table: SheetTable | null; error: string }

/**
 * Builds the visible source identity used for validation and export.
 */
function sourceSheet(source: WorkbookSource) {
  return source.workbook.sheets.find(sheet => sheet.id === source.sheetId)!
}

/**
 * Opens a worksheet while preserving its source so users can choose a different sheet after a failure.
 */
async function readSource(workbook: Workbook, sheetId: string): Promise<WorkbookSource> {
  const source = { workbook, sheetId, table: null, error: '' }
  try { return { ...source, table: await workbook.readSheet(sheetId) } }
  catch (failure) { return { ...source, error: workbook.name + ' · ' + sourceSheet(source).name + '. ' + errorMessage(failure) } }
}

/**
 * Produces one table only after every selected source has compatible headers.
 */
function combineSources(sources: WorkbookSource[]): { table: SheetTable | null; error: string } {
  const tables = []
  for (const source of sources) {
    if (!source.table) return { table: null, error: source.error }
    tables.push({ label: source.workbook.name + ' · ' + sourceSheet(source).name, table: source.table })
  }
  if (!tables.length) return { table: null, error: '' }
  try { return { table: combineTables(tables[0], tables.slice(1)), error: '' } }
  catch (failure) { return { table: null, error: errorMessage(failure) } }
}

/**
 * Lets the user pick a worksheet and see the exact cells the export will fill.
 */
function TemplateTarget({ label, destination, range, template, disabled, onChange }: {
  label: string; destination: RecipeDestination; range: string; template: TemplateWorkbook
  disabled: boolean; onChange: (value: RecipeDestination) => void
}) {
  const selected = template.sheets.find(sheet => sheet.name === destination.sheetName)
  return <fieldset disabled={disabled}>
    <legend>{label}</legend>
    <div className="field-grid">
      <label>{label} worksheet<select value={selected?.name ?? ''}
        onChange={event => onChange({ ...destination, sheetName: event.target.value })}>
        {!selected && <option value="" disabled>Choose a worksheet</option>}
        {template.sheets.map(sheet => <option key={sheet.id} value={sheet.name}>{sheet.name}</option>)}
      </select></label>
      <label>{label} starting cell<input value={destination.start} placeholder="A1"
        onChange={event => onChange({ ...destination, start: event.target.value })} /></label>
    </div>
    {range && selected && <p className="muted">Fills {selected.name}!{range}</p>}
  </fieldset>
}

/**
 * Renders the worksheet summary as labelled bars with their exact numeric values.
 */
function ChartPreview({ chart }: { chart: ChartSummary }) {
  return <section className="excel-chart-preview" aria-label="Chart preview">
    <h3>{chart.title}</h3>
    <p className="muted">{chart.included} rows included · {chart.skipped} skipped</p>
    {chart.skipped > 0 && <p className="muted">Rows with blank groups or missing numeric values were skipped.</p>}
    <ul className="excel-chart-bars">{chart.bars.map(bar => <li key={bar.label}>
      <span>{bar.label}</span>
      <span className="excel-chart-track" aria-hidden="true"><span style={{ marginInlineStart: bar.start + '%', width: bar.width + '%' }} /></span>
      <strong>{chartNumber(bar.value)}</strong>
    </li>)}</ul>
  </section>
}

/**
 * Reads the selected workbooks, previews a chart, and reuses named recipes from this browser.
 */
export function ExcelChart() {
  const [sources, setSources] = useState<WorkbookSource[]>([])
  const [selection, setSelection] = useState(defaultSelection)
  const [chart, setChart] = useState<ChartSummary | null>(null)
  const [recipes, setRecipes] = useState(readRecipes)
  const [selectedRecipe, setSelectedRecipe] = useState('')
  const [recipeName, setRecipeName] = useState('')
  const [busy, setBusy] = useState(false)
  const [exporting, setExporting] = useState(false)
  const [template, setTemplate] = useState<TemplateWorkbook | null>(null)
  const [templateName, setTemplateName] = useState('')
  const [templateReading, setTemplateReading] = useState(false)
  const [dataDestination, setDataDestination] = useState(emptyDestination)
  const [summaryDestination, setSummaryDestination] = useState(emptyDestination)
  const [templateColumns, setTemplateColumns] = useState<string[] | null>(null)
  const [status, setStatus] = useState('')
  const [error, setError] = useState('')
  const combined = useMemo(() => combineSources(sources), [sources])
  const table = busy ? null : combined.table
  const dataRange = template && table ? templateRange(dataDestination.start, table.rows.length + 1, table.columns.length) : ''
  const summaryRange = template && chart ? templateRange(summaryDestination.start, chart.bars.length + 1, 2) : ''
  const recipe = recipes.find(item => item.name === selectedRecipe) ?? recipes[0]
  const dataSheet = template?.sheets.find(sheet => sheet.name === dataDestination.sheetName)
  const summarySheet = template?.sheets.find(sheet => sheet.name === summaryDestination.sheetName)
  const missingSheets = template && templateColumns ? [...new Set([
    !dataSheet && dataDestination.sheetName, !summarySheet && summaryDestination.sheetName,
  ].filter(Boolean))] : []
  const templateError = missingSheets.length
    ? 'The template is missing the saved worksheet ' + missingSheets.map(name => '“' + name + '”').join(', ') + '.'
    : ''
  const canExportExcel = !exporting && !templateReading && ((!templateName && !templateColumns) ||
    Boolean(dataSheet && summarySheet && dataRange && summaryRange))

  /**
   * Clears results tied to the previous calculation or worksheet.
   */
  function changeSelection(value: ChartSelection) {
    setSelection(value)
    setChart(null)
    setError('')
    setStatus('')
  }

  /**
   * Loads the first worksheet of each chosen file without combining a partial batch.
   */
  async function chooseWorkbooks(files: File[]) {
    changeSelection(defaultSelection)
    setSources([])
    if (files.reduce((size, file) => size + file.size, 0) > workbookUploadBytes) {
      setError('Choose workbooks totaling up to ' + workbookUploadMiB + ' MB.')
      return
    }
    setBusy(true)
    try {
      const next: WorkbookSource[] = []
      for (const file of files) {
        try {
          const workbook = await openWorkbook(file)
          next.push(await readSource(workbook, workbook.sheets[0].id))
        } catch (failure) {
          throw new Error(file.name + '. ' + errorMessage(failure))
        }
      }
      setSources(next)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Changes one worksheet and rechecks all selected sources before enabling the chart.
   */
  async function chooseSheet(index: number, nextId: string) {
    const source = sources[index]
    if (!source) return
    changeSelection(defaultSelection)
    setBusy(true)
    try {
      const updated = await readSource(source.workbook, nextId)
      setSources(sources.map((item, position) => position === index ? updated : item))
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Restores the report settings after checking the saved worksheet and headers.
   */
  async function useSavedRecipe() {
    if (!recipe) return
    setError('')
    setStatus('')
    const index = sources.findIndex(source => source.workbook.sheets.some(sheet => sheet.name === recipe.sheetName))
    const savedSheet = sources[index]?.workbook.sheets.find(sheet => sheet.name === recipe.sheetName)
    if (!savedSheet) {
      setError('Choose a workbook with the saved worksheet “' + recipe.sheetName + '”.')
      return
    }

    setBusy(true)
    try {
      const updated = await readSource(sources[index].workbook, savedSheet.id)
      const next = sources.map((source, position) => position === index ? updated : source)
      const result = combineSources(next)
      if (!result.table) throw new Error(result.error)
      const restored = applyRecipe(result.table.columns, recipe)
      if (recipe.template) arrangeTemplateColumns(result.table, recipe.template.columns)
      setSources(next)
      changeSelection(restored)
      if (recipe.template) {
        setDataDestination(recipe.template.data)
        setSummaryDestination(recipe.template.summary)
      } else {
        removeTemplate()
      }
      setTemplateColumns(recipe.template?.columns ?? null)
      setRecipeName(recipe.name)
      setStatus(uiText.applied)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setBusy(false) }
  }

  /**
   * Recalculates from the current selection without sending any workbook data to the server.
   */
  function preview() {
    if (!table) return
    setError('')
    setStatus('')
    try { setChart(summarizeChart(table, selection)) }
    catch (failure) { setChart(null); setError(errorMessage(failure)) }
  }

  /**
   * Saves chart settings and optional template destinations under the entered recipe name.
   */
  function save() {
    if (!sources.length || !table || !chart || !canExportExcel) return
    setError('')
    setStatus('')
    try {
      const name = recipeName.trim()
      if (!name) throw new Error(uiText.missingRecipeName)
      const chartRecipe = makeRecipe(sourceSheet(sources[0]).name, table.columns, selection)
      const columns = templateColumns ?? table.columns.map(column => column.name)
      if (template) arrangeTemplateColumns(table, columns)
      const mapping = template ? {
        data: { ...dataDestination, start: dataDestination.start.trim() },
        summary: { ...summaryDestination, start: summaryDestination.start.trim() },
        columns,
      } : undefined
      const next = { ...chartRecipe, name, template: mapping }
      const existing = readRecipes()
      const index = existing.findIndex(item => item.name.toLowerCase() === name.toLowerCase())
      if (index >= 0 && JSON.stringify(existing[index]) !== JSON.stringify(next) &&
        !window.confirm(uiText.replace + existing[index].name + '”?')) return
      const saved = index < 0 ? [...existing, next] : existing.map((item, position) => position === index ? next : item)
      try { writeRecipes(saved) }
      catch { throw new Error(uiText.recipeFailed) }
      setRecipes(saved)
      setSelectedRecipe(name)
      setRecipeName(name)
      setStatus(uiText.completed)
    } catch (failure) { setError(errorMessage(failure)) }
  }

  /**
   * Opens a local template while retaining any destinations restored from a recipe.
   */
  async function chooseTemplate(file: File) {
    setTemplateName(file.name)
    setTemplate(null)
    setError('')
    setTemplateReading(true)
    try {
      const workbook = await openTemplate(file)
      if (!templateColumns) {
        setDataDestination({ sheetName: workbook.sheets[0].name, start: '' })
        setSummaryDestination({ sheetName: (workbook.sheets[1] ?? workbook.sheets[0]).name, start: '' })
      }
      setTemplate(workbook)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setTemplateReading(false) }
  }

  /**
   * Returns Excel export to its standalone workbook layout.
   */
  function removeTemplate() {
    setTemplate(null)
    setTemplateName('')
    setDataDestination(emptyDestination)
    setSummaryDestination(emptyDestination)
    setTemplateColumns(null)
    setError('')
  }

  /**
   * Downloads the current preview as standalone Excel, a filled template, or HTML.
   */
  async function download(format: 'html' | 'xlsx') {
    if (!chart || !table || !sources.length || exporting || (format === 'xlsx' && !canExportExcel)) return
    const provenance = sources.map(source => ({ workbook: source.workbook.name, sheet: sourceSheet(source).name }))
    setError('')
    setExporting(format === 'xlsx')
    try {
      const data = format === 'html' ? new Blob([chartHtml(chart, provenance)], { type: 'text/html;charset=utf-8' })
        : template && dataSheet && summarySheet
          ? await fillTemplate(template, templateColumns ? arrangeTemplateColumns(table, templateColumns) : table, chart,
            { sheetId: dataSheet.id, start: dataDestination.start }, { sheetId: summarySheet.id, start: summaryDestination.start })
          : await chartWorkbook(table, chart, provenance)
      const url = URL.createObjectURL(data)
      const link = document.createElement('a')
      link.href = url
      link.download = format === 'xlsx' && template ? 'excel-chart-filled.xlsx' : 'excel-chart.' + format
      document.body.append(link)
      link.click()
      link.remove()
      setTimeout(() => URL.revokeObjectURL(url), 0)
    } catch (failure) { setError(errorMessage(failure)) }
    finally { setExporting(false) }
  }

  return <section aria-label={uiText.title}>
    <p className="muted">Choose one or more .xlsx files, up to {workbookUploadMiB} MB total. Combined sheets need the same headers in their first populated row. Files stay in this browser.</p>
    <label>{uiText.file}<input type="file" accept=".xlsx" multiple disabled={busy} onChange={event => {
      const files = Array.from(event.target.files ?? [])
      event.target.value = ''
      if (files.length) void chooseWorkbooks(files)
    }} /></label>
    {recipe && <div className="field-grid">
      <label>{uiText.savedRecipe}<select value={recipe.name} disabled={busy} onChange={event => setSelectedRecipe(event.target.value)}>
        {recipes.map(item => <option key={item.name} value={item.name}>{item.name}</option>)}
      </select></label>
      <div>
        <button type="button" disabled={!sources.length || busy || templateReading || exporting}
          onClick={() => void useSavedRecipe()}>{uiText.apply}</button>
        <p className="muted">{recipe.sheetName} · {recipe.calculation === 'sum' ? 'Sum ' + recipe.valueColumn : 'Count rows'} by {recipe.groupColumn}</p>
      </div>
    </div>}
    {busy && <p role="status">Reading workbooks…</p>}
    {(error || templateError || (!busy && combined.error)) && <p className="alert" role="alert">{error || templateError || combined.error}</p>}
    {status && <p className="muted" role="status">{status}</p>}
    {sources.map((source, index) => <div className="excel-workbook" key={index}>
      <p className="muted">{source.workbook.name}</p>
      <label>{sources.length === 1 ? 'Worksheet' : 'Worksheet for ' + source.workbook.name}
        <select value={source.sheetId} disabled={busy} onChange={event => void chooseSheet(index, event.target.value)}>
          {source.workbook.sheets.map(item => <option key={item.id} value={item.id}>{item.name}</option>)}
        </select>
      </label>
    </div>)}
    {table && sources.length > 1 && <p className="muted">{table.rows.length} rows from {sources.length} workbooks</p>}
    {table && table.columns.length > 0 && <>
      <details className="excel-source"><summary>Preview source rows</summary>
        <div className="excel-source-table"><table aria-label="Source rows">
          <thead><tr>{table.columns.map(column => <th scope="col" key={column.id}>{column.name}</th>)}</tr></thead>
          <tbody>{table.rows.slice(0, previewRows).map((row, index) => <tr key={index}>
            {table.columns.map(column => <td key={column.id}>{row.get(column.id)}</td>)}
          </tr>)}</tbody>
        </table></div>
      </details>
      <div className="field-grid">
        <label>{uiText.group}<select value={selection.groupId} onChange={event => changeSelection({ ...selection, groupId: event.target.value })}>
          <option value="">Choose a column</option>
          {table.columns.map(column => <option key={column.id} value={column.id}>{column.name} ({column.id})</option>)}
        </select></label>
        <label>{uiText.calculation}<select value={selection.calculation} onChange={event => changeSelection({ ...selection, calculation: event.target.value as Calculation })}>
          <option value="count">Count rows</option><option value="sum">Sum values</option>
        </select></label>
        {selection.calculation === 'sum' && <label>{uiText.value}<select value={selection.valueId}
          onChange={event => changeSelection({ ...selection, valueId: event.target.value })}>
          <option value="">Choose a numeric column</option>
          {table.columns.map(column => <option key={column.id} value={column.id}>{column.name} ({column.id})</option>)}
        </select></label>}
      </div>
      {chart && <details className="excel-source" open={templateColumns ? true : undefined}>
        <summary>Use an Excel template (optional)</summary>
        <p className="muted">{templateColumns && !templateName ? uiText.templateNeeded :
          'Choose a .xlsx template and the starting cells for the combined data and summary, including headers.'}</p>
        <label>Template workbook<input type="file" accept=".xlsx" disabled={templateReading || exporting}
          onChange={event => {
            const file = event.target.files?.[0]
            event.target.value = ''
            if (file) void chooseTemplate(file)
          }} /></label>
        {templateReading && <p role="status">Reading template…</p>}
        {(templateName || templateColumns) && <div className="catalog-actions report-themes">
          {templateName && <span className="excel-workbook">{templateName}</span>}
          <button type="button" disabled={templateReading || exporting}
            onClick={removeTemplate}>{templateName ? 'Remove template' : 'Use standalone export'}</button>
        </div>}
        {template && <>
          <TemplateTarget label="Combined data" destination={dataDestination} range={dataRange} template={template}
            disabled={exporting} onChange={value => { setDataDestination(value); setError('') }} />
          <TemplateTarget label="Summary" destination={summaryDestination} range={summaryRange} template={template}
            disabled={exporting} onChange={value => { setSummaryDestination(value); setError('') }} />
        </>}
      </details>}
      <div className="catalog-actions report-themes">
        <button type="button" className="primary" disabled={!selection.groupId || (selection.calculation === 'sum' && !selection.valueId)}
          onClick={preview}>{uiText.preview}</button>
        {chart && <>
          <button type="button" disabled={!canExportExcel} onClick={() => void download('xlsx')}>{exporting ? uiText.exporting : uiText.exportExcel}</button>
          <button type="button" disabled={exporting} onClick={() => void download('html')}>{uiText.exportHtml}</button>
        </>}
      </div>
      {chart && <>
        <div className="field-grid recipe-controls">
          <label>{uiText.recipeName}<input value={recipeName} onChange={event => setRecipeName(event.target.value)} /></label>
          <div><button type="button" disabled={!canExportExcel} onClick={save}>{uiText.recipe}</button></div>
        </div>
        <ChartPreview chart={chart} />
      </>}
    </>}
    {table && !table.columns.length && <p className="muted">This worksheet has no column headers. Choose another worksheet.</p>}
  </section>
}
