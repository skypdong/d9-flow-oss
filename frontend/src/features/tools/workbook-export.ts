import { workbookArchive } from './workbook-zip'
import type { Cell, SheetTable } from './workbook'
import type { ChartSource, ChartSummary } from './chart-report'

export const excelMime = 'application/vnd.openxmlformats-officedocument.spreadsheetml.sheet'
const xmlHead = '<?xml version="1.0" encoding="UTF-8" standalone="yes"?>'
const nsOffice = 'http://schemas.openxmlformats.org/officeDocument/2006/relationships'
const nsPackage = 'http://schemas.openxmlformats.org/package/2006'
const nsSheet = 'http://schemas.openxmlformats.org/spreadsheetml/2006/main'
const nsDrawing = 'http://schemas.openxmlformats.org/drawingml/2006/main'
const nsAnchor = 'http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing'
const nsChart = 'http://schemas.openxmlformats.org/drawingml/2006/chart'
const dataSheet = 'Data'
const summarySheet = 'Summary'
const jiraSheet = 'Jira report'
const chartImagePart = 'jira-chart.png'
const emusPerPixel = 9525
export const chartImageMime = 'image/png'
export type JiraChartCapture = {
  reportTitle: string; chartTitle: string; sourceUrl: string; capturedAt: string
  image: Blob; width: number; height: number
}
export const excelDimensions = { rows: 1_048_576, columns: 16_384 }
const xmlEntities: Record<string, string> = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '\r': '&#13;' }
const columnAlphabet = 'ABCDEFGHIJKLMNOPQRSTUVWXYZ'

/**
 * Preserves literal Excel cell strings and escapes XML markup before packaging it.
 */
export function excelLiteral(value: string) {
  return value.replace(/_(?=x[0-9a-f]{4}_)/gi, '_x005F_')
    .replace(/[\u0000-\u0008\u000b\u000c\u000e-\u001f\ufffe\uffff]/g, char =>
      '_x' + char.charCodeAt(0).toString(16).toUpperCase().padStart(4, '0') + '_')
}

/**
 * Turns the encoded literal into XML character data for the standalone export.
 */
function spreadsheetText(value: string) {
  return excelLiteral(value).replace(/[&<>\r]/g, char => xmlEntities[char])
}

/**
 * Converts a zero-based output column ordinal into its Excel cell prefix.
 */
export function columnLetters(index: number) {
  let digits = ''
  for (let position = index + 1; position; position = Math.floor((position - 1) / columnAlphabet.length)) {
    digits = columnAlphabet[(position - 1) % columnAlphabet.length] + digits
  }
  return digits
}

/**
 * Writes typed cells. Text remains literal, including text that begins with an equals sign.
 */
function sheetCell(ref: string, value: Cell | undefined, heading: boolean) {
  if (value === undefined) return ''
  const style = heading ? ' s="1"' : ''
  if (typeof value === 'number') return '<c r="' + ref + '"' + style + '><v>' + value + '</v></c>'
  return '<c r="' + ref + '"' + style + ' t="inlineStr"><is><t xml:space="preserve">' + spreadsheetText(value) + '</t></is></c>'
}

/**
 * Builds a worksheet while preserving blank positions and formatting header rows.
 */
function sheetXml(rows: Array<Array<Cell | undefined>>, widths: Array<{ from: number; to: number; width: number }>, drawing = false) {
  const columns = widths.map(({ from, to, width }) => '<col min="' + from + '" max="' + to + '" width="' + width + '" customWidth="1"/>').join('')
  const body = rows.map((row, index) => {
    const number = index + 1
    const cells = row.map((value, column) => sheetCell(columnLetters(column) + number, value, index === 0 || drawing && index === 3 && column >= 3))
    return '<row r="' + number + '">' + cells.join('') + '</row>'
  }).join('')
  return xmlHead + '<worksheet xmlns="' + nsSheet + '" xmlns:r="' + nsOffice + '"><cols>' + columns +
    '</cols><sheetData>' + body + '</sheetData>' + (drawing ? '<drawing r:id="rId1"/>' : '') + '</worksheet>'
}

/**
 * Builds the series from the exact preview values and links it to the summary's cells.
 */
