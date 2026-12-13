import { opendir, realpath, lstat, open } from 'node:fs/promises'
import path from 'node:path'

const skip = new Set(['node_modules', 'bin', 'obj', 'dist', 'build', 'target', 'vendor', 'packages', 'secrets', 'credentials'])
const maxEntries = 30000, maxRepositories = 200, maxManifests = 2000, maxBytes = 256 * 1024, maxDepth = 16, maxMilliseconds = 20000

/** Scan a user-selected root. Reads only package.json and .NET project files; never executes repository code. */
export async function scanWorkspace(root) {
  root = await realpath(root)
  const key = value => process.platform === 'win32' ? value.toLowerCase() : value
  const within = value => key(value) === key(root) || key(value).startsWith(key(root + path.sep))
  const pending = [{ dir: root, depth: 0 }], repositories = [], manifests = []
  let entries = 0, partial = false
  const deadline = Date.now() + maxMilliseconds
  while (pending.length) {
    const { dir, depth } = pending.pop()
    if (Date.now() > deadline || entries >= maxEntries) { partial = true; break }
    try {
      const actual = await realpath(dir)
      if (!within(actual) || key(actual) !== key(dir)) { partial = true; continue }
      const folder = await opendir(dir)
      for await (const item of folder) {
        if (++entries > maxEntries || Date.now() > deadline) { partial = true; break }
        if (item.name.toLowerCase() === '.git' && (item.isDirectory() || item.isFile())) {
          if (repositories.length < maxRepositories) repositories.push(dir)
          else partial = true
          continue
        }
        if (item.isSymbolicLink()) { partial = true; continue }
        if (item.name.startsWith('.') || skip.has(item.name.toLowerCase())) continue
        const full = path.join(dir, item.name)
        if (item.isDirectory()) {
          if (depth < maxDepth) pending.push({ dir: full, depth: depth + 1 })
          else partial = true
        } else if (item.isFile() && (item.name.toLowerCase() === 'package.json' || /\.(csproj|fsproj|vbproj)$/i.test(item.name))) {
          if (manifests.length < maxManifests) manifests.push(full)
          else partial = true
        }
      }
    } catch { partial = true }
  }
  repositories.sort((a, b) => a.localeCompare(b))
  const owner = file => repositories.filter(repo => key(file).startsWith(key(repo + path.sep))).sort((a, b) => b.length - a.length)[0]
  const data = []
  for (const file of manifests) {
    if (Date.now() > deadline) { partial = true; break }
    const repo = owner(file)
    if (!repo) continue
    try {
      if (key(await realpath(file)) !== key(file)) { partial = true; continue }
      const info = await lstat(file)
      if (!info.isFile() || info.size > maxBytes) { partial = true; continue }
      const handle = await open(file, 'r')
      let content
      try { const buffer = Buffer.alloc(info.size + 1); const { bytesRead } = await handle.read(buffer, 0, buffer.length, 0); if (bytesRead > maxBytes) { partial = true; continue }; content = buffer.subarray(0, bytesRead).toString('utf8') } finally { await handle.close() }
      if (path.basename(file).toLowerCase() === 'package.json') {
        const json = JSON.parse(content)
        const refs = ['dependencies', 'devDependencies', 'peerDependencies', 'optionalDependencies'].flatMap(field => json[field] && typeof json[field] === 'object' && !Array.isArray(json[field]) ? Object.keys(json[field]).filter(name => name.length <= 256).map(name => ({ name, field })) : [])
        data.push({ file, repo, name: typeof json.name === 'string' && json.name.length <= 256 ? json.name : '', refs })
      } else {
        const refs = [...content.replace(/<!--[\s\S]*?-->/g, '').matchAll(/<ProjectReference\b[^>]*\bInclude\s*=\s*["']([^"']+)["']/gi)].map(match => match[1]).filter(ref => ref.length <= 512)
        data.push({ file, repo, refs })
      }
    } catch { partial = true }
  }
  const packageOwners = new Map()
  for (const item of data) if (item.name) {
    const owners = packageOwners.get(item.name) || new Set(); owners.add(item.repo); packageOwners.set(item.name, owners)
  }
  const edges = new Map()
  function add(source, target, file, detail) {
    if (!target || source === target) return
    const id = source + '\0' + target
    if (!edges.has(id) && edges.size >= 500) { partial = true; return }
    const edge = edges.get(id) || { source: path.relative(root, source) || '.', target: path.relative(root, target) || '.', evidence: [] }
    if (edge.evidence.length < 5) edge.evidence.push({ file: path.relative(root, file).split(path.sep).join('/'), detail })
    else partial = true
    edges.set(id, edge)
  }
  for (const item of data) {
    if (item.name !== undefined) {
      for (const ref of item.refs) { const matches = packageOwners.get(ref.name); if (matches?.size === 1) add(item.repo, [...matches][0], item.file, `${ref.field}: ${ref.name}`) }
    } else for (const ref of item.refs) {
      if (ref.includes('$(') || path.isAbsolute(ref) || /^[A-Za-z]:/.test(ref)) continue
      const target = path.resolve(path.dirname(item.file), ref.replace(/[\\/]/g, path.sep))
      if (within(target) && data.some(candidate => key(candidate.file) === key(target))) add(item.repo, owner(target), item.file, 'ProjectReference: ' + ref)
    }
  }
  return { root, repositories: repositories.map(repo => ({ id: path.relative(root, repo) || '.', name: path.basename(repo), path: path.relative(root, repo) || '.' })), relationships: [...edges.values()], partial }
}
