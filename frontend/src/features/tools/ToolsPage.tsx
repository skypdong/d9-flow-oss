import { useState } from 'react'
import { ArrowLeft, Bot, MessageSquareText, Workflow as WorkflowIcon } from 'lucide-react'
import { PromptCreator } from './PromptCreator'
import { AgentCreator } from './AgentCreator'
import { WorkflowCreator } from './WorkflowCreator'
import type { Workflow } from '../workflows/graph'
import type { AgentDraft } from '../../lib/catalogs'

/**
 * Lists guided workspace tools and hands completed drafts to the editor that uses them.
 */
export function ToolsPage({ onUsePrompt, onUseAgent, onUseWorkflow, onDirty }: {
  onUsePrompt: (prompt: string) => void; onUseAgent: (agent: AgentDraft) => void
  onUseWorkflow: (workflow: Workflow) => void; onDirty: (dirty: boolean) => void
}) {
  const [open, setOpen] = useState<'prompt' | 'agent' | 'workflow' | null>(null)
  const [dirty, setDirty] = useState(false)

  /**
   * Applies the shared navigation guard while a tool draft is open.
   */
  function changeDirty(value: boolean) {
    setDirty(value)
    onDirty(value)
  }

  /**
   * Returns to the tool list after discarding the local draft.
   */
  function close() {
    if (dirty && !window.confirm('Discard unsaved ' + open + ' changes?')) return
    setOpen(null)
    changeDirty(false)
  }

  return <section className="page tools-page">
    <div className="page-heading">
      <div><div className="eyebrow">CREATE AND EXPLORE</div><h1>Tools</h1>
        {!open && <p className="muted">Create prompts, agents, and workflows for your work.</p>}</div>
      {open && <button type="button" className="tools-back" onClick={close}><ArrowLeft size={15} aria-hidden="true" />Back to tools</button>}
    </div>
    {open === 'prompt' ? <PromptCreator actionLabel="Use in new run" onUse={onUsePrompt} onDirty={changeDirty} />
      : open === 'agent' ? <AgentCreator onUse={onUseAgent} onDirty={changeDirty} />
      : open === 'workflow' ? <WorkflowCreator onUse={onUseWorkflow} onDirty={changeDirty} />
      : <div className="workflow-grid tools-grid">
        <article className="workflow-tile tool-tile">
          <span className="tool-icon"><MessageSquareText size={20} aria-hidden="true" /></span>
          <h2>Prompt creator</h2>
          <p>Describe what you need to create an editable prompt.</p>
          <button type="button" onClick={() => setOpen('prompt')}>Open prompt creator</button>
        </article>
        <article className="workflow-tile tool-tile">
          <span className="tool-icon"><Bot size={20} aria-hidden="true" /></span>
          <h2>Agent creator</h2>
          <p>Choose a role or goal to draft an agent’s responsibilities and boundaries.</p>
          <button type="button" onClick={() => setOpen('agent')}>Open agent creator</button>
        </article>
        <article className="workflow-tile tool-tile">
          <span className="tool-icon"><WorkflowIcon size={20} aria-hidden="true" /></span>
          <h2>Workflow creator</h2>
          <p>Start with a role or goal, then edit the suggested steps in the Workflow Editor.</p>
          <button type="button" onClick={() => setOpen('workflow')}>Open workflow creator</button>
        </article>
      </div>}
  </section>
}
