import { useEffect, useRef, useState } from 'react'
import { errorMessage } from '../../lib/api'
import { runsApi } from '../../lib/runs'
import type { CheckOptions, RepositoryTarget, RunDetail, RunInput, RuntimeCapabilities } from '../../lib/runs'
import type { Repository } from '../../lib/catalogs'
import type { Workflow } from '../workflows/graph'
import { allowsPathlessSimulation, blankRepositoryPlan, blankRun, editRun, effectiveMode, fixRoundOptions, flowOptions, readRunPreferences, replaceRepositoryAssignments, runLimits, runSimulationKind, runWorkerCounts, standalone } from './run-model'
import { WorkflowPicker } from './WorkflowPicker'
import { WorkflowPreview } from './WorkflowPreview'
import { RunRepositoryTargets } from './RunRepositoryTargets'
import { RunRepositoryPlan } from './RunRepositoryPlan'
import type { NewRunPreset } from './run-model'
import { PromptCreator } from '../tools/PromptCreator'

const discardMessage = 'Discard unsaved run changes?'
const replacePromptMessage = 'Replace the current custom prompt with this draft?'
const repositorySetupText = {
  enable: 'Plan with repositories', disable: 'Use single-repository setup',
  help: 'Save the repositories and refs for planning. This setup has no execution action yet.',
  empty: 'Add at least one repository to save this setup.',
  workflow: 'Choose a saved custom workflow to assign its steps to repositories.',
}
const pathlessSampleHint = 'Docker SAMPLE simulation needs no source folder. Any folder you supply must still be within configured sharing; the worker receives no repository access.'
const optionalSampleFolder = 'Optional for simulation'
const planningHint = 'Full workflow simulation generates a sample B3 plan. Paste ticket details or provide a custom prompt to pass preflight.'
const runSetupText = {
  heading: 'Workflow and workers', simulation: 'Simulation guidance',
  offline: 'Offline simulation available', available: 'Simulation available',
  unsupported: 'Simulation unavailable for this setup', unknown: 'Simulation status unavailable',
  missing: 'This workflow is no longer available. Choose a saved workflow or use a standard Flow.',
  saveThenSimulate: 'Save the setup, then select Simulate run in Run Details to generate sample artifacts.',
  saveOnly: 'Saving opens Run Details.',
  folderOptional: 'Project folder is optional for this simulation.',
  workerHint: 'Concurrent workers is the maximum number of ready steps this workflow can simulate at once.',
}

/**
 * Edits detached intake with the original Flow-specific controls and explicit save action.
 * @param props Saved intake or initial workflow, available catalogs, sharing boundary, and navigation callbacks.
 * @returns A run form whose submission saves configuration without starting execution.
 */
