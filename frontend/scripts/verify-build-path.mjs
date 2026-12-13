import { existsSync, mkdtempSync, realpathSync, rmSync, symlinkSync } from 'node:fs'
import { join, relative, resolve } from 'node:path'
import { spawnSync } from 'node:child_process'

// Build from a real directory and a directory alias, as happens with Windows
// junctions or mapped drives. Output stays in this uniquely named test folder.
const root = realpathSync.native(process.cwd())
const cache = resolve(root, 'node_modules')
const temporary = mkdtempSync(join(cache, '.vite-path-check-'))
const insideCache = relative(cache, temporary)
if (!insideCache || insideCache.startsWith('..') || insideCache.includes('/') || insideCache.includes('\\')) throw new Error('Unexpected temporary directory')
const alias = join(temporary, 'frontend-link')
try {
  symlinkSync(root, alias, process.platform === 'win32' ? 'junction' : 'dir')
  for (const [name, cwd] of [['real', root], ['alias', alias], ['alias-repeat', alias]]) {
    const outDir = join(temporary, `dist-${name}`)
    const result = spawnSync(process.execPath, [join(root, 'node_modules/vite/bin/vite.js'), 'build', '--outDir', outDir, '--emptyOutDir'], { cwd, stdio: 'inherit' })
    if (result.error) throw result.error
    if (result.status !== 0 || !existsSync(join(outDir, 'index.html'))) throw new Error(`Build from ${name} did not produce index.html.`)
    console.log(`Build from ${name} succeeded.`)
  }
} finally {
  rmSync(temporary, { recursive: true, force: true })
}
