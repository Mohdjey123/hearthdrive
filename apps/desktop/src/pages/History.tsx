import { useEffect, useRef, useState } from 'react'
import { Download, ScrollText } from 'lucide-react'
import { api, type HistoryDevice, type HistoryEntry, type HistorySearch } from '../services/api'
import type { Route } from '../hooks/useRoute'
import { ACTIONS } from '../lib/activity'
import { formatCount } from '../lib/format'
import { saveUrl } from '../components/FilePreview'
import { toast, toastError } from '../components/Toasts'
import { Button, EmptyState, ErrorNote, Input, PageHeader, Spinner } from '../components/ui'

/** What people look for, by how the actions begin. */
const KINDS: { id: string; label: string; starts: string }[] = [
  { id: 'files', label: 'Files', starts: 'file.,archive.,document.edited,album.,folder.created,folder.encrypted,folder.decrypted,rule.run,command.' },
  { id: 'sharing', label: 'Sharing and comments', starts: 'share.,upload_link.,folder.shared,folder.unshared,folder.share.,comment.,album.shared' },
  { id: 'people', label: 'Sign-ins and accounts', starts: 'auth.,user.,group.,setup.,token.' },
  { id: 'devices', label: 'Devices', starts: 'device.,devices.,network.,terminal.' },
  { id: 'safety', label: 'Backups, sync and storage', starts: 'backup.,copy.,sync.,storage.' },
  { id: 'settings', label: 'Settings and updates', starts: 'update.,updates.,system.,vdrive.,plugin.,programs.,video.,documents.,transfers.,rule.,history.' },
]

const select = 'h-8 rounded-md border border-line bg-bg px-2 text-fg outline-none focus:border-accent'

const day = (ms: number) => new Date(ms).toLocaleDateString([], { weekday: 'long', day: 'numeric', month: 'long', year: 'numeric' })
const time = (ms: number) => new Date(ms).toLocaleTimeString([], { hour: '2-digit', minute: '2-digit' })
/** Midnight here at the start of `2026-12-24`, or of the day after. */
const dayStart = (date: string, plus = 0) => {
  const [y, m, d] = date.split('-').map(Number)
  return y && m && d ? new Date(y, m - 1, d + plus).getTime() : undefined
}

const list = (names: string[]) => names.join(names.length === 2 ? ' and ' : ', ')

/** Which devices are missing from the answer, or show only a part. */
function Missing({ devices }: { devices: HistoryDevice[] }) {
  const named = (f: (d: HistoryDevice) => boolean) => devices.filter(f).map((d) => d.name)
  const offline = named((d) => d.state === 'offline')
  const old = named((d) => d.state === 'old')
  const refused = named((d) => d.state === 'refused')
  const files = named((d) => d.state === 'ok' && d.sees === 'files')
  const own = named((d) => d.state === 'ok' && d.sees === 'own')
  const lines = [
    offline.length && `${list(offline)} cannot be reached, so what happened there is missing.`,
    old.length && `${list(old)} ${old.length === 1 ? 'needs' : 'need'} a newer HearthDrive to be included.`,
    refused.length && `${list(refused)} did not allow this device to ask.`,
    files.length && `From ${list(files)}: files and sharing, without sign-ins and accounts. Those need the administrator role there.`,
    own.length && `From ${list(own)}: only what you did yourself.`,
  ].filter(Boolean)
  if (!lines.length) return null
  return <div className="mb-4 space-y-1 text-[12.5px] text-muted">{lines.map((l) => <p key={l as string}>{l}</p>)}</div>
}

