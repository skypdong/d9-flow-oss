import { describe, expect, it } from 'vitest'
import { applyRecipe, chartHtml, combineTables, makeRecipe, summarizeChart } from './chart-report'
import type { Cell, SheetTable } from './workbook'

const table: SheetTable = {
  columns: [{ id: 'A', name: 'Team' }, { id: 'B', name: 'Hours' }],
  rows: [
    new Map<string, Cell>([['A', 'Platform'], ['B', 4]]),
    new Map<string, Cell>([['A', 'Platform'], ['B', 2]]),
    new Map<string, Cell>([['A', 'Design'], ['B', -2]]),
    new Map<string, Cell>([['A', 'Design'], ['B', 'pending']]),
    new Map<string, Cell>([['A', 'Ops'], ['B', 0]]),
    new Map<string, Cell>([['B', 7]]),
  ],
}
const sum = { calculation: 'sum', groupId: 'A', valueId: 'B' } as const

describe('Excel chart reports', () => {
  it('counts rows with groups and sums only finite numeric cells, including signed values and zero', () => {
    const count = summarizeChart(table, { ...sum, calculation: 'count' })
    expect(count.bars.map(bar => [bar.label, bar.value])).toEqual([['Platform', 2], ['Design', 2], ['Ops', 1]])
    expect(count).toMatchObject({ included: 5, skipped: 1 })

    const total = summarizeChart(table, sum)
    expect(total).toMatchObject({ included: 4, skipped: 2 })
    expect(total.bars).toEqual([
      { label: 'Platform', value: 6, start: 25, width: 75 },
      { label: 'Design', value: -2, start: 0, width: 25 },
      { label: 'Ops', value: 0, start: 25, width: 0 },
    ])
  })

  it('applies a recipe by header name after reordering, and rejects missing or ambiguous matches', () => {
    const recipe = makeRecipe('Work items', table.columns, sum)
    const reordered = [{ id: 'A', name: 'Hours' }, { id: 'B', name: 'Team' }]
    expect(applyRecipe(reordered, recipe)).toEqual({ calculation: 'sum', groupId: 'B', valueId: 'A' })
    expect(() => applyRecipe(reordered.slice(1), recipe)).toThrow('“Hours”')
    expect(() => applyRecipe([...reordered, { id: 'C', name: 'Team' }], recipe)).toThrow('“Team”')
  })

  it('combines matching headers in either order and reports mismatched or duplicate columns', () => {
    const second: SheetTable = {
      columns: [{ id: 'A', name: 'Hours' }, { id: 'B', name: 'Team' }],
      rows: [new Map<string, Cell>([['A', 8], ['B', 'Design']])],
    }
    const first = { label: 'First workbook', table }
    const combined = combineTables(first, [{ label: 'Second workbook', table: second }])
    expect(combined.columns).toEqual(table.columns)
    expect(combined.rows).toHaveLength(7)
    expect(summarizeChart(combined, sum).bars.find(bar => bar.label === 'Design')?.value).toBe(6)
    expect(() => combineTables(first, [{
      label: 'Wrong workbook', table: { ...second, columns: [{ id: 'A', name: 'Points' }, { id: 'B', name: 'Team' }] },
    }])).toThrow('Wrong workbook has different column headers. Missing Hours, extra Points.')
    expect(() => combineTables(first, [{
      label: 'Duplicate workbook', table: { ...second, columns: [...second.columns, { id: 'C', name: 'Team' }] },
    }])).toThrow('Duplicate workbook has duplicate column headers.')
  })

  it('exports workbook-derived text as literal HTML text', () => {
    const chart = summarizeChart({
      columns: [{ id: 'A', name: '<Group>' }],
      rows: [new Map([['A', '<img src=x>&']])],
    }, { calculation: 'count', groupId: 'A', valueId: '' })
    const html = chartHtml(chart, [{ workbook: '<file>.xlsx', sheet: 'Views & reports' }])
    expect(html).toContain('Count rows by &lt;Group&gt;')
    expect(html).toContain('&lt;file&gt;.xlsx · Views &amp; reports')
    expect(html).toContain('&lt;img src=x&gt;&amp;')
    expect(html).not.toContain('<img')
  })
})
