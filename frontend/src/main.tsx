import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { App } from './app/App'
import { AppearanceProvider } from './app/Appearance'
import '@fontsource-variable/geist'
import '@xyflow/react/dist/style.css'
import './styles/app.css'
import './styles/graphite.css'

createRoot(document.getElementById('root')!).render(<StrictMode><AppearanceProvider><App /></AppearanceProvider></StrictMode>)
