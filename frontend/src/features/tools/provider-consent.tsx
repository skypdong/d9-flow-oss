import { useEffect, useState } from 'react'
import { errorMessage, request } from '../../lib/api'

type Binding = { configurationId: string; provider: string; model: string }
type State = { binding: Binding | null; message: string }

/** Identifies the exact server configuration before the user sends a creator request. */
export function useProviderConsent(enabled: boolean): State {
  const [state, setState] = useState<State>({ binding: null, message: '' })
  useEffect(() => {
    if (!enabled) { setState({ binding: null, message: '' }); return }
    let active = true
    setState({ binding: null, message: 'Checking the active AI provider…' })
    request<{ configured: boolean; provider: string | null; model: string | null; configurationId: string | null }>('/api/settings/ai/provider')
      .then(value => {
        if (!active) return
        if (!value.configured || !value.provider || !value.model || !value.configurationId) {
          setState({ binding: null, message: 'AI improvement is not configured. Configure a provider in Settings or turn AI off.' }); return
        }
        setState({ binding: { provider: value.provider, model: value.model, configurationId: value.configurationId }, message: '' })
      }).catch(failure => { if (active) setState({ binding: null, message: errorMessage(failure) }) })
    return () => { active = false }
  }, [enabled])
  return state
}

export function ProviderConsent({ state, details }: { state: State; details: string }) {
  return <p className="muted" role="status">{state.binding
    ? `Provider: ${state.binding.provider}; model: ${state.binding.model}. Sending ${details} uses tokens.`
    : state.message}</p>
}
