import { useEffect, useSyncExternalStore } from 'react'
import { ArrowUpDown, Clapperboard, Copy, FileText, Folder, Images, FolderSync, Globe, HardDrive, HeartPulse, History, ImageUp, LayoutGrid, Link2, MonitorSmartphone, Puzzle, ScrollText, Settings, Wand2 } from 'lucide-react'
import type { Page } from '../hooks/useRoute'
import { api, fileApi, isMobile, rulesApi, toolsApi, uploadLinksApi } from '../services/api'
import { useRole } from './session'

/** Every page the menu can hold, in the order it shows them. `about` says
 *  what a page is for, where people choose their pages. */
export const NAV: { page: Page; label: string; icon: typeof Folder; about: string }[] = [
  { page: 'overview', label: 'Overview', icon: LayoutGrid, about: 'Space, recent files and activity at a glance' },
  { page: 'globe', label: 'Globe', icon: Globe, about: 'Your devices on a live 3D Earth' },
  { page: 'files', label: 'Files', icon: Folder, about: 'Folders and files on all your devices' },
  { page: 'photos', label: 'Photos', icon: Images, about: 'Pictures by month, albums, places and memories' },
  { page: 'media', label: 'Media', icon: Clapperboard, about: 'Films, series and music to play' },
  { page: 'documents', label: 'Documents', icon: FileText, about: 'Search inside documents, by tag and date' },
  { page: 'storage', label: 'Storage', icon: HardDrive, about: 'The folders and drives HearthDrive shows' },
  { page: 'automation', label: 'Automation', icon: Wand2, about: 'Rules that sort and tidy files for you' },
  { page: 'plugins', label: 'Plugins', icon: Puzzle, about: 'Extra tools for your files' },
  { page: 'health', label: 'Drive health', icon: HeartPulse, about: 'Failing disks, low space and damaged files' },
  { page: 'devices', label: 'Devices', icon: MonitorSmartphone, about: 'Add devices and choose what they can see' },
  { page: 'sync', label: 'Sync', icon: FolderSync, about: 'Keep a folder the same on two devices' },
  { page: 'copies', label: 'Copies', icon: Copy, about: 'Extra copies of a folder on other devices' },
  { page: 'backups', label: 'Backups', icon: History, about: 'Backups you can go back to, day by day' },
  { page: 'backup', label: 'Backup', icon: ImageUp, about: 'Send this phone’s photos to a computer' },
  { page: 'shares', label: 'Sharing', icon: Link2, about: 'Shared folders, download and review links' },
  { page: 'transfers', label: 'Transfers', icon: ArrowUpDown, about: 'Copies and uploads under way' },
  { page: 'history', label: 'History', icon: ScrollText, about: 'Who did what, on all your devices' },
  { page: 'settings', label: 'Settings', icon: Settings, about: '' },
]

/** The same pages, as people choose them. */
export const GROUPS: { title: string; pages: Page[] }[] = [
  { title: 'Your files', pages: ['overview', 'photos', 'media', 'documents', 'storage'] },
  { title: 'Devices and sharing', pages: ['devices', 'globe', 'shares', 'transfers', 'history'] },
  { title: 'Keeping files safe', pages: ['backup', 'backups', 'sync', 'copies', 'health'] },
  { title: 'Extras', pages: ['automation', 'plugins'] },
]

/** Pages that need storage on this device. Plugins too: they are installed
 *  on, and run against, the storage of the computer that has them, and
 *  paired devices may not install them on a computer. */
const PHONELESS: Page[] = ['automation', 'plugins', 'sync', 'copies', 'backups']
/** Pages only phones have. */
const PHONE_ONLY: Page[] = ['backup']

/** The pages this device has, in the menu or not. */
export function pageAvailable(page: Page) {
  return isMobile() ? !PHONELESS.includes(page) : !PHONE_ONLY.includes(page)
}

/** Always in the menu: the files, and the way back to this choice. */
const ALWAYS: Page[] = ['files', 'settings']
/** In the menu until someone takes them out. */
const FROM_THE_START: Page[] = ['overview', 'globe', 'photos', 'devices', 'backup']

/** What someone turned on or off, and the pages with something set up on
 *  them (a sync, a share link), which show up without being asked for. */
