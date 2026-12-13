import type { AgentConfiguration } from './catalogs'
import type { Skill } from '../features/skills/SkillsPage'

export const maxImportBytes = 128 * 1024
type Kind = 'skill' | 'agent'
type Fields = Record<string, string>
export type ImportPreview = { kind: Kind; fields: Fields; warnings: string[] }
const limits: Record<Kind, Record<string, number>> = {
  skill: { name: 120, description: 500, instructions: 3000, expectedOutput: 1000, suggestedRoles: 200, category: 80, sourceUrl: 500, sourceRevision: 64, sourceLicense: 80, sourceNotice: 2500 },
  agent: { name: 120, description: 40000, context: 40000, scope: 40000, mustDo: 40000, mustNotDo: 40000, model: 200, reasoningEffort: 100, provider: 40 },
}

function checkFields(kind: Kind, value: unknown): Fields {
  if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('The file must contain a single object of fields.')
  const object = value as Record<string, unknown>
  const fields: Fields = {}
  for (const [key, item] of Object.entries(object)) {
    if (!Object.hasOwn(limits[kind], key)) throw new Error(`Unsupported field: ${key}. Remove it and review the import again.`)
    if (typeof item !== 'string') throw new Error(`${key} must be text.`)
    if (item.length > limits[kind][key]) throw new Error(`${key} exceeds the ${limits[kind][key]} character limit. Shorten it before importing; nothing was truncated.`)
    if (/[\u0000-\u0008\u000b-\u001f\u007f]/.test(item)) throw new Error(`${key} contains unsupported control characters.`)
    fields[key] = item
  }
  if (kind === 'skill' && fields.sourceUrl) {
    try { const url = new URL(fields.sourceUrl); if (url.protocol !== 'https:' || url.username || url.password) throw new Error() }
    catch { throw new Error('The source URL must be an HTTPS URL without credentials, or be removed.') }
  }
  return fields
}

