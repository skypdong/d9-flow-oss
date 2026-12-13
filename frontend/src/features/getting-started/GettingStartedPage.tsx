import { ArrowRight, Bot, CircleCheck, Play, Settings, Workflow } from 'lucide-react'

export function GettingStartedPage({ onProviders, onAgent, onWorkflow, onRun, onStatus, onRuns }: {
  onProviders: () => void; onAgent: () => void; onWorkflow: () => void
  onRun: () => void; onStatus: () => void; onRuns: () => void
}) {
  const steps = [
    { title: 'Set up an AI provider', description: 'Connect a provider if you want to use AI-assisted creation. Local tools and supported simulations can be used without one.', action: 'Open AI providers', onClick: onProviders, icon: Settings },
    { title: 'Choose your agents', description: 'Use a built-in agent or create one with the role, instructions, and model preferences your work needs.', action: 'Create an agent', onClick: onAgent, icon: Bot },
    { title: 'Build a workflow', description: 'Add steps, assign agents and skills, and connect the steps in the order you need.', action: 'Create a workflow', onClick: onWorkflow, icon: Workflow },
    { title: 'Create a run', description: 'Describe your work, choose a workflow, and save the run so you can review its progress.', action: 'Create a run', onClick: onRun, icon: Play },
  ]

  return <section className="page getting-started">
    <div className="page-heading"><div><div className="eyebrow">YOUR WORKSPACE GUIDE</div>
      <h1>Getting started</h1>
      <p className="muted">From an idea to a run, follow these steps at your own pace.</p>
    </div></div>
    <section aria-labelledby="getting-started-path">
      <h2 id="getting-started-path">Set up your first workflow</h2>
      <ol className="getting-started-path">
        {steps.map(({ title, description, action, onClick, icon: Icon }) => <li key={title}>
          <article className="workflow-tile getting-started-card">
            <Icon size={22} aria-hidden="true" />
            <h3>{title}</h3><p>{description}</p>
            <button type="button" onClick={onClick}>{action} <ArrowRight size={15} aria-hidden="true" /></button>
          </article>
        </li>)}
      </ol>
    </section>
    <section className="workflow-tile getting-started-review" aria-labelledby="getting-started-review">
      <CircleCheck size={22} aria-hidden="true" />
      <div><h2 id="getting-started-review">Review your run</h2>
        <p>Open a run to review its activity and artifacts. Look for Action needed when a supported simulation requests your decision.</p>
        <p>Simulations produce sample output and do not run agents or change code. Check System status for the execution capabilities available in your environment.</p>
        <div className="catalog-actions"><button type="button" onClick={onRuns}>View runs</button><button type="button" onClick={onStatus}>Open System status</button></div>
      </div>
    </section>
  </section>
}
