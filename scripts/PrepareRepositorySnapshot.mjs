import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import { mkdir, mkdtemp, realpath } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'

const execute = promisify(execFile)
const revisionPattern = /^(?:[0-9a-f]{40}|[0-9a-f]{64})$/

function gitCaller() {
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^GIT_/i.test(name)))
  const nullPath = process.platform === 'win32' ? 'NUL' : os.devNull
  Object.assign(env, { GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: nullPath, GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0', GIT_NO_REPLACE_OBJECTS: '1' })
  const git = process.platform === 'win32' ? 'git.exe' : 'git'
  return async args => (await execute(git, ['--no-optional-locks', '--no-pager', '-c', 'core.fsmonitor=false', '-c', `core.hooksPath=${nullPath}`, '-c', 'submodule.recurse=false', ...args], { env, timeout: 30000, maxBuffer: 1024 * 1024, windowsHide: true })).stdout
}

/** A point-in-time check; this is not a sandbox proof or authorization. */
export async function verifyPreparedRepositorySnapshot(workspace, revision) {
  if (!path.isAbsolute(workspace) || !revisionPattern.test(revision)) throw new Error('A workspace and full lowercase commit ID are required.')
  const actualPath = await realpath(workspace)
  const normalize = value => process.platform === 'win32' ? value.toLowerCase() : value
  if (normalize(actualPath) !== normalize(path.resolve(workspace))) throw new Error('The workspace path must not contain links.')
  const gitDir = await realpath(path.join(actualPath, '.git'))
  if (normalize(gitDir) !== normalize(path.join(actualPath, '.git'))) throw new Error('The checkout must own its Git directory.')
  const call = gitCaller()
  const root = await realpath((await call(['-C', actualPath, 'rev-parse', '--show-toplevel'])).trim())
  const commonDir = await realpath(path.resolve(actualPath, (await call(['-C', actualPath, 'rev-parse', '--git-common-dir'])).trim()))
  const actual = (await call(['-C', actualPath, 'rev-parse', '--verify', 'HEAD^{commit}'])).trim()
  const head = (await call(['-C', actualPath, 'rev-parse', '--verify', 'HEAD'])).trim()
  const branch = await call(['-C', actualPath, 'branch', '--show-current'])
  const remotes = await call(['-C', actualPath, 'remote'])
  const status = await call(['-C', actualPath, 'status', '--porcelain=v1', '--untracked-files=all', '--ignore-submodules=none'])
  const entries = await call(['-C', actualPath, 'ls-files', '--stage', '-z'])
  if (normalize(root) !== normalize(actualPath) || normalize(commonDir) !== normalize(gitDir) || actual !== revision || head !== revision || branch.trim() || remotes.trim() || status || entries.split('\0').some(entry => /^(?:120000|160000) /.test(entry))) throw new Error('The prepared checkout no longer matches the clean detached snapshot.')
  return { workspace: actualPath, startingRevision: actual }
}

/**
 * Prepares a detached copy in a caller-owned scratch directory. This function
 * does not establish process isolation or authorize an agent to use the copy.
 * The caller must provide a private, trusted scratch parent and enforce resource
 * limits and OS isolation before running any repository code or agent.
 * Failed workspaces are deliberately preserved for controlled cleanup.
 */
export async function prepareRepositorySnapshot({ source, scratchParent, branch, revision }) {
  if (!path.isAbsolute(source) || !path.isAbsolute(scratchParent) || !branch || branch.includes('\0') || branch.length > 256 || !revisionPattern.test(revision)) throw new Error('A repository, scratch directory, branch, and full lowercase commit ID are required.')
  const sourcePath = await realpath(source)
  const scratch = await realpath(scratchParent)
  const key = value => process.platform === 'win32' ? value.toLowerCase() : value
  const within = (child, parent) => key(child) === key(parent) || key(child).startsWith(key(parent + path.sep))
  if (within(sourcePath, scratch) || within(scratch, sourcePath)) throw new Error('The scratch directory must be separate from the source checkout.')

  const call = gitCaller()
  const inspectSource = async () => {
    const root = await realpath((await call(['-C', sourcePath, 'rev-parse', '--show-toplevel'])).trim())
    const actualBranch = (await call(['-C', sourcePath, 'symbolic-ref', '--quiet', '--short', 'HEAD'])).trim()
    const actualRevision = (await call(['-C', sourcePath, 'rev-parse', '--verify', 'HEAD^{commit}'])).trim()
    const changes = await call(['-C', sourcePath, 'status', '--porcelain=v1', '--untracked-files=all', '--ignore-submodules=none'])
    if (key(root) !== key(sourcePath) || actualBranch !== branch || actualRevision !== revision || changes) throw new Error('The source checkout must be clean and match the saved branch and commit.')
  }
  await inspectSource()
  const attempt = await mkdtemp(path.join(scratch, 'd9-checkout-'))
  const template = path.join(attempt, 'empty-template')
  const workspace = path.join(attempt, 'workspace')
  await mkdir(template)
  await call(['clone', '--no-local', '--no-hardlinks', '--no-checkout', `--template=${template}`, '--', sourcePath, workspace])
  await call(['-C', workspace, 'remote', 'remove', 'origin'])
  await call(['-C', workspace, 'checkout', '--detach', revision, '--'])
  const result = await verifyPreparedRepositorySnapshot(workspace, revision)
  await inspectSource()
  return result
}
