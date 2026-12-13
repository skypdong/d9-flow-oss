import { openWorkbookDocument, workbookXml } from './workbook'
import type { Cell, SheetTable, WorkbookSheet } from './workbook'
import type { ChartSummary } from './chart-report'
import { columnLetters, combinedDataRows, excelDimensions, excelLiteral, excelMime, summaryRows } from './workbook-export'

type Address = { row: number; column: number }
type Rectangle = { from: Address; to: Address }
type TemplateBlock = { range: Rectangle; rows: Array<Array<Cell | undefined>> }
export type TemplateDestination = { sheetId: string; start: string }
export type TemplateWorkbook = Awaited<ReturnType<typeof openWorkbookDocument>> & { name: string }

const xmlNamespace = 'http://www.w3.org/XML/1998/namespace'
const afterCalc = new Set(['oleSize', 'customWorkbookViews', 'pivotCaches', 'smartTagPr', 'smartTagTypes',
  'webPublishing', 'fileRecoveryPr', 'webPublishObjects', 'extLst'])
const targetError = 'Choose a starting cell and a destination with enough room in the worksheet.'
const worksheetError = 'This template worksheet does not have a supported cell layout.'
const alphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'

/**
 * Parses an Excel cell reference with optional absolute markers.
 */
function readAddress(cell: string): Address | null {
  const match = /^\$?([A-Z]{1,3})\$?([1-9]\d*)$/.exec(cell.trim().toUpperCase())
  if (!match) return null
  let position = 0
  for (const char of match[1]) position = position * alphabet.length + alphabet.indexOf(char) + 1
  const row = Number(match[2])
  return row <= excelDimensions.rows && position <= excelDimensions.columns ? { row, column: position - 1 } : null
}

/**
 * Accepts single-cell or rectangular references in worksheet metadata.
 */
function readRange(ref: string): Rectangle | null {
  const [first, last = first, ...rest] = ref.split(':')
  const from = readAddress(first)
  const to = readAddress(last)
  return from && to && !rest.length && to.row >= from.row && to.column >= from.column ? { from, to } : null
}

/**
 * Resolves the cells that the export will actually fill.
 */
function target(start: string, height: number, width: number): Rectangle | null {
  const from = readAddress(start)
  if (!from || height < 1 || width < 1) return null
  const to = { row: from.row + height - 1, column: from.column + width - 1 }
  return to.row <= excelDimensions.rows && to.column < excelDimensions.columns ? { from, to } : null
}

/**
 * Formats the selected rectangle in the same notation used by Excel.
 */
function rangeText({ from, to }: Rectangle): string {
  const first = columnLetters(from.column) + from.row
  const last = columnLetters(to.column) + to.row
  return first === last ? first : first + ':' + last
}

/**
 * Reports the exact footprint of a proposed destination for the preview.
 */
export function templateRange(start: string, height: number, width: number): string {
  const range = target(start, height, width)
  return range ? rangeText(range) : ''
}

/**
 * Detects overlaps without reading or expanding every cell of a protected rectangle.
 */
function overlaps(left: Rectangle, right: Rectangle): boolean {
  return left.from.row <= right.to.row && right.from.row <= left.to.row &&
    left.from.column <= right.to.column && right.from.column <= left.to.column
}

/**
 * Reads the available template worksheets while leaving unrelated package parts untouched.
 */
export async function openTemplate(file: File): Promise<TemplateWorkbook> {
  return { ...await openWorkbookDocument(file), name: file.name }
}

/**
 * Replaces only scalar data, preserving existing formatting and cell extension elements.
 */
function writeCell(cell: Element, value: Cell | undefined) {
  const document = cell.ownerDocument
  const namespace = cell.namespaceURI
  const extension = Array.from(cell.children).find(item => item.localName === 'extLst') ?? null
  for (const child of Array.from(cell.children)) {
    if (child.localName === 'v' || child.localName === 'is') child.remove()
  }
  cell.removeAttribute('t')
  if (value === undefined) return
  if (typeof value === 'number') {
    const numeric = document.createElementNS(namespace, 'v')
    numeric.textContent = String(value)
    cell.insertBefore(numeric, extension)
    return
  }
  cell.setAttribute('t', 'inlineStr')
  const inline = document.createElementNS(namespace, 'is')
  const text = document.createElementNS(namespace, 't')
  text.setAttributeNS(xmlNamespace, 'xml:space', 'preserve')
  text.textContent = excelLiteral(value)
  inline.appendChild(text)
  cell.insertBefore(inline, extension)
}

/**
 * Rejects targets that would replace formulas, array results, merge contents, or cell metadata.
 */
function checkTargets(sheet: Element, blocks: TemplateBlock[], sheetName: string) {
  const mergeRanges = Array.from(sheet.getElementsByTagNameNS(sheet.namespaceURI, 'mergeCell'))
    .map(item => readRange(item.getAttribute('ref') ?? '')).filter(range => range !== null)
  for (const block of blocks) {
    const location = sheetName + '!' + rangeText(block.range)
    if (mergeRanges.some(range => overlaps(range, block.range))) throw new Error(location + ' intersects merged cells. Choose another destination.')
    for (const cell of Array.from(sheet.getElementsByTagNameNS(sheet.namespaceURI, 'c'))) {
      const formula = Array.from(cell.children).find(item => item.localName === 'f')
      const metadata = cell.hasAttribute('cm') || cell.hasAttribute('vm')
      if (!formula && !metadata) continue
      const at = readRange(cell.getAttribute('r') ?? '')
      const array = readRange(formula?.getAttribute('ref') ?? '')
      if (at && overlaps(at, block.range) || array && overlaps(array, block.range)) {
        throw new Error(location + (formula ? ' would overwrite a formula.' : ' contains Excel cell metadata.') + ' Choose another destination.')
      }
    }
  }
}

