import { describe, expect, it } from 'vitest'
import { exportContent, parsePortable, portableFields, maxImportBytes } from './portable-catalog'
import type { Skill } from '../features/skills/SkillsPage'
import type { AgentConfiguration } from './catalogs'

const skill: Skill = { id: 'private-id', name: 'Review', description: 'Evidence', instructions: 'Check the evidence.', expectedOutput: 'Report', suggestedRoles: 'QA', active: true, version: 2, isBuiltIn: false, category: 'Testing', sourceUrl: 'https://example.com/skill', sourceRevision: 'abc', sourceLicense: 'MIT', sourceNotice: 'Copyright 2026 Example' }
const agent: AgentConfiguration = { agent: { id: 'private-id', name: 'Reviewer', description: 'Review', context: 'Context', scope: 'Scope', mustDo: 'Check', mustNotDo: 'Guess', allowedPaths: ['private/path'], isBuiltIn: false }, model: 'model', reasoningEffort: 'high' }

describe('portable catalog', () => {
  it('round trips skill fields and preserves attribution without identity or activation', () => {
    const fields = portableFields('skill', skill)
    const json = exportContent('skill', fields, 'json')
    expect(json).not.toContain('private-id')
    expect(json).not.toContain('active')
    expect(parsePortable('skill', json).fields).toEqual(fields)
    expect(parsePortable('skill', exportContent('skill', fields, 'md')).fields).toEqual(fields)
  })
  it('omits agent paths and warns that run scope applies', () => {
    const fields = portableFields('agent', agent)
    const json = exportContent('agent', fields, 'json')
    expect(json).not.toContain('private/path')
    expect(parsePortable('agent', json).fields).toEqual(fields)
    expect(parsePortable('agent', json).warnings.join(' ')).toContain('run’s scope')
  })
  it('preserves a non-Codex provider preference without exporting paths', () => {
    const fields = portableFields('agent', { ...agent, provider: 'anthropic-api', model: 'claude-sonnet-5-5', reasoningEffort: '' })
    const json = exportContent('agent', fields, 'json')
    expect(parsePortable('agent', json).fields.provider).toBe('anthropic-api')
    expect(json).not.toContain('private/path')
  })
  it('previews markdown and flags external dependencies without running them', () => {
    const preview = parsePortable('skill', '---\nname: Review\ndescription: Check work\nlicense: MIT\nsource: https://example.com/source\n---\n\nRun the script in scripts/check.sh')
    expect(preview.fields).toMatchObject({ name: 'Review', sourceLicense: 'MIT', sourceUrl: 'https://example.com/source', instructions: 'Run the script in scripts/check.sh' })
    expect(preview.warnings.join(' ')).toContain('not imported or run')
  })
  it('rejects unrecognized, oversized, malformed, and unsafe input without truncation', () => {
    const envelope = (data: object) => JSON.stringify({ format: 'd9-flow-skill', version: 1, data })
    expect(() => parsePortable('skill', envelope({ toString: 'unexpected' }))).toThrow('Unsupported field')
    expect(() => parsePortable('skill', envelope({ instructions: 'x'.repeat(3001) }))).toThrow('nothing was truncated')
    expect(() => parsePortable('skill', 'x'.repeat(maxImportBytes + 1))).toThrow('128 KB')
    expect(() => parsePortable('skill', '---\nname: broken')).toThrow('incomplete')
    expect(() => parsePortable('agent', envelope({ name: 'wrong kind' }))).toThrow('supported')
    expect(() => parsePortable('skill', envelope({ sourceUrl: 'https://user:secret@example.com' }))).toThrow('without credentials')
  })
})
