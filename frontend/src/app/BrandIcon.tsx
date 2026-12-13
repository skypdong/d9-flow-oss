import { Layers3, Orbit, Sparkles, Workflow } from 'lucide-react'

const icons = { flow: Workflow, spark: Sparkles, orbit: Orbit, layers: Layers3 }

/** Decorative branding icon; the adjacent display name identifies the app. */
export function BrandIcon({ icon }: { icon: string }) {
  if (icon.startsWith('data:image/')) return <img src={icon} alt="" />
  const Icon = icons[icon as keyof typeof icons] || Workflow
  return <Icon size={19} aria-hidden="true" />
}
