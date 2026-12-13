import { describe, expect, it } from 'vitest'
import { buildGuidedPrompt, promptTemplates, promptWorkTypes } from './prompt-templates'
import { localPromptLibrary } from './prompt-library'

describe('local guided prompts', () => {
  it('offers simple work types without inventing details from a free-text request', () => {
    expect(promptWorkTypes.map(type => type.id)).toEqual(['general', 'build', 'fix', 'review', 'test'])
    const request = 'Create a Java checkout total. A 10% discount on $20 gives $18.'
    for (const type of promptWorkTypes) {
      const text = buildGuidedPrompt({ role: '', task: request, context: '', constraints: '', output: '', guidance: type.guidance })
      expect(text).toContain(request)
      expect(text).toContain('Call out assumptions and questions')
      expect(text).not.toContain('Java 17')
    }
  })
  it('includes supplied guidance without inventing optional details', () => {
    const guidance = promptTemplates.find(item => item.id === 'test-plan')!.guidance
    const text = buildGuidedPrompt({ role: 'QA', task: ' Test checkout ', context: ' Web app ', constraints: '', output: ' Test cases ', guidance })
    expect(text).toContain('Role\nQA\n\nTask\nTest checkout')
    expect(text).toContain('Context\nWeb app')
    expect(text).toContain('Expected result\nTest cases')
    expect(text).toContain(guidance)
    expect(text).not.toContain('Constraints\n')
  })
  it('keeps a general task concise', () => {
    const text = buildGuidedPrompt({ role: '', task: 'Explain the issue', context: '', constraints: '', output: '', guidance: '' })
    expect(text).toBe('Task\nExplain the issue\n\nCall out assumptions and questions when information is missing.')
  })
  it('includes reviewed, pinned sources for every requested category', () => {
    expect(new Set(localPromptLibrary.map(item => item.category))).toEqual(new Set(['Java', 'JavaScript / TypeScript', '.NET', 'Code review', 'Bug fixing', 'QA']))
    for (const item of localPromptLibrary) {
      expect(item.license).toBe('MIT')
      expect(item.revision).toMatch(/^[a-f0-9]{40}$/)
      expect(item.sources.length).toBeGreaterThan(0)
      for (const source of item.sources) expect(source.url).toContain('/' + item.revision + '/')
      expect(item.guidance.length).toBeGreaterThan(100)
    }
  })
  it('keeps Java project settings user-supplied and requests verifiable results', () => {
    const java = localPromptLibrary.find(item => item.id === 'java-development')!
    expect(java.guidance).toContain('do not assume a newer Java version')
    expect(java.guidance).toContain('what remains unverified')
    const text = buildGuidedPrompt({ role: '', task: 'Implement a parser', context: '', constraints: '', output: '', guidance: java.guidance })
    expect(text).toContain('Task\nImplement a parser')
    expect(text).not.toContain('Java 17')
  })
  it('keeps concrete examples and acceptance criteria without supplying missing business rules', () => {
    const java = localPromptLibrary.find(item => item.id === 'java-development')!
    const text = buildGuidedPrompt({ role: 'Software developer', task: 'Calculate order total', context: 'Java 17, Maven, JUnit 5', constraints: 'Use BigDecimal', output: 'Code and tests', behavior: 'Apply a percentage discount', examples: 'Two items at $10, 10% discount: $18', acceptance: 'Reject negative prices', guidance: java.guidance })
    expect(text).toContain('Examples and edge cases\nTwo items at $10, 10% discount: $18')
    expect(text).toContain('Acceptance criteria\nReject negative prices')
    expect(text).toContain('do not invent business rules')
    expect(text).toContain('precision and rounding')
    expect(text).not.toContain('discount must be between')
  })
})
