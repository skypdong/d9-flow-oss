import { useEffect, useId, useState } from 'react'
import { PageTabPanel, PageTabs } from '../../app/PageTabs'
import { errorMessage, request } from '../../lib/api'
import { repositoriesApi } from '../../lib/catalogs'
import type { BrowseResult } from '../../lib/catalogs'
import { repositoryHelper } from '../../lib/repository-helper'
import type { GithubAuthStatus, IntegrationStatus } from '../../lib/repository-helper'
import { runsApi } from '../../lib/runs'
import type { RuntimeCapabilities } from '../../lib/runs'

type Health = { status: string }
type StatusSnapshot = {
  checkedAt: Date
  health: PromiseSettledResult<Health>
  runtime: PromiseSettledResult<RuntimeCapabilities>
  sharing: PromiseSettledResult<BrowseResult>
}

const statusTabs = [
  { id: 'overview', label: 'Overview' },
  { id: 'execution', label: 'Execution' },
  { id: 'windows', label: 'Windows tools' },
] as const

const systemTools = [
  { id: 'codex', name: 'Codex CLI' },
  { id: 'git', name: 'Git' },
  { id: 'githubCli', name: 'GitHub CLI' },
] as const

const optionalIntegrations = [
  { id: 'serena', name: 'Serena', docs: 'https://oraios.github.io/serena/02-usage/010_installation.html' },
  { id: 'codebaseMemory', name: 'codebase-memory-mcp', docs: 'https://github.com/DeusData/codebase-memory-mcp#quick-start' },
] as const

const githubAuthLabels: Record<GithubAuthStatus, string> = {
  connected: 'Connected',
  'needs-attention': 'Needs attention',
  'cli-unavailable': 'GitHub CLI unavailable',
  unavailable: 'Status unavailable',
}

function launcherStatus(integrations: IntegrationStatus | null | undefined, id: keyof IntegrationStatus) {
  if (integrations === undefined) return 'Checking…'
  if (integrations === null) return 'Status unavailable'
  if (integrations[id] === undefined) return 'Needs helper update'
  return integrations[id] ? 'Detected on PATH' : 'Not detected on PATH'
}

function capabilityStatus(available: boolean | undefined) {
  if (available === undefined) return 'Unknown'
  return available ? 'Available' : 'Not available'
}