/** Parse a narrow safe subset of Agent Skills frontmatter; unsupported metadata stays visible as a warning. */
function markdown(content: string): { name: string; description: string; license: string; source: string; metadata: Fields; body: string; warnings: string[] } {
  let body = content.trim(), name = '', description = '', license = '', source = ''
  const warnings: string[] = []
  const metadata: Fields = {}
  const seen = new Set<string>()
  if (/^---\s*\r?\n/.test(body)) {
    const end = body.match(/^---\s*\r?\n([\s\S]*?)\r?\n---(?:\r?\n|$)/)
    if (!end) throw new Error('Markdown frontmatter is incomplete. Close it with a line containing --- before importing.')
    for (const line of end[1].split(/\r?\n/)) {
      if (!line.trim() || /^\s*#/.test(line)) continue
      const match = /^(name|description|license|source|category|expectedOutput|suggestedRoles|sourceRevision|sourceNotice):\s*(.*?)\s*$/.exec(line)
      if (!match || /^[>|]/.test(match[2])) { warnings.push('Some frontmatter was not imported. Review the original metadata and any dependencies.'); continue }
      if (seen.has(match[1])) throw new Error(`Duplicate frontmatter field: ${match[1]}.`)
      seen.add(match[1])
      let value = match[2]
      if (value.startsWith('"')) { try { value = JSON.parse(value) as string } catch { throw new Error('A quoted frontmatter value is invalid.') } }
      else if (value.startsWith("'") && value.endsWith("'")) value = value.slice(1, -1).replace(/''/g, "'")
      if (typeof value !== 'string') throw new Error('Frontmatter values must be text.')
      if (match[1] === 'name') name = value
      else if (match[1] === 'description') description = value
      else if (match[1] === 'license') license = value
      else if (match[1] === 'source') source = value
      else metadata[match[1]] = value
    }
    body = body.slice(end[0].length).trim()
  }
  const heading = /^#\s+(.+)$/m.exec(body)
  if (!name && heading) name = heading[1].trim()
  if (/\b(scripts?\/|references?\/|assets?\/|allowed-tools|mcp|install|execute|run\s+(?:the\s+)?(?:script|command))\b/i.test(content)) warnings.push('This content may depend on scripts, tools, references, or external services. They are not imported or run; inspect the original before using it.')
  return { name, description, license, source, metadata, body, warnings: [...new Set(warnings)] }
}

export function parsePortable(kind: Kind, content: string): ImportPreview {
  if (new TextEncoder().encode(content).length > maxImportBytes) throw new Error('Import exceeds 128 KB. Choose a smaller text file.')
  if (!content.trim()) throw new Error('Paste text or choose a file first.')
  const warnings: string[] = []
  let fields: Fields
  if (content.trimStart().startsWith('{') || content.trimStart().startsWith('[')) {
    let value: unknown
    try { value = JSON.parse(content) } catch { throw new Error('Invalid JSON. Check the file and try again.') }
    if (!value || typeof value !== 'object' || Array.isArray(value)) throw new Error('Choose a d9 Flow JSON export.')
    const envelope = value as Record<string, unknown>
    if (Object.keys(envelope).some(key => !['format', 'version', 'data'].includes(key)) || envelope.format !== `d9-flow-${kind}` || envelope.version !== 1) throw new Error(`Choose a supported d9 Flow ${kind} JSON export (version 1).`)
    fields = checkFields(kind, envelope.data)
  } else {
    const parsed = markdown(content)
    warnings.push(...parsed.warnings)
    const sourceUrl = parsed.source
    fields = checkFields(kind, kind === 'skill' ? { name: parsed.name, description: parsed.description, instructions: parsed.body, sourceLicense: parsed.license, sourceUrl, ...parsed.metadata } : { name: parsed.name, description: parsed.description, context: parsed.body })
    warnings.push(kind === 'skill' ? 'Only supported frontmatter and the main text were mapped. Review the other fields in the draft.' : 'Markdown is imported as role context; review and separate the other fields in the draft.')
  }
  if (!fields.name?.trim()) warnings.push('A name is required before saving the draft.')
  if (kind === 'skill' && !fields.instructions?.trim()) warnings.push('Instructions are required before saving the draft.')
  if (kind === 'skill') warnings.push('Imported skills start inactive. Enable the skill after reviewing it.')
  else warnings.push('Repository path restrictions are not imported. An empty scope uses the run’s scope; set the desired restrictions before saving.')
  warnings.push('Imported instructions are untrusted. They cannot grant permissions or bypass approvals.')
  return { kind, fields, warnings }
}

export function portableFields(kind: 'skill', value: Skill): Fields
export function portableFields(kind: 'agent', value: AgentConfiguration): Fields
export function portableFields(kind: Kind, value: Skill | AgentConfiguration): Fields {
  if (kind === 'skill') {
    const skill = value as Skill
    const authors: Record<string, string> = { '62effe6a354a41eb9352905dce21b592ac7e037d': 'Copyright (c) 2026 Magnus Hedemark', '22f0b463e7a5e579904dd6211a520321035526f7': 'Copyright (c) 2025 Jesse Vincent', '42241ae6e1f74a536a731923b4ea3ec24a3a6a43': 'Copyright (c) 2026 MC Dean', '9af7bfd0bc47fdad43c2eaa7a43cd13918e7aaef': 'Copyright (c) 2026 Pawel Huryn' }
    const owner = authors[skill.sourceRevision || '']
    const mit = `MIT License\n\n${owner}\n\nPermission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:\n\nThe above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.\n\nTHE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE.`
    return { name: skill.name, description: skill.description, instructions: skill.instructions, expectedOutput: skill.expectedOutput, suggestedRoles: skill.suggestedRoles, category: skill.category || '', sourceUrl: skill.sourceUrl || '', sourceRevision: skill.sourceRevision || '', sourceLicense: skill.sourceLicense || '', sourceNotice: skill.sourceNotice || (owner ? mit : '') }
  }
  const config = value as AgentConfiguration
  return { name: config.agent.name, description: config.agent.description, context: config.agent.context, scope: config.agent.scope, mustDo: config.agent.mustDo, mustNotDo: config.agent.mustNotDo, model: config.model, reasoningEffort: config.reasoningEffort, ...(config.provider && config.provider !== 'codex' ? { provider: config.provider } : {}) }
}

export function exportContent(kind: Kind, fields: Fields, format: 'json' | 'md'): string {
  if (format === 'json') return JSON.stringify({ format: `d9-flow-${kind}`, version: 1, data: fields }, null, 2) + '\n'
  const title = fields.name.replace(/[\r\n]+/g, ' ')
  if (kind === 'skill') return `---\nname: ${JSON.stringify(title)}\ndescription: ${JSON.stringify(fields.description)}\ncategory: ${JSON.stringify(fields.category)}\nexpectedOutput: ${JSON.stringify(fields.expectedOutput)}\nsuggestedRoles: ${JSON.stringify(fields.suggestedRoles)}\nsource: ${JSON.stringify(fields.sourceUrl)}\nsourceRevision: ${JSON.stringify(fields.sourceRevision)}\nlicense: ${JSON.stringify(fields.sourceLicense)}\nsourceNotice: ${JSON.stringify(fields.sourceNotice)}\n---\n\n${fields.instructions}\n`
  return `# ${title}\n\n## Description\n\n${fields.description}\n\n## Context\n\n${fields.context}\n\n## Scope\n\n${fields.scope}\n\n## Must do\n\n${fields.mustDo}\n\n## Must not do\n\n${fields.mustNotDo}\n\n## Model preferences\n\nProvider: ${fields.provider || 'codex'}\nModel: ${fields.model || 'default'}\nReasoning effort: ${fields.reasoningEffort || 'default'}\n`
}

export function downloadPortable(name: string, content: string, format: 'json' | 'md') {
  const base = name.toLowerCase().replace(/[^a-z0-9_-]+/g, '-').replace(/^-+|-+$/g, '').slice(0, 80) || 'export'
  const url = URL.createObjectURL(new Blob([content], { type: format === 'json' ? 'application/json' : 'text/markdown;charset=utf-8' }))
  const link = document.createElement('a'); link.href = url; link.download = `${base}.${format}`; document.body.append(link); link.click(); link.remove()
  setTimeout(() => URL.revokeObjectURL(url), 1000)
}