/**
 * Applies the requested blocks in one worksheet, reusing existing cells and their style indexes.
 */
function fillWorksheet(document: Document, sheetName: string, blocks: TemplateBlock[]) {
  const sheet = document.documentElement
  const namespace = sheet.namespaceURI
  const grid = Array.from(sheet.children).find(item => item.namespaceURI === namespace && item.localName === 'sheetData')
  if (sheet.localName !== 'worksheet' || !grid) throw new Error(worksheetError)
  if (Array.from(sheet.children).some(item => item.localName === 'sheetProtection')) {
    throw new Error(sheetName + ' is protected. Choose an editable worksheet in the template.')
  }
  checkTargets(sheet, blocks, sheetName)
  const rowElements = new Map<number, Element>()
  for (const element of Array.from(grid.children)) {
    if (element.localName !== 'row') continue
    const row = Number(element.getAttribute('r'))
    if (!Number.isInteger(row) || row < 1 || row > excelDimensions.rows || rowElements.has(row)) throw new Error(worksheetError)
    rowElements.set(row, element)
  }
  for (const block of blocks) {
    for (const [offset, values] of block.rows.entries()) {
      const number = block.range.from.row + offset
      const existing = rowElements.get(number)
      const row = existing ?? document.createElementNS(namespace, 'row')
      if (!existing) {
        row.setAttribute('r', String(number))
        rowElements.set(number, row)
      }
      const cells = new Map<number, Element>()
      for (const element of Array.from(row.children)) {
        if (element.localName !== 'c') continue
        const at = readAddress(element.getAttribute('r') ?? '')
        if (!at || at.row !== number || cells.has(at.column)) throw new Error(worksheetError)
        cells.set(at.column, element)
      }
      for (const [index, value] of values.entries()) {
        const column = block.range.from.column + index
        const current = cells.get(column)
        if (!current && value === undefined) continue
        const cell = current ?? document.createElementNS(namespace, 'c')
        if (!current) {
          cell.setAttribute('r', columnLetters(column) + number)
          cells.set(column, cell)
        }
        writeCell(cell, value)
      }
      const extension = Array.from(row.children).find(item => item.localName === 'extLst') ?? null
      for (const [, cell] of [...cells].sort(([left], [right]) => left - right)) row.insertBefore(cell, extension)
      row.removeAttribute('spans')
    }
  }
  for (const [, row] of [...rowElements].sort(([left], [right]) => left - right)) grid.appendChild(row)
  const dimension = Array.from(sheet.children).find(item => item.localName === 'dimension')
  const previous = dimension && readRange(dimension.getAttribute('ref') ?? '')
  if (dimension && previous) {
    const bounds = blocks.reduce((range, block) => ({
      from: { row: Math.min(range.from.row, block.range.from.row), column: Math.min(range.from.column, block.range.from.column) },
      to: { row: Math.max(range.to.row, block.range.to.row), column: Math.max(range.to.column, block.range.to.column) },
    }), previous)
    dimension.setAttribute('ref', rangeText(bounds))
  }
}

/**
 * Requests an Excel recalculation at open while retaining the template's calculation mode.
 */
function requestRecalculation(document: Document) {
  const workbook = document.documentElement
  const children = Array.from(workbook.children)
  const calc = children.find(item => item.localName === 'calcPr') ?? document.createElementNS(workbook.namespaceURI, 'calcPr')
  if (!calc.parentElement) workbook.insertBefore(calc, children.find(item => afterCalc.has(item.localName)) ?? null)
  calc.setAttribute('fullCalcOnLoad', '1')
}

/**
 * Creates a new copy with only the selected sheet blocks and calculation flag changed.
 */
export async function fillTemplate(
  template: TemplateWorkbook, table: SheetTable, chart: ChartSummary,
  dataDestination: TemplateDestination, summaryDestination: TemplateDestination,
): Promise<Blob> {
  const sheets = new Map<string, { sheet: WorkbookSheet; blocks: TemplateBlock[] }>()
  const destinations = [
    { name: 'Combined data', destination: dataDestination, rows: combinedDataRows(table) },
    { name: 'Summary', destination: summaryDestination, rows: summaryRows(chart) },
  ]
  for (const { name, destination, rows } of destinations) {
    const sheet = template.sheets.find(item => item.id === destination.sheetId)
    const range = target(destination.start, rows.length, rows[0].length)
    if (!sheet || !range) throw new Error(name + '. ' + targetError)
    const entry = sheets.get(sheet.path) ?? { sheet, blocks: [] }
    if (entry.blocks.some(block => overlaps(block.range, range))) throw new Error('The combined data and summary destinations overlap. Choose separate cells.')
    entry.blocks.push({ range, rows })
    sheets.set(sheet.path, entry)
  }

  const replacements = new Map<string, string>()
  const serializer = new XMLSerializer()
  for (const [path, { sheet, blocks }] of sheets) {
    const original = workbookXml(await template.archive.read(path))
    fillWorksheet(original, sheet.name, blocks)
    replacements.set(path, serializer.serializeToString(original))
  }
  const workbook = template.document.cloneNode(true) as Document
  requestRecalculation(workbook)
  replacements.set(template.workbookPath, serializer.serializeToString(workbook))
  return template.archive.replace(replacements, excelMime)
}
