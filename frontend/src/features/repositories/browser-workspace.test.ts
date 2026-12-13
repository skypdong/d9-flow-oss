import { describe, expect, it } from 'vitest'
import { pathMatchesFolder, scanBrowserWorkspace, validManualWindowsPath } from './browser-workspace'

type Entry = { name: string; kind: 'file' | 'directory'; values?: () => AsyncGenerator<Entry>; getFile?: () => Promise<File> }
function file(name: string, contents: string): Entry { return { name, kind: 'file', getFile: async () => new File([contents], name) } }
function directory(name: string, entries: Entry[], fail = false): Entry {
  return { name, kind: 'directory', async *values() { if (fail) throw new Error('unavailable'); yield* entries } }
}
const git = () => directory('.git', [])
const scan = (root: Entry) => scanBrowserWorkspace(root as unknown as Parameters<typeof scanBrowserWorkspace>[0])

describe('browser workspace scan', () => {
  it('discovers repositories and evidence without reading Git contents', async () => {
    const root = directory('TFS', [
      directory('web', [git(), file('package.json', JSON.stringify({ name: 'web', dependencies: { shared: '1' } })), file('web.csproj', '<ProjectReference Include="..\\shared\\shared.csproj" />')]),
      directory('shared', [git(), file('package.json', JSON.stringify({ name: 'shared' })), file('shared.csproj', '<Project />')]),
      directory('isolated', [git()]), directory('node_modules', [directory('ignored', [git()])]),
    ])
    const result = await scan(root)
    expect(result.repositories.map(repo => repo.id)).toEqual(['isolated', 'shared', 'web'])
    expect(result.relationships).toEqual([{ source: 'web', target: 'shared', evidence: [
      { file: 'web/package.json', detail: 'dependencies: shared' }, { file: 'web/web.csproj', detail: 'ProjectReference: ..\\shared\\shared.csproj' },
    ] }])
    expect(result.partial).toBe(false)
  })
  it('reports unreadable or oversized files and avoids ambiguous dependencies', async () => {
    const result = await scan(directory('TFS', [
      directory('first', [git(), file('package.json', '{"name":"shared"}')]),
      directory('second', [git(), file('package.json', '{"name":"shared"}')]),
      directory('consumer', [git(), file('package.json', '{"dependencies":{"shared":"1"}}'), file('large.csproj', 'x'.repeat(256 * 1024 + 1))]),
      directory('denied', [], true),
    ]))
    expect(result.relationships).toHaveLength(0)
    expect(result.partial).toBe(true)
  })
  it('accepts only explicit ordinary Windows paths and checks the chosen name', () => {
    expect(validManualWindowsPath('C:\\TFS\\web')).toBe(true)
    for (const path of ['relative', '\\\\server\\share', 'C:\\TFS\\..\\web', 'C:\\TFS\\bad.']) expect(validManualWindowsPath(path)).toBe(false)
    expect(pathMatchesFolder('C:\\TFS', 'tfs')).toBe(true)
    expect(pathMatchesFolder('C:\\Other', 'TFS')).toBe(false)
  })
})