function ExecutionStatus({ result }: { result?: StatusSnapshot['runtime'] }) {
  const runtime = result?.status === 'fulfilled' ? result.value : null
  const analysisReason = runtime?.analysisAvailable !== true && runtime?.analysisConfigured ? runtime.analysisReason : undefined
  return <>
    <section className="workflow-tile" aria-labelledby="execution-capabilities-heading">
      <h2 id="execution-capabilities-heading">Execution capabilities</h2>
      {runtime ? <dl className="run-summary">
        <div><dt>Workflow simulation</dt><dd>{capabilityStatus(runtime.workflowSimulationAvailable)}<p>Preview supported workflows without running real agents.</p></dd></div>
        <div><dt>Analysis simulation</dt><dd>{capabilityStatus(runtime.dryRunAvailable)}
          {runtime.dryRunAvailable === false && <p>For native Windows simulation, run <code>pwsh -File scripts/Start.ps1 -Simulation</code> from the project folder.</p>}
        </dd></div>
        <div><dt>Real analysis</dt><dd>{capabilityStatus(runtime.analysisAvailable)}
          {runtime.analysisAvailable !== true && <p>{analysisReason || 'Real analysis requires the runtime’s safety checks to pass.'}</p>}
        </dd></div>
      </dl> : result?.status === 'rejected' ? <p role="alert">Execution status is unavailable. {errorMessage(result.reason)}</p> : <p>Checking…</p>}
    </section>
    <details className="workflow-tile status-diagnostics" aria-labelledby="runtime-diagnostics-heading">
      <summary id="runtime-diagnostics-heading">Execution diagnostics</summary>
      {runtime ? <>
        <p>These checks describe the backend execution environment.</p>
        <dl className="run-summary">
          <div><dt>Platform</dt><dd>{runtime.platform || 'Unknown'}</dd></div>
          <div><dt>Runner bundle</dt><dd>{runtime.bundleVersion || 'Unknown'}</dd></div>
          <div><dt>Executor</dt><dd>{runtime.executor === 'docker-broker' ? 'Docker broker' : runtime.executor === 'native' ? 'Native' : 'Unknown'}</dd></div>
          <div><dt>Runner configured</dt><dd>{runtime.configured ? 'Yes' : 'No'}</dd></div>
          <div><dt>Cancellation</dt><dd>{capabilityStatus(runtime.supportsCancellation)}</dd></div>
          <div><dt>Concurrent run limit</dt><dd>{runtime.maxConcurrentRuns}</dd></div>
          <div><dt>Effective worker limit</dt><dd>{runtime.effectiveWorkerLimit}</dd></div>
          {runtime.executor === 'native' && <>
            <div><dt>Real analysis configured</dt><dd>{runtime.analysisConfigured === undefined ? 'Unknown' : runtime.analysisConfigured ? 'Yes' : 'No'}</dd></div>
            <div><dt>Native Codex CLI version</dt><dd>{runtime.analysisCliVersion || 'Not verified'}</dd></div>
            <div><dt>Native Codex sign-in check</dt><dd>{runtime.analysisAuthStatus === 'configured' ? 'Configured' : runtime.analysisAuthStatus === 'unavailable' ? 'Unavailable' : 'Not verified'}</dd></div>
          </>}
          {runtime.executor === 'docker-broker' && <div><dt>Docker broker</dt><dd>{runtime.broker ? runtime.broker.ready ? 'Ready' : 'Not ready' : 'Unknown'}{runtime.broker?.reason && <p>{runtime.broker.reason}</p>}</dd></div>}
        </dl>
        {runtime.executor === 'native' && <p>Native Codex version and sign-in come from the backend’s startup policy probe. Refreshing this page reads the saved results.</p>}
        {runtime.configured && runtime.reason && runtime.reason !== analysisReason && runtime.reason !== runtime.broker?.reason && <p>{runtime.reason}</p>}
      </> : <p>{result ? 'Runtime diagnostics are unavailable.' : 'Checking…'}</p>}
    </details>
  </>
}

function WindowsStatus({ integrations, githubAuth }: {
  integrations: IntegrationStatus | null | undefined
  githubAuth: GithubAuthStatus | null | undefined
}) {
  const needsHelperUpdate = integrations && systemTools.some(({ id }) => integrations[id] === undefined)

  return <>
    {(integrations === null || githubAuth === null || needsHelperUpdate) && <p className="muted">
      Some Windows checks are unavailable. Start or restart <code>Start-RepositoryHelper.cmd</code>, then refresh status.
    </p>}
    <div className="status-grid">
      <article className="workflow-tile" aria-labelledby="github-sign-in-heading">
        <h2 id="github-sign-in-heading">GitHub sign-in</h2>
        <strong role="status">{githubAuth === undefined ? 'Checking…' : githubAuthLabels[githubAuth ?? 'unavailable']}</strong>
        <p>Checks the active github.com sign-in through GitHub CLI. Repository access is not checked.</p>
        {githubAuth === 'needs-attention' && <p>Run <code>gh auth status --active --hostname github.com</code> on Windows for details.</p>}
        {githubAuth === 'cli-unavailable' && <p>Install GitHub CLI on Windows, restart the helper, then refresh status.</p>}
      </article>
      <article className="workflow-tile" aria-labelledby="system-tools-heading">
        <h2 id="system-tools-heading">Command-line tools</h2>
        <p>Checks the Windows helper’s PATH for launchers.</p>
        <dl className="status-checks">
          {systemTools.map(({ id, name }) => <div key={id}><dt>{name}</dt><dd><span role="status">{launcherStatus(integrations, id)}</span></dd></div>)}
        </dl>
      </article>
      <article className="workflow-tile" aria-labelledby="optional-integrations-heading">
        <h2 id="optional-integrations-heading">Optional integrations</h2>
        <p>Restart the Windows helper after installing an integration.</p>
        <dl className="status-checks">
          {optionalIntegrations.map(({ id, name, docs }) => <div key={id}>
            <dt><a href={docs} target="_blank" rel="noreferrer" aria-label={'Manual setup for ' + name}>{name}</a></dt>
            <dd><span role="status">{launcherStatus(integrations, id)}</span></dd>
          </div>)}
        </dl>
      </article>
    </div>
  </>
}