interface Choice { on: Page[]; off: Page[]; used: Page[] }
const KEY = 'nexus.menu'
const NONE: Choice = { on: [], off: [], used: [] }

function read(): Choice {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<Choice> | null
    const list = (x: unknown) => (Array.isArray(x) ? NAV.map((n) => n.page).filter((p) => x.includes(p)) : [])
    if (v) return { on: list(v.on), off: list(v.off), used: list(v.used) }
  } catch { /* storage unavailable or damaged: the short menu */ }
  return NONE
}

let choice = read()
const listeners = new Set<() => void>()

function write(next: Choice) {
  choice = next
  try { localStorage.setItem(KEY, JSON.stringify(next)) } catch { /* kept until the window closes */ }
  listeners.forEach((l) => l())
}

// Another window of the same browser changed it.
window.addEventListener('storage', (e) => {
  if (e.key !== KEY) return
  choice = read()
  listeners.forEach((l) => l())
})

const without = (pages: Page[], page: Page) => pages.filter((p) => p !== page)

function shown(c: Choice, page: Page) {
  if (!pageAvailable(page)) return false
  return ALWAYS.includes(page) || c.on.includes(page) || (!c.off.includes(page) && (FROM_THE_START.includes(page) || c.used.includes(page)))
}

export function setInMenu(page: Page, on: boolean) {
  const rest = { on: without(choice.on, page), off: without(choice.off, page), used: choice.used }
  write(on ? { ...rest, on: [...rest.on, page] } : { ...rest, off: [...rest.off, page] })
}

/** Back to the short menu, plus the pages with something set up on them. */
export function resetMenu() {
  write({ ...NONE, used: choice.used })
}

/** Something was just set up on this page: it belongs in the menu now,
 *  unless someone took it out. */
export function markUsed(page: Page) {
  if (!choice.used.includes(page)) write({ ...choice, used: [...choice.used, page] })
}

const subscribe = (l: () => void) => {
  listeners.add(l)
  return () => { listeners.delete(l) }
}

/** Whether a page is in the menu. */
export function useMenu(): (page: Page) => boolean {
  const c = useSyncExternalStore(subscribe, () => choice)
  return (page) => shown(c, page)
}

export const inMenu = (page: Page) => shown(choice, page)

/** Asks this device which pages have something set up on them, and only what
 *  this person may see. A page whose answer fails (offline) stays as it was. */
async function findUsed(manages: boolean, writes: boolean) {
  const some = (list: Promise<unknown[]>) => list.then((l) => l.length > 0)
  const pairs = api.syncPairs()
  const checks: [Page, Promise<boolean>][] = [
    ['sync', pairs.then((l) => l.some((p) => p.mode !== 'copy'))],
    ['copies', pairs.then((l) => l.some((p) => p.mode === 'copy'))],
    ['backups', some(api.snapshotSets())],
    ['automation', manages ? some(rulesApi.list()) : Promise.resolve(false)],
    ['plugins', !manages ? Promise.resolve(false) : toolsApi.plugins().then((l) => l.store.some((p) => p.installed) || l.plugins.some((p) => p.enabled))],
    ['shares', Promise.allSettled([
      api.sharedWithMe(),
      ...(writes ? [fileApi().shares(), uploadLinksApi.list()] : []),
      ...(manages ? [api.sharedFolders()] : []),
    ]).then((all) => {
      if (all.some((r) => r.status === 'fulfilled' && r.value.length > 0)) return true
      if (all.some((r) => r.status === 'rejected')) throw new Error('not known')
      return false
    })],
  ]
  const found = await Promise.allSettled(checks.map(([, c]) => c))
  let used = choice.used
  found.forEach((r, i) => {
    const page = checks[i][0]
    if (r.status === 'fulfilled' && r.value !== used.includes(page)) used = r.value ? [...used, page] : without(used, page)
  })
  if (used !== choice.used) write({ ...choice, used })
}

/** Looks once per start. A phone holds nothing of its own to look for. */
export function useFindUsed() {
  const { manages, writes } = useRole()
  useEffect(() => {
    if (!isMobile()) void findUsed(manages, writes)
  }, [manages, writes])
}
