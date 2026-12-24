import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import './styles/index.css'
import './stores/theme'
import { App } from './App'

// The app was updated while this window was open, and the part it wants to
// load is gone: start over with the new version, once.
window.addEventListener('vite:preloadError', (e) => {
  const last = Number(sessionStorage.getItem('nexus-reloaded') ?? 0)
  if (Date.now() - last < 60_000) return
  e.preventDefault()
  sessionStorage.setItem('nexus-reloaded', String(Date.now()))
  window.location.reload()
})

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <App />
  </StrictMode>,
)