function chartXml(chart: ChartSummary) {
  const fields = chart.bars.map((bar, index) => '<c:pt idx="' + index + '"><c:v>' + spreadsheetText(bar.label) + '</c:v></c:pt>').join('')
  const values = chart.bars.map((bar, index) => '<c:pt idx="' + index + '"><c:v>' + bar.value + '</c:v></c:pt>').join('')
  const count = '<c:ptCount val="' + chart.bars.length + '"/>'
  const last = chart.bars.length + 1
  const title = '<c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>' + spreadsheetText(chart.title) +
    '</a:t></a:r></a:p></c:rich></c:tx><c:layout/><c:overlay val="0"/></c:title>'
  const categories = '<c:cat><c:strRef><c:f>' + summarySheet + '!$A$2:$A$' + last + '</c:f><c:strCache>' + count + fields + '</c:strCache></c:strRef></c:cat>'
  const seriesValues = '<c:val><c:numRef><c:f>' + summarySheet + '!$B$2:$B$' + last + '</c:f><c:numCache><c:formatCode>General</c:formatCode>' +
    count + values + '</c:numCache></c:numRef></c:val>'
  const series = '<c:ser><c:idx val="0"/><c:order val="0"/><c:tx><c:v>Value</c:v></c:tx>' + categories + seriesValues + '</c:ser>'
  const category = '<c:catAx><c:axId val="10"/><c:scaling><c:orientation val="maxMin"/></c:scaling><c:axPos val="l"/>' +
    '<c:tickLblPos val="low"/><c:crossAx val="20"/><c:crosses val="autoZero"/><c:auto val="1"/><c:lblAlgn val="ctr"/></c:catAx>'
  const metric = '<c:valAx><c:axId val="20"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:axPos val="b"/><c:majorGridlines/>' +
    '<c:tickLblPos val="nextTo"/><c:crossAx val="10"/><c:crosses val="max"/><c:crossBetween val="between"/></c:valAx>'
  return xmlHead + '<c:chartSpace xmlns:c="' + nsChart + '" xmlns:a="' + nsDrawing + '"><c:chart>' + title +
    '<c:plotArea><c:layout/><c:barChart><c:barDir val="bar"/><c:grouping val="clustered"/>' + series +
    '<c:axId val="10"/><c:axId val="20"/></c:barChart>' + category + metric + '</c:plotArea><c:plotVisOnly val="1"/></c:chart></c:chartSpace>'
}

/**
 * Positions the chart alongside the summary and stretches it for longer group lists.
 */
function drawingXml(groups: number) {
  const bottomRow = Math.max(22, groups + 7)
  return xmlHead + '<xdr:wsDr xmlns:xdr="' + nsAnchor + '" xmlns:a="' + nsDrawing + '" xmlns:c="' + nsChart + '" xmlns:r="' + nsOffice + '">' +
    '<xdr:twoCellAnchor><xdr:from><xdr:col>6</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>0</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>' +
    '<xdr:to><xdr:col>17</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>' + bottomRow + '</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:to>' +
    '<xdr:graphicFrame><xdr:nvGraphicFramePr><xdr:cNvPr id="2" name="Report chart"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>' +
    '<xdr:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/></xdr:xfrm><a:graphic><a:graphicData uri="' + nsChart + '">' +
    '<c:chart r:id="rId1"/></a:graphicData></a:graphic></xdr:graphicFrame><xdr:clientData/></xdr:twoCellAnchor></xdr:wsDr>'
}

/**
 * Describes internal package links. Targets and link kinds come from the fixed export manifest.
 */
function relationships(links: Array<[string, string]>) {
  return xmlHead + '<Relationships xmlns="' + nsPackage + '/relationships">' +
    links.map(([kind, target], index) => '<Relationship Id="rId' + (index + 1) + '" Type="' + nsOffice + '/' + kind + '" Target="' + target + '"/>').join('') +
    '</Relationships>'
}

const contentTypesStart = xmlHead + '<Types xmlns="' + nsPackage + '/content-types">' +
  '<Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/>'
const commonContentTypes =
  '<Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/>' +
  '<Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' +
  '<Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>' +
  '<Override PartName="/xl/drawings/drawing1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawing+xml"/>'
const contentTypes = contentTypesStart + commonContentTypes +
  '<Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>' +
  '<Override PartName="/xl/charts/chart1.xml" ContentType="application/vnd.openxmlformats-officedocument.drawingml.chart+xml"/></Types>'
const jiraContentTypes = contentTypesStart + '<Default Extension="png" ContentType="' + chartImageMime + '"/>' + commonContentTypes + '</Types>'

const styles = xmlHead + '<styleSheet xmlns="' + nsSheet + '"><fonts count="2"><font><sz val="11"/><name val="Calibri"/></font>' +
  '<font><b/><sz val="11"/><name val="Calibri"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill>' +
  '<fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders>' +
  '<cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs>' +
  '<cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/></cellXfs>' +
  '<cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>'

/**
 * Keeps the combined rows aligned in the same column order for both kinds of export.
 */
export function combinedDataRows(table: SheetTable) {
  return [table.columns.map(column => column.name), ...table.rows.map(row => table.columns.map(column => row.get(column.id)))]
}

/**
 * Produces output totals directly from the chart preview.
 */
export function summaryRows(chart: ChartSummary): Cell[][] {
  return [['Group', 'Value'], ...chart.bars.map(bar => [bar.label, bar.value])]
}

/**
 * Exports the selected data and preview as an editable two-sheet Excel workbook.
 */
