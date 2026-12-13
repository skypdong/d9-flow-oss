/** Reviewed adaptations, bundled locally. No upstream scripts or automatic model calls. */
const revision = '43a11657b19afaa96568f4736a14f80583b8f583'
const source = (path: string) => `https://github.com/github/awesome-copilot/blob/${revision}/${path}`
export const promptLibraryLicenseUrl = source('LICENSE')

export type LibraryPrompt = {
  id: string; label: string; category: string; description: string; guidance: string
  suggestions: string; sources: { label: string; url: string }[]; license: string; revision: string
}

export const localPromptLibrary: LibraryPrompt[] = [
  {
    id: 'java-development', label: 'Java · Develop a feature', category: 'Java',
    description: 'Plan and implement a focused change in a plain Java project.',
    suggestions: 'Java version, Maven or Gradle, project conventions, expected behavior, and test framework.',
    guidance: 'Inspect the relevant code, Java release, build tool, and existing conventions before choosing an implementation. Identify inputs, outputs, business rules, and affected public contracts. Ask about missing decisions that could change behavior; do not invent business rules. Keep the implementation compatible with the project; do not assume a newer Java version or add dependencies without agreement. Consider null, empty, invalid, and boundary inputs where relevant, as well as precision and rounding for monetary calculations. Implement focused tests for normal, boundary, and error cases using the existing test framework. Run appropriate checks if available; report commands and results, and what remains unverified.',
    sources: [{ label: 'Java development', url: source('skills/java-development/SKILL.md') }, { label: 'JUnit assertions', url: source('instructions/java-junit5-assertions.instructions.md') }], license: 'MIT', revision,
  },
  {
    id: 'java-spring', label: 'Java · Spring Boot feature', category: 'Java',
    description: 'Develop a feature for an existing Spring Boot application.',
    suggestions: 'Java and Spring Boot versions, endpoint or service, input and output, and current test setup.',
    guidance: 'Inspect the existing Spring Boot application, versions, and conventions. Identify affected endpoints, service and data boundaries, inputs, outputs, and public contracts. Ask about missing behavior instead of inventing business rules. Consider request validation, errors, authorization where relevant, and compatibility with existing configuration. Use existing test tools to cover normal, boundary, and failure cases. Avoid introducing dependencies or changing configuration without agreement. Report checks and actual results or explain what could not be checked.',
    sources: [{ label: 'Spring Boot development', url: source('instructions/springboot.instructions.md') }], license: 'MIT', revision,
  },
  {
    id: 'js-ts', label: 'JavaScript / TypeScript · Develop a feature', category: 'JavaScript / TypeScript',
    description: 'Develop a change using the project’s existing tooling.',
    suggestions: 'Language and runtime versions, framework, package manager, affected behavior, and test tool.',
    guidance: 'Inspect the project language, runtime, package manager, relevant code, and local conventions. Identify inputs, outputs, affected contracts, and missing behavioral decisions; do not invent requirements. Keep changes focused and compatible with existing configuration; do not assume a framework or add packages without agreement. Consider invalid inputs, asynchronous failures, and relevant boundaries. Use existing tooling for meaningful tests and report checks and actual results.',
    sources: [{ label: 'Node.js and JavaScript', url: source('instructions/nodejs-javascript-vitest.instructions.md') }, { label: 'JavaScript and TypeScript tests', url: source('skills/javascript-typescript-jest/SKILL.md') }], license: 'MIT', revision,
  },
  {
    id: 'dotnet', label: '.NET / C# · Develop a feature', category: '.NET',
    description: 'Develop a focused C# change using existing project settings.',
    suggestions: '.NET and C# versions, application type, affected behavior, and test framework.',
    guidance: 'Inspect the project’s .NET target, C# version, relevant code, existing patterns, and configuration. Identify inputs, outputs, and missing behavioral decisions; do not invent requirements. Preserve public contracts and follow the project’s formatting and null-handling conventions. Cover relevant validation, boundaries, and failures with meaningful tests using existing tooling. Report checks and actual results. Do not assume an upgrade or add packages without agreement.',
    sources: [{ label: 'C# development', url: source('instructions/csharp.instructions.md') }], license: 'MIT', revision,
  },
  {
    id: 'source-review', label: 'Code review · Review a change', category: 'Code review',
    description: 'Review a change for concrete defects and risks.',
    suggestions: 'Change scope, intended behavior, relevant files, and areas of concern.',
    guidance: 'Review the supplied change against its stated behavior. Prioritize correctness, data loss, security, compatibility, and meaningful test gaps. For each actionable finding, identify the relevant location, explain the impact and conditions, and distinguish evidence from uncertainty. If no issues are found, say so and identify remaining verification gaps. Do not invent findings.',
    sources: [{ label: 'Generic code review', url: source('instructions/code-review-generic.instructions.md') }], license: 'MIT', revision,
  },
  {
    id: 'source-bug', label: 'Bug fixing · Investigate and plan', category: 'Bug fixing',
    description: 'Separate observed behavior from hypotheses before proposing a fix.',
    suggestions: 'Expected and actual behavior, reproduction steps, environment, errors, and known evidence.',
    guidance: 'Separate the observed symptoms from possible causes. Identify the environment and find a minimal, safe reproduction when possible. Examine available evidence, test plausible hypotheses, and propose a focused fix with a regression check. Do not claim reproduction, root cause, or verification without evidence; explain what remains unknown.',
    sources: [{ label: 'Java debugging', url: source('skills/java-debugging/SKILL.md') }], license: 'MIT', revision,
  },
  {
    id: 'source-qa', label: 'QA · Design test coverage', category: 'QA',
    description: 'Prepare actionable test cases using the project’s established tools.',
    suggestions: 'Feature, acceptance criteria, test environment, supported browsers or devices, and test data.',
    guidance: 'Map the supplied acceptance criteria to prioritized scenarios, including normal behavior, relevant boundaries, failure paths, and accessibility where applicable. For each case provide setup, actions, and observable expected results. Follow the project’s existing test framework and use synthetic data. Identify gaps and do not report tests as executed or passed unless verified.',
    sources: [{ label: 'Playwright test guidance', url: source('instructions/playwright-typescript.instructions.md') }, { label: 'JavaScript and TypeScript tests', url: source('skills/javascript-typescript-jest/SKILL.md') }], license: 'MIT', revision,
  },
]
