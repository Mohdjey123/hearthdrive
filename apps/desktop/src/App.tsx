import { Suspense, useEffect } from 'react'
import { RefreshCw } from 'lucide-react'
import { navigate, useRoute } from './hooks/useRoute'
import { SessionProvider, useSession } from './stores/session'
import { BottomNav, Sidebar, Logo } from './components/Sidebar'
import { inMenu, pageAvailable, useFindUsed } from './stores/menu'
import { androidBridge, isMobile } from './services/api'
import { ErrorText } from './components/ErrorText'
import { Toasts } from './components/Toasts'
import { Button, Spinner } from './components/ui'
import { Overview } from './pages/Overview'
import { Files } from './pages/Files'
import { Duplicates, Automation, Plugins, Photos, Media, Documents, Storage, Globe, Devices, Transfers, Sync, Backup, Backups, Copies, Health, Shares, History, Settings, Terminal, Setup, Login, loadPagesWhenIdle } from './pages/lazy'
import { ShareInbox } from './components/ShareInbox'
import { ScanInbox } from './components/ScanInbox'
import { UpdateBanner } from './components/Updates'
import { TitleBar, hasTitleBar } from './components/TitleBar'

/** Opens the page a home-screen shortcut points at (Android app). */
function useLaunchRoute() {
  useEffect(() => {
    const bridge = androidBridge()
    if (!bridge?.takeLaunchRoute) return
    const go = () => {
      const route = bridge.takeLaunchRoute?.()
      if (route) window.location.hash = `/${route}`
    }
    go()
    window.addEventListener('nexus-route', go)
    return () => window.removeEventListener('nexus-route', go)
  }, [])
}

function Shell() {
  const route = useRoute()
  useLaunchRoute()
  useEffect(loadPagesWhenIdle, [])
  useFindUsed()
  // Without an address the app opens on Overview, or on Files for someone
  // who took Overview out of the menu.
  useEffect(() => {
    if (!window.location.hash && !inMenu('overview')) navigate('files')
  }, [])
  // A phone holds no storage of its own: it opens on the files of the
  // computers it is paired with.
  const page = pageAvailable(route.page) ? route.page : isMobile() ? 'files' : 'overview'
  return (
    <div className="safe-area flex h-full flex-col md:flex-row">
      <Sidebar current={page} />
      <main className="min-h-0 min-w-0 flex-1 overflow-auto overscroll-contain p-4 md:p-6">
        <UpdateBanner />
        <Suspense fallback={<div className="flex h-40 items-center justify-center"><Spinner /></div>}>
        {page === 'overview' && <Overview />}
        {page === 'files' && <Files route={route} />}
        {page === 'duplicates' && <Duplicates route={route} />}
        {page === 'automation' && <Automation />}
        {page === 'plugins' && <Plugins />}
        {page === 'photos' && <Photos route={route} />}
        {page === 'media' && <Media route={route} />}
        {page === 'documents' && <Documents route={route} />}
        {page === 'storage' && <Storage route={route} />}
        {page === 'globe' && <Globe />}
        {page === 'devices' && <Devices />}
        {page === 'sync' && <Sync />}
        {page === 'backups' && <Backups />}
        {page === 'copies' && <Copies />}
        {page === 'health' && <Health />}
        {page === 'backup' && <Backup />}
        {page === 'shares' && <Shares />}
        {page === 'transfers' && <Transfers />}
        {page === 'history' && <History route={route} />}
        {page === 'settings' && <Settings />}
        {page === 'terminal' && <Terminal route={route} />}
        </Suspense>
      </main>
      <BottomNav current={page} />
      {isMobile() && <ShareInbox />}
      {isMobile() && <ScanInbox />}
    </div>
  )
}

function Root() {
  const { phase, reload } = useSession()
  switch (phase.kind) {
    case 'loading':
      return (
        <div className="flex h-full flex-col items-center justify-center gap-4">
          <Logo className="size-10 text-accent" />
          <Spinner />
        </div>
      )
    case 'error':
      return (
        <div className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
          <Logo className="size-10 text-accent" />
          <div className="text-[15px] font-semibold">{isMobile() ? "HearthDrive couldn’t start" : "Can’t reach the HearthDrive service"}</div>
          <p className="max-w-md text-muted"><ErrorText text={phase.message} /></p>
          <Button icon={<RefreshCw className="size-3.5" />} onClick={() => void reload()}>Try again</Button>
        </div>
      )
    case 'setup':
      return <Suspense><Setup defaultName={phase.nodeName} /></Suspense>
    case 'login':
      return <Suspense><Login nodeName={phase.nodeName} /></Suspense>
    case 'ready':
      return <Shell />
  }
}

export function App() {
  return (
    <SessionProvider>
      {hasTitleBar() ? (
        <div className="flex h-full flex-col">
          <TitleBar />
          <div className="min-h-0 flex-1">
            <Root />
          </div>
        </div>
      ) : (
        <Root />
      )}
      <Toasts />
    </SessionProvider>
  )
}
