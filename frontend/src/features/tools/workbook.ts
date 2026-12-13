import { openWorkbookParts } from './workbook-zip'

export type Cell = string | number
export type Column = { id: string; name: string }
export type SheetTable = { columns: Column[]; rows: ReadonlyMap<string, Cell>[] }
type SheetInfo = { id: string; name: string }
export type WorkbookSheet = SheetInfo & { path: string }
export type Workbook = { name: string; sheets: SheetInfo[]; readSheet: (id: string) => Promise<SheetTable> }
type Relationship = { id: string; kind: string; path: string }

const invalidXml = 'This Excel workbook has an unsupported worksheet structure.'
const packageOrigin = 'https://workbook.invalid'
const rootRelationships = '_rels/.rels'
const worksheetRowLimit = 25_000
const integer = /^\d+$/
const numeric = /^[+-]?(?:\d+(?:\.\d*)?|\.\d+)(?:[eE][+-]?\d+)?$/

/**
 * Parses spreadsheet XML as data and keeps document types outside the supported format.
 */
export function workbookXml(text: string): Document {
  if (/<!DOCTYPE/i.test(text)) throw new Error(invalidXml)
  const document = new DOMParser().parseFromString(text, 'application/xml')
  if (document.getElementsByTagNameNS('*', 'parsererror').length) throw new Error(invalidXml)
  return document
}

/**
 * Reads only immediate spreadsheet children, regardless of the workbook's XML prefix.
 */
function children(element: Document | Element, name: string) {
  return Array.from(element.children).filter(child => child.localName === name)
}

/**
 * Resolves internal workbook references to ZIP entries without making network requests.
 */
function relationships(document: Document, base: string): Relationship[] {
  return children(document.documentElement, 'Relationship').flatMap(item => {
    const id = item.getAttribute('Id')
    const kind = item.getAttribute('Type')?.split('/').pop()
    const target = item.getAttribute('Target')
    if (!id || !kind || !target || item.getAttribute('TargetMode') === 'External') return []
    const url = new URL(target, packageOrigin + '/' + base)
    if (url.origin !== packageOrigin || url.hash || url.search) return []
    return [{ id, kind, path: decodeURIComponent(url.pathname.slice(1)) }]
  })
}

/**
 * Resolves the relationships part for a regular workbook part path.
 */
function relationPart(path: string) {
  const separator = path.lastIndexOf('/') + 1
  return path.slice(0, separator) + '_rels/' + path.slice(separator) + '.rels'
}

/**
 * Reads plain and rich cell text, excluding optional phonetic annotations.
 */
function cellText(element: Element) {
  return Array.from(element.children).map(item => {
    if (item.localName === 't') return item.textContent
    if (item.localName === 'r') return children(item, 't').map(text => text.textContent).join('')
    return ''
  }).join('')
}

/**
 * Uses stored cell values and cached formula results, leaving errors and blanks empty.
 */
function cellValue(cell: Element, strings: string[]): Cell | undefined {
  const type = cell.getAttribute('t')
  if (type === 'inlineStr') {
    const body = children(cell, 'is')[0]
    return body && cellText(body)
  }
  const raw = children(cell, 'v')[0]?.textContent ?? ''
  if (!raw || type === 'e') return undefined
  if (type === 's') {
    if (!integer.test(raw) || strings[Number(raw)] === undefined) throw new Error(invalidXml)
    return strings[Number(raw)]
  }
  if (type === 'b') return raw === '1' ? 'TRUE' : 'FALSE'
  if (type === 'str' || type === 'd') return raw
  const value = Number(raw)
  return numeric.test(raw) && Number.isFinite(value) ? value : undefined
}

/**
 * Uses the first non-empty worksheet row as headers and preserves sparse column positions.
 */
function readTable(document: Document, strings: string[]): SheetTable {
  const sheetData = children(document.documentElement, 'sheetData')[0]
  const table: SheetTable = { columns: [], rows: [] }
  if (!sheetData) return table
  const rows = children(sheetData, 'row')
  if (rows.length > worksheetRowLimit) throw new Error('Choose a worksheet with up to 25,000 rows for the chart.')
  for (const row of rows) {
    const values = new Map<string, Cell>()
    for (const cell of children(row, 'c')) {
      const value = cellValue(cell, strings)
      if (value === undefined || value === '') continue
      const id = /^([A-Z]{1,3})[1-9]\d*$/.exec(cell.getAttribute('r') ?? '')?.[1]
      if (!id || values.has(id)) throw new Error(invalidXml)
      values.set(id, value)
    }
    if (!values.size) continue
    if (table.columns.length) table.rows.push(values)
    else table.columns = [...values].flatMap(([id, value]) => {
      const name = String(value).trim()
      return name ? [{ id, name }] : []
    })
  }
  return table
}

/**
 * Resolves the workbook and its worksheet paths without opening worksheet data.
 */
export async function openWorkbookDocument(file: File) {
  if (!file.name.toLowerCase().endsWith('.xlsx')) throw new Error('Choose an Excel workbook with an .xlsx extension.')
  const archive = await openWorkbookParts(file)
  const { read } = archive
  const main = relationships(workbookXml(await read(rootRelationships)), '').find(item => item.kind === 'officeDocument')
  if (!main) throw new Error(invalidXml)
  const [definition, relationXml] = await Promise.all([read(main.path), read(relationPart(main.path))])
  const relations = relationships(workbookXml(relationXml), main.path)
  const linked = new Map(relations.filter(item => item.kind === 'worksheet').map(item => [item.id, item.path]))
  const document = workbookXml(definition)
  const sheets: WorkbookSheet[] = Array.from(document.getElementsByTagNameNS('*', 'sheet')).flatMap(sheet => {
    const name = sheet.getAttribute('name')
    const id = Array.from(sheet.attributes).find(attribute => attribute.localName === 'id' && attribute.namespaceURI)?.value
    const path = id && linked.get(id)
    return id && name && path ? [{ id, name, path }] : []
  })
  if (!sheets.length) throw new Error('No readable worksheets were found in this Excel workbook.')
  return { archive, document, workbookPath: main.path, relations, sheets }
}

/**
 * Opens the source workbook and delays worksheet parsing until the user requests a sheet.
 */
export async function openWorkbook(file: File): Promise<Workbook> {
  const { archive, relations, sheets } = await openWorkbookDocument(file)
  const shared = relations.find(item => item.kind === 'sharedStrings')
  const strings = shared ? children(workbookXml(await archive.read(shared.path)).documentElement, 'si').map(cellText) : []
  return {
    name: file.name,
    sheets,
    readSheet: async id => {
      const path = sheets.find(sheet => sheet.id === id)?.path
      if (!path) throw new Error('Choose a worksheet from this workbook.')
      return readTable(workbookXml(await archive.read(path)), strings)
    },
  }
}
