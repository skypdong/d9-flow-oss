import type { WorkspaceScan } from '../../lib/repository-helper'

type BrowserDirectory = FileSystemDirectoryHandle & { values(): AsyncIterableIterator<FileSystemHandle> }
type DirectoryPicker = Window & { showDirectoryPicker?: (options: { mode: 'read' }) => Promise<BrowserDirectory> }
const skip = new Set(['node_modules', 'bin', 'obj', 'dist', 'build', 'target', 'vendor', 'packages', 'secrets', 'credentials'])
const limits = { entries: 30000, repositories: 200, manifests: 2000, bytes: 256 * 1024, depth: 16, milliseconds: 20000, edges: 500 }

export async function chooseBrowserFolder(): Promise<BrowserDirectory | null> {
  const picker = (window as DirectoryPicker).showDirectoryPicker
  if (!picker) throw new Error('This browser does not support folder selection. Open d9 Flow in a current version of Chrome or Edge.')
  try { return await picker.call(window, { mode: 'read' }) }
  catch (error) { if (error instanceof DOMException && error.name === 'AbortError') return null; throw error }
}

/** Only normal absolute Windows drive paths are accepted as user-supplied display metadata. */
export function validManualWindowsPath(value: string): boolean {
  return new TextEncoder().encode(value).length <= 4096
    && /^[a-zA-Z]:\\(?:[^\\/:*?"<>|\x00-\x1f\x7f-\x9f]+(?:\\[^\\/:*?"<>|\x00-\x1f\x7f-\x9f]+)*)?$/.test(value)
    && value.slice(3).split('\\').every(part => !part || (part !== '.' && part !== '..' && !/[ .]$/.test(part)))
}

export function pathMatchesFolder(value: string, name: string): boolean {
  if (!validManualWindowsPath(value)) return false
  return (value.endsWith('\\') ? value.slice(0, -1) : value).split('\\').at(-1)?.toLocaleLowerCase() === name.toLocaleLowerCase()
}

type Manifest = { file: string; repo: string; name?: string; refs: { name: string; field: string }[] }
function resolveRelative(base: string, value: string): string | null {
  if (/^(?:[a-z]:|[\\/])|\$\(/i.test(value)) return null
  const parts = base.split('/').filter(Boolean)
  for (const part of value.replaceAll('\\', '/').split('/')) {
    if (!part || part === '.') continue
    if (part === '..') { if (!parts.length) return null; parts.pop() } else parts.push(part)
  }
  return parts.join('/')
}

/** Inspect only selected directory entries and bounded project files; never execute project content. */
export async function scanBrowserWorkspace(root: BrowserDirectory): Promise<WorkspaceScan> {
  const pending = [{ handle: root, path: '', depth: 0 }], repositories: string[] = [], files: { handle: FileSystemFileHandle; path: string }[] = []
  const deadline = Date.now() + limits.milliseconds
  let entries = 0, partial = false
  while (pending.length) {
    if (Date.now() > deadline || entries >= limits.entries) { partial = true; break }
    const current = pending.pop()!
    try {
      for await (const item of current.handle.values()) {
        if (++entries > limits.entries || Date.now() > deadline) { partial = true; break }
        const name = item.name, relative = current.path ? `${current.path}/${name}` : name
        if (name.toLowerCase() === '.git') {
          if (repositories.length < limits.repositories) repositories.push(current.path)
          else partial = true
        } else if (name.startsWith('.') || skip.has(name.toLowerCase())) continue
        else if (item.kind === 'directory') {
          if (current.depth < limits.depth) pending.push({ handle: item as BrowserDirectory, path: relative, depth: current.depth + 1 })
          else partial = true
        } else if (item.kind === 'file' && (name.toLowerCase() === 'package.json' || /\.(csproj|fsproj|vbproj)$/i.test(name))) {
          if (files.length < limits.manifests) files.push({ handle: item as FileSystemFileHandle, path: relative })
          else partial = true
        }
      }
    } catch { partial = true }
  }
  repositories.sort((a, b) => a.localeCompare(b))
  const owner = (file: string) => repositories.filter(repo => !repo || file.startsWith(repo + '/')).sort((a, b) => b.length - a.length)[0]
  const manifests: Manifest[] = []
  for (const entry of files) {
    if (Date.now() > deadline) { partial = true; break }
    const repo = owner(entry.path)
    if (repo === undefined) continue
    try {
      const file = await entry.handle.getFile()
      if (file.size > limits.bytes) { partial = true; continue }
      const content = await file.text()
      if (entry.path.toLowerCase().endsWith('/package.json') || entry.path.toLowerCase() === 'package.json') {
        const json = JSON.parse(content) as Record<string, unknown>
        const refs = ['dependencies', 'devDependencies', 'peerDependencies', 'optionalDependencies'].flatMap(field => {
          const value = json[field]
          return value && typeof value === 'object' && !Array.isArray(value) ? Object.keys(value).filter(name => name.length <= 256).map(name => ({ name, field })) : []
        })
        manifests.push({ file: entry.path, repo, name: typeof json.name === 'string' && json.name.length <= 256 ? json.name : '', refs })
      } else {
        const refs = [...content.replace(/<!--[\s\S]*?-->/g, '').matchAll(/<ProjectReference\b[^>]*\bInclude\s*=\s*["']([^"']+)["']/gi)].map(match => match[1]).filter(value => value.length <= 512).map(name => ({ name, field: 'ProjectReference' }))
        manifests.push({ file: entry.path, repo, refs })
      }
    } catch { partial = true }
  }
  const packageOwners = new Map<string, Set<string>>()
  for (const item of manifests) if (item.name) { const owners = packageOwners.get(item.name) || new Set<string>(); owners.add(item.repo); packageOwners.set(item.name, owners) }
  const edges = new Map<string, WorkspaceScan['relationships'][number]>()
  function add(source: string, target: string | undefined, file: string, detail: string) {
    if (target === undefined || source === target) return
    const key = `${source}\0${target}`
    if (!edges.has(key) && edges.size >= limits.edges) { partial = true; return }
    const edge = edges.get(key) || { source: source || '.', target: target || '.', evidence: [] }
    if (edge.evidence.length < 5) edge.evidence.push({ file, detail }); else partial = true
    edges.set(key, edge)
  }
  for (const item of manifests) for (const ref of item.refs) {
    if (item.name !== undefined) { const owners = packageOwners.get(ref.name); if (owners?.size === 1) add(item.repo, [...owners][0], item.file, `${ref.field}: ${ref.name}`) }
    else {
      const target = resolveRelative(item.file.includes('/') ? item.file.slice(0, item.file.lastIndexOf('/')) : '', ref.name)
      const match = target && manifests.find(candidate => candidate.file.toLocaleLowerCase() === target.toLocaleLowerCase())
      if (match) add(item.repo, match.repo, item.file, `ProjectReference: ${ref.name}`)
    }
  }
  return { root: root.name, repositories: repositories.map(repo => ({ id: repo || '.', name: repo.split('/').at(-1) || root.name, path: repo || '.' })), relationships: [...edges.values()], partial }
}