export function SystemStatusPage() {
  const [tab, setTab] = useState<typeof statusTabs[number]['id']>('overview')
  const tabId = useId()
  const [snapshot, setSnapshot] = useState<StatusSnapshot | null>(null)
  const [integrations, setIntegrations] = useState<IntegrationStatus | null>()
  const [githubAuth, setGithubAuth] = useState<GithubAuthStatus | null>()
  const [refreshVersion, setRefreshVersion] = useState(0)

  useEffect(() => {
    const controller = new AbortController()
    const { signal } = controller
    void repositoryHelper.githubAuthStatus(signal).then(status => {
      if (!signal.aborted) setGithubAuth(status)
    }).catch(() => { if (!signal.aborted) setGithubAuth(null) })
    void repositoryHelper.integrationStatus(signal).then(status => {
      if (!signal.aborted) setIntegrations(status)
    }).catch(() => { if (!signal.aborted) setIntegrations(null) })
    void Promise.allSettled([
      request<Health>('/api/health', { signal }),
      runsApi.runtime(signal),
      repositoriesApi.browse('', signal),
    ]).then(([health, runtime, sharing]) => {
      if (!signal.aborted) setSnapshot({ health, runtime, sharing, checkedAt: new Date() })
    })
    return () => controller.abort()
  }, [refreshVersion])

  const health = snapshot?.health.status === 'fulfilled' ? snapshot.health.value : null
  const sharing = snapshot?.sharing.status === 'fulfilled' ? snapshot.sharing.value : null

  function refresh() {
    if (!snapshot) return
    setSnapshot(null)
    setIntegrations(undefined)
    setGithubAuth(undefined)
    setRefreshVersion(value => value + 1)
  }

  return <section className="page workspace-status">
    <div className="page-heading">
      <div>
        <h1>System status</h1>
        <p className="muted" role="status">{snapshot ? 'Server checked at ' + snapshot.checkedAt.toLocaleTimeString() : 'Checking server status…'}</p>
      </div>
      <button type="button" aria-disabled={!snapshot} onClick={refresh}>Refresh status</button>
    </div>
    <PageTabs id={tabId} label="System status sections" tabs={statusTabs} selected={tab} onSelect={setTab} />
    <PageTabPanel id={tabId} tab="overview" selected={tab} tabIndex={0}>
      <div className="status-grid">
        <article className="workflow-tile" aria-labelledby="api-heading">
          <h2 id="api-heading">API</h2>
          <strong>{!snapshot ? 'Checking…' : health?.status === 'ok' ? 'Healthy' : 'Unavailable'}</strong>
          {snapshot?.health.status === 'rejected' && <p role="alert">{errorMessage(snapshot.health.reason)}</p>}
        </article>
        <article className="workflow-tile" aria-labelledby="repository-sharing-heading">
          <h2 id="repository-sharing-heading">Repository sharing</h2>
          <strong>{!snapshot ? 'Checking…' : sharing ? sharing.available ? 'Available' : sharing.configured ? 'Unavailable' : 'Not configured' : 'Unknown'}</strong>
          {snapshot?.sharing.status === 'rejected' ? <p role="alert">{errorMessage(snapshot.sharing.reason)}</p>
            : sharing?.message && <p>{sharing.message}</p>}
        </article>
      </div>
    </PageTabPanel>
    <PageTabPanel id={tabId} tab="execution" selected={tab} tabIndex={0}>
      <ExecutionStatus result={snapshot?.runtime} />
    </PageTabPanel>
    <PageTabPanel id={tabId} tab="windows" selected={tab} tabIndex={0}>
      <WindowsStatus integrations={integrations} githubAuth={githubAuth} />
    </PageTabPanel>
  </section>
}