export function RunForm({ run, preset, repositories, workflows, sharedRoot, runtime, onSaved, onCancel, onDirty }: {
  run: RunDetail | null; preset: NewRunPreset | null; repositories: Repository[]; workflows: Workflow[]; sharedRoot: string
  runtime: RuntimeCapabilities | null; onSaved: (run: RunDetail) => void; onCancel: () => void; onDirty: (dirty: boolean) => void
}) {
  const initialWorkflowId = preset?.workflowId ?? ''
  const presetWorkflow = workflows.find(workflow => workflow.id === initialWorkflowId)
  const [form, setForm] = useState<RunInput>(() => run ? editRun(run) : {
    ...blankRun(repositories, readRunPreferences()),
    workflowId: presetWorkflow?.id ?? '',
    customPrompt: preset?.customPrompt ?? '',
  })
  const [repositoryPlanning, setRepositoryPlanning] = useState(Boolean(run?.repositoryTargets?.length))
  const [refreshRelationships, setRefreshRelationships] = useState(false)
  const [dirty, setDirty] = useState(Boolean(preset?.customPrompt))
  const [showPromptCreator, setShowPromptCreator] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const mounted = useRef(true)
  useEffect(() => { mounted.current = true; return () => { mounted.current = false } }, [])
  const mode = effectiveMode(form)
  const reporting = standalone(mode)
  const browser = mode === 'VerifyOnly' && ['Browser', 'Both'].includes(form.checkOptions.qaKind)
  const browserOnly = mode === 'VerifyOnly' && form.checkOptions.qaKind === 'Browser'
  const pathlessSample = !repositoryPlanning && allowsPathlessSimulation(form, runtime)
  const planningOnly = repositoryPlanning && !form.workflowId
  const simulation = planningOnly ? null : runSimulationKind(form, runtime)
  const offlinePlan = !form.workflowId && simulation === 'workflow'
  const folderOptional = browserOnly || pathlessSample
  const usesCapturedWorkflow = Boolean(form.workflowId && run?.workflowId === form.workflowId)
  const preview = usesCapturedWorkflow ? run?.workflowSnapshot : workflows.find(workflow => workflow.id === form.workflowId)
  const selected = preview || (usesCapturedWorkflow && run ? { id: run.workflowId, name: run.workflowName } : null)
  const simulationLabel = planningOnly ? 'Planning only' : simulation === 'workflow' ? runSetupText.offline
    : simulation ? runSetupText.available : runtime ? runSetupText.unsupported : runSetupText.unknown

  /**
   * Changes a detached intake property and enables the shared unsaved-navigation guard.
   * @param field Intake property being edited.
   * @param value New draft value.
   */
  function change<K extends keyof RunInput>(field: K, value: RunInput[K]) {
    setForm(current => ({ ...current, [field]: value })); setDirty(true); onDirty(true)
  }

  /**
   * Applies a deliberate prompt transfer without altering other run fields.
   */
  function usePrompt(customPrompt: string) {
    if (form.customPrompt.trim() && form.customPrompt !== customPrompt && !window.confirm(replacePromptMessage)) return
    change('customPrompt', customPrompt)
    setShowPromptCreator(false)
  }

  /**
   * Switches workspace setup while retaining the user's previous draft choices.
   */
  function toggleRepositoryPlanning() {
    if (!repositoryPlanning && !form.repositoryTargets.length && repositories.some(repo => repo.id === form.repositoryId)) {
      change('repositoryTargets', [{ repositoryId: form.repositoryId, branch: '', startingRevision: '' }])
    }
    setRepositoryPlanning(!repositoryPlanning); setDirty(true); onDirty(true)
  }

  /**
   * Keeps plan entries tied to the selected workflow's captured step IDs.
   */
  function changeWorkflow(workflowId: string) {
    if (workflowId === form.workflowId) return
    setForm(current => ({ ...current, workflowId, repositoryPlan: blankRepositoryPlan() }))
    setDirty(true); onDirty(true)
  }

  /**
   * Clears assignments and handoffs for repository targets removed from the draft.
   */
  function changeTargets(repositoryTargets: RepositoryTarget[]) {
    const selectedIds = new Set(repositoryTargets.map(target => target.repositoryId))
    setForm(current => ({ ...current, repositoryTargets,
      repositoryPlan: replaceRepositoryAssignments(current.repositoryPlan,
        current.repositoryPlan.assignments.filter(assignment => selectedIds.has(assignment.repositoryId))),
    }))
    setDirty(true); onDirty(true)
  }

  /**
   * Updates a check setting without replacing the user's other browser/comparison context.
   * @param field Check option being edited.
   * @param value New draft value.
   */
  function check(field: keyof CheckOptions, value: string) {
    change('checkOptions', { ...form.checkOptions, [field]: value })
  }

  /**
   * Retains draft fields on any failure and ignores late completions after navigation.
   * @returns Completion of the explicit intake save request.
   */
  async function save() {
    if (busy || (repositoryPlanning && !form.repositoryTargets.length)) return
    setBusy(true); setError('')
    try {
      const sameSetup = repositoryPlanning === Boolean(run?.repositoryTargets?.length)
      const intake = { ...form,
        projectHint: sameSetup ? form.projectHint : '',
        repositoryId: repositoryPlanning ? '' : form.repositoryId,
        projectRoot: repositoryPlanning ? '' : form.projectRoot,
        repositoryTargets: repositoryPlanning ? form.repositoryTargets : [],
        repositoryPlan: repositoryPlanning && preview ? form.repositoryPlan : blankRepositoryPlan(),
        refreshRepositoryRelationships: Boolean(run && repositoryPlanning && refreshRelationships),
      }
      const saved = await runsApi.save(intake, run?.ticketKey, run?.updatedAt)
      if (!mounted.current) return
      setDirty(false); onDirty(false); onSaved(saved)
    } catch (failure) { if (mounted.current) setError(errorMessage(failure)) }
    finally { if (mounted.current) setBusy(false) }
  }

  /**
   * Leaves an edited intake only after the user explicitly discards it.
   */
  function close() {
    if (dirty && !window.confirm(discardMessage)) return
    onDirty(false); onCancel()
  }

  return <section className="page run-editor">
    <div className="page-heading"><div><div className="eyebrow">PLAN YOUR NEXT RUN</div>
      <h1>{run ? 'Edit run' : 'New run'}</h1><p className="muted">Save the ticket, workspace, and workflow for this run.</p></div>
      <button disabled={busy} onClick={close}>Back to runs</button></div>
    {error && <div role="alert" className="alert">{error}</div>}
    <form className="catalog-detail" aria-label="Run intake" onSubmit={event => { event.preventDefault(); void save() }}>
      <fieldset disabled={busy}>
        <section className={'run-setup' + (preview ? ' has-preview' : '')} aria-labelledby="run-setup-heading">
          <div className="run-setup-fields">
            <h2 id="run-setup-heading">{runSetupText.heading}</h2>
            {initialWorkflowId && !presetWorkflow && !form.workflowId && <p role="alert" className="alert">{runSetupText.missing}</p>}
            {!form.workflowId && <label>Flow<select aria-label="Flow" value={form.mode} onChange={event => change('mode', event.target.value)}>
              {flowOptions.map(flow => <option key={flow.id} value={flow.id}>{flow.name}</option>)}
            </select></label>}
            <WorkflowPicker workflows={workflows} selected={selected || null} onSelect={changeWorkflow} />
            <label>Concurrent workers<select aria-label="Concurrent workers" aria-describedby={form.workflowId ? "run-worker-hint" : undefined} value={form.maxConcurrentWorkers} onChange={event => change('maxConcurrentWorkers', Number(event.target.value))}>
              {runWorkerCounts.map(count => <option value={count} key={count}>{count} {count === 1 ? 'worker' : 'workers'}</option>)}
            </select></label>
            {form.workflowId && <p className="muted" id="run-worker-hint">{runSetupText.workerHint}</p>}
            <div className="run-simulation-guidance" role="group" aria-label={runSetupText.simulation}>
              <strong data-ready={Boolean(simulation)}>{simulationLabel}</strong>
              <p className="muted">{planningOnly ? repositorySetupText.help : simulation ? runSetupText.saveThenSimulate : runSetupText.saveOnly}</p>
            </div>
          </div>
          {preview && <WorkflowPreview workflow={preview} />}
        </section>
        <div className="field-grid">
          <label>Source<select aria-label="Source" value={form.source} onChange={event => change('source', event.target.value)}><option>Jira</option><option>Manual</option></select></label>
          <label>Ticket{reporting ? ' (optional)' : ''}<input aria-label="Ticket" required={!reporting} maxLength={runLimits.ticket}
            value={form.ticket} placeholder={form.source === 'Jira' ? 'https://your-team.atlassian.net/browse/APP-123' : 'TASK-123'}
            onChange={event => change('ticket', event.target.value)} /></label>
          {!repositoryPlanning && <><label>Repository<select aria-label="Repository" value={form.repositoryId} onChange={event => {
            const repository = repositories.find(item => item.id === event.target.value)
            setForm(current => ({ ...current, repositoryId: event.target.value, projectRoot: repository?.path || current.projectRoot }))
            setDirty(true); onDirty(true)
          }}><option value="">Use project folder path</option>
            {form.repositoryId && !repositories.some(item => item.id === form.repositoryId) && <option value={form.repositoryId}>Missing saved repository — choose another</option>}
            {repositories.map(repository => <option key={repository.id} value={repository.id} disabled={!repository.available}>{repository.name}{repository.available ? '' : ' (unavailable)'}</option>)}
          </select></label>
          <label>Project folder path{folderOptional ? ' (optional)' : ''}<input aria-label="Project folder path"
            disabled={Boolean(form.repositoryId)} required={!form.repositoryId && !folderOptional} maxLength={runLimits.root}
            value={form.projectRoot} placeholder={pathlessSample ? optionalSampleFolder : sharedRoot ? sharedRoot + '/project' : 'Configure folder sharing in Repositories'}
            onChange={event => change('projectRoot', event.target.value)} /></label></>}
        </div>
        {repositoryPlanning ? <RunRepositoryTargets repositories={repositories} targets={form.repositoryTargets}
          savedTargets={run?.repositoryTargets} onChange={changeTargets} /> : null}
        {repositoryPlanning && run && <label className="run-checkbox"><input type="checkbox" checked={refreshRelationships} onChange={event => { setRefreshRelationships(event.target.checked); setDirty(true); onDirty(true) }} />Refresh reviewed relationships from Repositories when saving</label>}
        {repositoryPlanning && run && <p className="muted">The saved relationship snapshot stays unchanged unless you refresh it or change the selected repositories. Refreshing can require a new review.</p>}
        {repositoryPlanning && (preview && form.repositoryTargets.length > 0 ? <RunRepositoryPlan
          workflow={preview} targets={form.repositoryTargets} savedTargets={run?.repositoryTargets} repositories={repositories}
          plan={form.repositoryPlan} onChange={plan => change('repositoryPlan', plan)} />
          : !preview && <p className="muted">{repositorySetupText.workflow}</p>)}
        <div className="catalog-actions"><button type="button" aria-expanded={repositoryPlanning}
          onClick={toggleRepositoryPlanning}>{repositoryPlanning ? repositorySetupText.disable : repositorySetupText.enable}</button></div>
        {pathlessSample && <p className="muted">{form.workflowId || offlinePlan ? runSetupText.folderOptional : pathlessSampleHint}</p>}
        {!repositoryPlanning && !sharedRoot && !folderOptional && <p className="muted">Configure folder sharing in Repositories before choosing a source folder. Browser-only QA can be saved without a repository.</p>}
        {offlinePlan && <p className="muted">{planningHint}</p>}
        {!repositoryPlanning && !form.workflowId && !offlinePlan && runtime?.analysisAvailable && (mode === 'AnalyzeOnly' || mode === 'FullFlow') &&
          <p className="muted">Current analysis uses one worker and may incur model charges. Your saved worker preference is retained for future parallel execution. Use different branches when running multiple runs at the same time.</p>}
        {reporting && <div className="check-options">
          <h2>Review and verification scope</h2>
          {mode === 'VerifyOnly' && <label>QA checks<select aria-label="QA checks" value={form.checkOptions.qaKind} onChange={event => check('qaKind', event.target.value)}>
            <option value="Code">Code checks</option><option value="Browser">Browser scenarios</option><option value="Both">Code and browser</option>
          </select></label>}
          {!browserOnly && <div className="field-grid">
            <label>Change source<select aria-label="Change source" value={form.checkOptions.changeSource} onChange={event => check('changeSource', event.target.value)}>
              <option value="WorkingTree">Current changes (including untracked files)</option><option value="Branch">Compare with local branch / commit</option><option value="PullRequest">GitHub pull request</option>
            </select></label>
            {form.checkOptions.changeSource === 'Branch' && <label>Base branch or commit<input aria-label="Base branch or commit" required maxLength={runLimits.reference} value={form.checkOptions.baseRef} onChange={event => check('baseRef', event.target.value)} /></label>}
            {form.checkOptions.changeSource === 'PullRequest' && <label>Pull request URL<input aria-label="Pull request URL" required type="url" maxLength={runLimits.ticket} value={form.checkOptions.pullRequestUrl} onChange={event => check('pullRequestUrl', event.target.value)} /></label>}
          </div>}
          {browser && <>
            <div className="field-grid">
              <label>Application URL<input aria-label="Application URL" required type="url" maxLength={runLimits.ticket} value={form.checkOptions.appUrl} onChange={event => check('appUrl', event.target.value)} /></label>
              <label>Target environment<input aria-label="Target environment" required maxLength={runLimits.reference} value={form.checkOptions.environment} onChange={event => check('environment', event.target.value)} /></label>
            </div>
            <label>Scenarios and expected results (one per line, up to 20)<textarea aria-label="Scenarios and expected results" required rows={4} maxLength={runLimits.scenarios} value={form.checkOptions.scenarios} onChange={event => check('scenarios', event.target.value)} /></label>
            <label>Allowed browser actions<textarea aria-label="Allowed browser actions" required rows={3} maxLength={runLimits.actions} value={form.checkOptions.allowedActions} onChange={event => check('allowedActions', event.target.value)} /></label>
          </>}
        </div>}
        <label>Ticket details<textarea aria-label="Ticket details" rows={6}
          required={form.source === 'Manual' && !reporting && !form.customPrompt.trim()} maxLength={runLimits.text} value={form.ticketText} onChange={event => change('ticketText', event.target.value)} /></label>
        <p className="muted">Real analysis needs ticket details or a custom prompt. Paste the relevant Jira context here; Jira is not fetched automatically.</p>
        <label>Custom prompt<textarea aria-label="Custom prompt" rows={4} maxLength={runLimits.prompt} value={form.customPrompt} onChange={event => change('customPrompt', event.target.value)} /></label>
        <button type="button" aria-expanded={showPromptCreator} onClick={() => setShowPromptCreator(open => !open)}>
          {showPromptCreator ? 'Close prompt creator' : 'Open prompt creator'}
        </button>
        {showPromptCreator && <PromptCreator actionLabel="Use as custom prompt" initialContext={form.ticketText} onUse={usePrompt} />}
        {mode === 'FullFlow' && <>
          <label>Automatic fix rounds<select aria-label="Automatic fix rounds" value={form.maxFixRounds ?? 3}
            onChange={event => change('maxFixRounds', Number(event.target.value))}>
            {fixRoundOptions.map(count => <option value={count} key={count}>{count} rounds</option>)}
          </select></label>
          <p className="muted">Saved for future implementation. Automatic fixes are currently unavailable.</p>
          <label className="run-checkbox"><input aria-label="Artifact approval is required before implementation" type="checkbox" checked={form.stopBeforeCode} onChange={event => change('stopBeforeCode', event.target.checked)} />Artifact approval is required before implementation</label>
        </>}
        {repositoryPlanning && !form.repositoryTargets.length && <p className="muted">{repositorySetupText.empty}</p>}
        <div className="catalog-actions"><button className="primary" type="submit" disabled={repositoryPlanning && !form.repositoryTargets.length}>{busy ? 'Saving…' : run ? 'Update run' : 'Create run'}</button>
          <button type="button" onClick={close}>Cancel</button><span className="muted" role="status">{dirty ? 'Unsaved changes' : 'Settings ready'}</span></div>
      </fieldset>
    </form>
  </section>
}
