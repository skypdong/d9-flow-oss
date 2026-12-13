import test from 'node:test'
import assert from 'node:assert/strict'
import { execFileSync } from 'node:child_process'
import { mkdtemp, mkdir, readFile, rm, writeFile } from 'node:fs/promises'
import os from 'node:os'
import path from 'node:path'
import { prepareRepositorySnapshot, verifyPreparedRepositorySnapshot } from './PrepareRepositorySnapshot.mjs'

const git = process.platform === 'win32' ? 'git.exe' : 'git'
function run(args) { return execFileSync(git, args, { encoding: 'utf8', env: { ...process.env, GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: process.platform === 'win32' ? 'NUL' : os.devNull, GIT_TERMINAL_PROMPT: '0' }, windowsHide: true }).trim() }

test('creates a clean detached copy without altering the selected checkout', async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), 'd9-snapshot-test-'))
  try {
    const source = path.join(root, 'source'), scratchParent = path.join(root, 'scratch')
    await mkdir(source); await mkdir(scratchParent)
    run(['init', '-q', source])
    await writeFile(path.join(source, 'file.txt'), 'original')
    run(['-C', source, 'add', 'file.txt'])
    run(['-C', source, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '-qm', 'fixture'])
    const branch = run(['-C', source, 'branch', '--show-current'])
    const revision = run(['-C', source, 'rev-parse', 'HEAD'])
    const result = await prepareRepositorySnapshot({ source, scratchParent, branch, revision })
    assert.equal(result.startingRevision, revision)
    assert.equal(await readFile(path.join(result.workspace, 'file.txt'), 'utf8'), 'original')
    assert.equal(run(['-C', result.workspace, 'rev-parse', 'HEAD']), revision)
    assert.equal(run(['-C', result.workspace, 'branch', '--show-current']), '')
    assert.equal(run(['-C', result.workspace, 'remote']), '')
    assert.deepEqual(await verifyPreparedRepositorySnapshot(result.workspace, revision), result)
    await writeFile(path.join(result.workspace, 'file.txt'), 'changed in scratch')
    await assert.rejects(verifyPreparedRepositorySnapshot(result.workspace, revision))
    assert.equal(await readFile(path.join(source, 'file.txt'), 'utf8'), 'original')
    await assert.rejects(prepareRepositorySnapshot({ source, scratchParent, branch: 'wrong', revision }))
    await assert.rejects(prepareRepositorySnapshot({ source, scratchParent, branch, revision: 'main' }))
    await assert.rejects(prepareRepositorySnapshot({ source, scratchParent: source, branch, revision }))
    await writeFile(path.join(source, 'untracked.txt'), 'untracked')
    await assert.rejects(prepareRepositorySnapshot({ source, scratchParent, branch, revision }))
  } finally { await rm(root, { recursive: true, force: true }) }
})

test('refuses a committed symbolic link in the prepared snapshot', async () => {
  const root = await mkdtemp(path.join(os.tmpdir(), 'd9-snapshot-link-'))
  try {
    const source = path.join(root, 'source'), scratchParent = path.join(root, 'scratch')
    await mkdir(source); await mkdir(scratchParent)
    run(['init', '-q', source])
    const blob = run(['-C', source, 'hash-object', '-w', '--stdin'])
    run(['-C', source, 'update-index', '--add', '--cacheinfo', `120000,${blob},link`])
    run(['-C', source, '-c', 'user.name=Fixture', '-c', 'user.email=fixture@example.invalid', 'commit', '-qm', 'link fixture'])
    // Materialize the committed index in the source before checking cleanliness.
    run(['-C', source, 'checkout', '--', 'link'])
    const branch = run(['-C', source, 'branch', '--show-current'])
    const revision = run(['-C', source, 'rev-parse', 'HEAD'])
    await assert.rejects(prepareRepositorySnapshot({ source, scratchParent, branch, revision }))
  } finally { await rm(root, { recursive: true, force: true }) }
})