/** What happened on this and all paired devices. */
export function History({ route }: { route: Route }) {
  const [text, setText] = useState('')
  const [words, setWords] = useState('')
  const [kind, setKind] = useState(() => route.params.get('show') ?? '')
  const [device, setDevice] = useState('')
  const [from, setFrom] = useState('')
  const [until, setUntil] = useState('')
  const [entries, setEntries] = useState<HistoryEntry[] | null>(null)
  const [more, setMore] = useState(false)
  const [devices, setDevices] = useState<HistoryDevice[]>([])
  /** Every device there is, while the list shows only one. */
  const [known, setKnown] = useState<HistoryDevice[]>([])
  const [error, setError] = useState('')
  const [busy, setBusy] = useState<'more' | 'csv' | 'json' | null>(null)
  const turn = useRef(0)

  useEffect(() => {
    const t = setTimeout(() => setWords(text.trim()), 300)
    return () => clearTimeout(t)
  }, [text])

  const search: HistorySearch = {
    q: words,
    kinds: KINDS.find((k) => k.id === kind)?.starts,
    device,
    from: from ? dayStart(from) : undefined,
    until: until ? dayStart(until, 1) : undefined,
  }
  const key = JSON.stringify(search)

  useEffect(() => {
    const mine = ++turn.current
    setError('')
    api
      .history(search)
      .then((page) => {
        if (mine !== turn.current) return
        setEntries(page.entries)
        setMore(page.more)
        setDevices(page.devices)
        if (!device) setKnown(page.devices)
      })
      .catch((e) => mine === turn.current && setError((e as Error).message))
  }, [key])

  const older = async () => {
    const mine = turn.current
    setBusy('more')
    try {
      const page = await api.history(search, entries?.at(-1))
      if (mine !== turn.current) return
      setEntries((all) => [...(all ?? []), ...page.entries])
      setMore(page.more)
      setDevices(page.devices)
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(null)
    }
  }

  const save = async (format: 'csv' | 'json') => {
    setBusy(format)
    try {
      const made = await api.exportHistory(format, search)
      await saveUrl(made.url, made.filename)
      toast(made.cut ? `Saved the newest ${formatCount(made.entries)} entries. Choose dates to save older ones.` : `Saved ${formatCount(made.entries)} entries`)
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(null)
    }
  }

  const filtered = !!(words || kind || device || from || until)
  let shown = ''
  return (
    <div>
      <PageHeader
        title="History"
        subtitle="What happened on this and your paired devices"
        actions={
          <>
            <Button icon={<Download className="size-3.5" />} loading={busy === 'csv'} disabled={!entries?.length} onClick={() => void save('csv')} title="For Excel and other spreadsheets">
              Save as CSV
            </Button>
            <Button loading={busy === 'json'} disabled={!entries?.length} onClick={() => void save('json')} title="For programs">JSON</Button>
          </>
        }
      />
      <div className="mb-4 flex flex-wrap items-center gap-2">
        <Input
          type="search"
          aria-label="Search the history"
          placeholder="A name, a file, or what happened"
          value={text}
          onChange={(e) => setText(e.target.value)}
          className="min-w-52 flex-1 basis-52"
        />
        <select aria-label="Kind" value={kind} onChange={(e) => setKind(e.target.value)} className={select}>
          <option value="">Everything</option>
          {KINDS.map((k) => <option key={k.id} value={k.id}>{k.label}</option>)}
        </select>
        {known.length > 1 && (
          <select aria-label="Device" value={device} onChange={(e) => setDevice(e.target.value)} className={select}>
            <option value="">All devices</option>
            {known.map((d) => <option key={d.id} value={d.id}>{d.name}</option>)}
          </select>
        )}
        <label className="flex items-center gap-1.5 text-muted">From <input type="date" value={from} max={until || undefined} onChange={(e) => setFrom(e.target.value)} className={select} /></label>
        <label className="flex items-center gap-1.5 text-muted">to <input type="date" value={until} min={from || undefined} onChange={(e) => setUntil(e.target.value)} className={select} /></label>
        {filtered && (
          <Button variant="ghost" size="sm" onClick={() => { setText(''); setWords(''); setKind(''); setDevice(''); setFrom(''); setUntil('') }}>Clear</Button>
        )}
      </div>
      <Missing devices={devices} />
      {error ? (
        <ErrorNote>{error}</ErrorNote>
      ) : !entries ? (
        <Spinner />
      ) : entries.length === 0 ? (
        <EmptyState icon={<ScrollText className="size-8" />} title={filtered ? 'Nothing found' : 'Nothing here yet'}>
          {filtered ? 'Try other words, or a longer time.' : 'What happens to files, shares and accounts is listed here.'}
        </EmptyState>
      ) : (
        <>
          <ul className="rounded-lg border border-line bg-panel" aria-label="History">
            {entries.map((e) => {
              const d = day(e.timestamp)
              const heading = d !== shown
              shown = d
              return (
                <li key={`${e.device_id}:${e.id}`} className="border-b border-line last:border-b-0">
                  {heading && <h2 className="border-b border-line bg-elevated px-4 py-1.5 text-[12px] font-semibold text-muted first:rounded-t-lg">{d}</h2>}
                  <div className="grid grid-cols-[4.5rem_minmax(0,1fr)] items-baseline gap-x-3 px-4 py-2 md:grid-cols-[4.5rem_13rem_minmax(0,1fr)_14rem]">
                    <span className="text-[12px] whitespace-nowrap text-subtle tabular">{time(e.timestamp)}</span>
                    <span className={e.action === 'auth.failed' ? 'font-medium text-danger' : 'font-medium'}>{ACTIONS[e.action] ?? e.action}</span>
                    <span className="col-start-2 min-w-0 break-words text-muted md:col-start-auto md:truncate" title={e.resource ?? undefined}>{e.resource}</span>
                    <span className="col-start-2 min-w-0 truncate text-[12px] text-subtle md:col-start-auto md:text-right">
                      {e.username ? `${e.username} · ` : ''}{e.device}
                    </span>
                  </div>
                </li>
              )
            })}
          </ul>
          {more && <div className="mt-3 text-center"><Button loading={busy === 'more'} onClick={() => void older()}>Show older</Button></div>}
        </>
      )}
    </div>
  )
}
