import { execFile } from 'node:child_process'
import { promisify } from 'node:util'
import path from 'node:path'
import { realpath } from 'node:fs/promises'

const execute = promisify(execFile)

/** A point-in-time, read-only observation. It is not an execution or handoff receipt. */
export async function verifyRepositoryCheckout(folder, branch, revision, run = execute) {
  if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/i.test(revision)) return { status: 'unverified', reason: 'Use a full Git commit ID as the starting revision.' }
  const env = Object.fromEntries(Object.entries(process.env).filter(([name]) => !/^GIT_/i.test(name)))
  Object.assign(env, { GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: 'NUL', GIT_TERMINAL_PROMPT: '0', GIT_OPTIONAL_LOCKS: '0', GIT_NO_REPLACE_OBJECTS: '1' })
  const args = ['--no-optional-locks', '--no-pager', '-c', 'core.fsmonitor=false', '-c', 'core.hooksPath=NUL', '-c', 'core.untrackedCache=false', '-c', 'submodule.recurse=false', '-C', folder]
  const call = async extra => (await run('git.exe', [...args, ...extra], { env, cwd: folder, timeout: 5000, maxBuffer: 64 * 1024, windowsHide: true })).stdout.trim()
  try {
    const root = await realpath(await call(['rev-parse', '--show-toplevel']))
    if (root.toLowerCase() !== folder.toLowerCase()) return { status: 'unverified', reason: 'Select the repository root, not a parent or subfolder.' }
    const actualBranch = await call(['symbolic-ref', '--quiet', '--short', 'HEAD'])
    const commit = await call(['rev-parse', '--verify', 'HEAD^{commit}'])
    if (!/^(?:[0-9a-f]{40}|[0-9a-f]{64})$/i.test(commit)) return { status: 'unverified', reason: 'Git did not return a full commit ID.' }
    if (actualBranch !== branch || commit.toLowerCase() !== revision.toLowerCase()) return { status: 'mismatch', reason: 'The checked-out branch or commit does not match the saved run.' }
    const changes = await call(['status', '--porcelain=v1', '--untracked-files=all', '--ignore-submodules=none'])
    if (changes) return { status: 'dirty', reason: 'The working tree has tracked, untracked, or submodule changes.' }
    return { status: 'matched', reason: 'The selected checkout matched the saved branch and commit and had no reported changes at the time of this check.' }
  } catch {
    return { status: 'unverified', reason: 'Git could not verify this checkout. Check Git, repository access, and whether HEAD is attached to a branch.' }
  }
}