export function chartWorkbook(table: SheetTable, chart: ChartSummary, sources: ChartSource[]): Promise<Blob> {
  if (table.columns.length > excelDimensions.columns || table.rows.length + 1 > excelDimensions.rows) throw new Error('The combined data exceeds Excel worksheet dimensions.')
  const data = combinedDataRows(table)
  const totals = summaryRows(chart)
  const notes: Cell[][] = [
    ['Rows included', chart.included], ['Rows skipped', chart.skipped], [],
    ['Workbook', 'Worksheet'], ...sources.map(source => [source.workbook, source.sheet]),
  ]
  const summary = Array.from({ length: Math.max(totals.length, notes.length) }, (_, index) => {
    const [group, value] = totals[index] ?? []
    const [label, detail] = notes[index] ?? []
    return [group, value, undefined, label, detail]
  })
  const workbook = xmlHead + '<workbook xmlns="' + nsSheet + '" xmlns:r="' + nsOffice + '"><bookViews><workbookView activeTab="1"/></bookViews><sheets>' +
    '<sheet name="' + dataSheet + '" sheetId="1" r:id="rId1"/><sheet name="' + summarySheet + '" sheetId="2" r:id="rId2"/></sheets></workbook>'
  return workbookArchive([
    ['[Content_Types].xml', contentTypes],
    ['_rels/.rels', relationships([['officeDocument', 'xl/workbook.xml']])],
    ['xl/workbook.xml', workbook],
    ['xl/_rels/workbook.xml.rels', relationships([['worksheet', 'worksheets/sheet1.xml'], ['worksheet', 'worksheets/sheet2.xml'], ['styles', 'styles.xml']])],
    ['xl/styles.xml', styles],
    ['xl/worksheets/sheet1.xml', sheetXml(data, [{ from: 1, to: table.columns.length, width: 22 }])],
    ['xl/worksheets/sheet2.xml', sheetXml(summary, [{ from: 1, to: 1, width: 26 }, { from: 2, to: 2, width: 16 },
      { from: 4, to: 4, width: 36 }, { from: 5, to: 5, width: 25 }], true)],
    ['xl/worksheets/_rels/sheet2.xml.rels', relationships([['drawing', '../drawings/drawing1.xml']])],
    ['xl/drawings/drawing1.xml', drawingXml(chart.bars.length)],
    ['xl/drawings/_rels/drawing1.xml.rels', relationships([['chart', '../charts/chart1.xml']])],
    ['xl/charts/chart1.xml', chartXml(chart)],
  ], excelMime)
}

/**
 * Positions the captured picture below the report details using its native aspect ratio.
 */
function pictureDrawing(width: number, height: number) {
  const extents = ' cx="' + width * emusPerPixel + '" cy="' + height * emusPerPixel + '"/>'
  return xmlHead + '<xdr:wsDr xmlns:xdr="' + nsAnchor + '" xmlns:a="' + nsDrawing + '" xmlns:r="' + nsOffice + '">' +
    '<xdr:oneCellAnchor><xdr:from><xdr:col>0</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>6</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:from>' +
    '<xdr:ext' + extents + '<xdr:pic><xdr:nvPicPr><xdr:cNvPr id="1" name="Jira chart"/><xdr:cNvPicPr/></xdr:nvPicPr>' +
    '<xdr:blipFill><a:blip r:embed="rId1"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill>' +
    '<xdr:spPr><a:xfrm><a:off x="0" y="0"/><a:ext' + extents +
    '</a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>' +
    '<xdr:clientData/></xdr:oneCellAnchor></xdr:wsDr>'
}

/**
 * Exports one captured chart and its provenance as a standalone Excel workbook.
 */
export function jiraReportWorkbook(capture: JiraChartCapture): Promise<Blob> {
  const workbook = xmlHead + '<workbook xmlns="' + nsSheet + '" xmlns:r="' + nsOffice + '"><sheets>' +
    '<sheet name="' + jiraSheet + '" sheetId="1" r:id="rId1"/></sheets></workbook>'
  const rows = [
    ['Jira report', capture.reportTitle], ['Chart', capture.chartTitle],
    ['Source URL', capture.sourceUrl], ['Captured (UTC)', capture.capturedAt],
  ]
  return workbookArchive([
    ['[Content_Types].xml', jiraContentTypes],
    ['_rels/.rels', relationships([['officeDocument', 'xl/workbook.xml']])],
    ['xl/workbook.xml', workbook],
    ['xl/_rels/workbook.xml.rels', relationships([['worksheet', 'worksheets/sheet1.xml'], ['styles', 'styles.xml']])],
    ['xl/styles.xml', styles],
    ['xl/worksheets/sheet1.xml', sheetXml(rows, [{ from: 1, to: 1, width: 22 }, { from: 2, to: 2, width: 70 }], true)],
    ['xl/worksheets/_rels/sheet1.xml.rels', relationships([['drawing', '../drawings/drawing1.xml']])],
    ['xl/drawings/drawing1.xml', pictureDrawing(capture.width, capture.height)],
    ['xl/drawings/_rels/drawing1.xml.rels', relationships([['image', '../media/' + chartImagePart]])],
    ['xl/media/' + chartImagePart, capture.image],
  ], excelMime)
}
