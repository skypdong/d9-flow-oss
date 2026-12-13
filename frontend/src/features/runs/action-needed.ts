import type { RunActionNeeded, RunSummary } from '../../lib/runs'

const labels: Record<RunActionNeeded, string> = {
  'simulation-review': 'Simulation review needed',
  'simulation-deployment': 'Simulation deployment result needed',
  'simulation-plan': 'Sample plan approval needed',
  'simulation-human-review': 'Simulation review needed',
  'analysis-input': 'Input needed',
  'analysis-review': 'Artifact review needed',
}

/** Only display server-projected, current requests; older servers omit the field. */
export function actionNeeded(run: RunSummary): { kind: RunActionNeeded; label: string } | null {
  const kind = run.actionNeeded
  return !run.outputsStale && kind && Object.hasOwn(labels, kind) ? { kind, label: labels[kind] } : null
}
