import { useMemo, useState } from 'react'
import { ArrowDown, ArrowUp, FolderOpen, MapPin, Search, Settings2, X } from 'lucide-react'
import { api, peerPrefix, thisDevice, type Device, type Job } from '../services/api'
import { ProgressBar, StatusDot, Badge, Button, IconButton, Input, cx } from '../components/ui'
import { routeParts } from '../components/Pairing'
import { toast, toastError } from '../components/Toasts'
import { formatBytes, formatRelative } from '../lib/format'
import { navigate } from '../hooks/useRoute'
import { isActive } from '../hooks/useJobs'
import type { Transfer } from '../stores/transfers'
import { CITIES, type Placed } from './places'

/** Speeds of the last minute, as measured. */
export interface Sample { rx: number; tx: number }

function Speeds({ samples }: { samples: Sample[] }) {
  const most = Math.max(64 * 1024, ...samples.map((s) => Math.max(s.rx, s.tx)))
  const line = (of: (s: Sample) => number) =>
    samples.map((s, i) => `${i ? 'L' : 'M'}${(100 - (samples.length - 1 - i) * (100 / 59)).toFixed(2)} ${(30 - (of(s) / most) * 28).toFixed(2)}`).join('')
  const now = samples[samples.length - 1] ?? { rx: 0, tx: 0 }
  return (
    <div>
      <div className="flex justify-between text-[12px] tabular">
        <span className="flex items-center gap-1"><ArrowDown className="size-3.5 text-accent" /><span className="text-subtle">Receiving</span> {formatBytes(now.rx)}/s</span>
        <span className="flex items-center gap-1"><ArrowUp className="size-3.5 text-muted" /><span className="text-subtle">Sending</span> {formatBytes(now.tx)}/s</span>
      </div>
      <svg viewBox="0 0 100 31" preserveAspectRatio="none" className="mt-1.5 h-12 w-full rounded bg-elevated/60" role="img" aria-label="Speed over the last minute">
        <path d={line((s) => s.tx)} fill="none" stroke="var(--nx-muted)" strokeWidth="1.2" vectorEffect="non-scaling-stroke" />
        <path d={line((s) => s.rx)} fill="none" stroke="var(--nx-accent)" strokeWidth="1.6" vectorEffect="non-scaling-stroke" />
      </svg>
      <div className="mt-0.5 flex justify-between text-[11px] text-subtle"><span>A minute ago</span><span>Now</span></div>
    </div>
  )
}

function PlacePicker({ device, onDone, onPoint }: { device: Device; onDone: () => void; onPoint: () => void }) {
  const [text, setText] = useState('')
  const found = useMemo(() => {
    const t = text.trim().toLowerCase()
    return t ? CITIES.filter((c) => c.name.toLowerCase().includes(t)).sort((a, b) => Number(b.name.toLowerCase().startsWith(t)) - Number(a.name.toLowerCase().startsWith(t))).slice(0, 6) : []
  }, [text])
  const save = async (body: Parameters<typeof api.updateDevice>[1]) => {
    try {
      await api.updateDevice(device.id, body)
      toast(body.place ? `${device.name} is now shown in ${body.place.name}` : `${device.name} is shown by its time zone`)
      onDone()
    } catch (e) {
      toastError(e)
    }
  }
  return (
    <div className="space-y-2 rounded-md border border-line bg-elevated/60 p-3">
      <label className="relative block">
        <Search className="absolute top-2 left-2.5 size-4 text-subtle" />
        <Input autoFocus aria-label="City" placeholder="A city nearby" className="pl-8" value={text} onChange={(e) => setText(e.target.value)} />
      </label>
      {found.length > 0 && (
        <ul>
          {found.map((c) => (
            <li key={c.zone}>
              <button className="flex w-full justify-between gap-2 rounded px-2 py-1 text-left hover:bg-hover" onClick={() => void save({ place: { lat: c.lat, lon: c.lon, name: c.name } })}>
                <span>{c.name}</span><span className="truncate text-subtle">{c.region}</span>
              </button>
            </li>
          ))}
        </ul>
      )}
      {text.trim() && !found.length && <p className="text-[12px] text-subtle">Not in the list. Point at it on the globe instead.</p>}
      <div className="flex flex-wrap gap-2">
        <Button size="sm" icon={<MapPin className="size-3.5" />} onClick={onPoint}>Point at it on the globe</Button>
        {device.place && <Button size="sm" variant="ghost" onClick={() => void save({ clear_place: true })}>Use its time zone</Button>}
        <Button size="sm" variant="ghost" onClick={onDone}>Cancel</Button>
      </div>
      <p className="text-[11.5px] text-subtle">Kept on this {thisDevice()} only.</p>
    </div>
  )
}

const BY = { person: 'chosen here', zone: 'by its time zone', guess: 'not reported yet; shown near this device' }

export function Inspector({ placed, main, samples, jobs, uploads, canManage, onClose, onPoint, onSelect, peers }: {
  placed: Placed
  main: Placed
  samples: Sample[]
  jobs: Job[]
  uploads: Transfer[]
  canManage: boolean
  onClose: () => void
  onPoint: () => void
  onSelect: (id: string) => void
  peers: Placed[]
}) {
  const [moving, setMoving] = useState(false)
  const d = placed.device
  const mine = jobs.filter((j) => isActive(j) && (d.is_local ? (j.devices?.length ?? 0) > 0 : j.devices?.includes(d.id)))
  const sends = uploads.filter((t) => (t.status === 'uploading' || t.status === 'queued') && t.prefix === (d.is_local ? '' : peerPrefix(d.id)))
  const route = d.route ? routeParts(d.route) : null
  const online = peers.filter((p) => p.device.online)
  return (
    <section aria-label={`About ${d.name}`} className="flex max-h-full flex-col overflow-hidden rounded-xl border border-line-strong/70 bg-panel/85 shadow-2xl shadow-black/60 backdrop-blur-md">
      <header className="flex items-start gap-2 px-4 pt-3.5 pb-3">
        <div className="min-w-0 flex-1">
          <div className="truncate text-[16px] font-semibold">{d.name}</div>
          <div className="mt-0.5 flex items-center gap-1.5 text-[12px] text-muted">
            <StatusDot tone={d.blocked_at !== null ? 'error' : d.online ? 'online' : 'offline'} />
            {d.is_local ? `This ${thisDevice()}` : d.blocked_at !== null ? 'Blocked' : d.online ? 'Connected' : d.last_seen ? `Offline · seen ${formatRelative(d.last_seen)}` : 'Offline · not seen yet'}
          </div>
        </div>
        <IconButton label="Close" onClick={onClose}><X className="size-4" /></IconButton>
      </header>
      <div className="min-h-0 space-y-4 overflow-auto px-4 pb-4">
        {!d.is_local && d.online && <Speeds samples={samples} />}
        {!d.is_local && !d.online && d.unreachable && d.blocked_at === null && <p className="rounded-md bg-elevated px-3 py-2 text-[12px] text-muted">{d.unreachable.reason}</p>}
        <dl className="grid grid-cols-2 gap-3 text-[12px]">
          {!d.is_local && (
            <>
              <div><dt className="text-subtle">Connection</dt><dd className="mt-0.5">{!d.online ? 'None' : route ? (route.kind === 'Direct' ? 'Direct' : 'Through a relay') : 'Connected'}</dd></div>
              <div><dt className="text-subtle">Delay</dt><dd className="mt-0.5 tabular">{d.online && d.latency_ms != null ? `${d.latency_ms} ms` : '—'}</dd></div>
              <div><dt className="text-subtle">Paired</dt><dd className="mt-0.5">{formatRelative(d.paired_at)}</dd></div>
              <div><dt className="text-subtle">Version</dt><dd className="mt-0.5">{d.version ?? '—'}</dd></div>
            </>
          )}
          <div className="col-span-2">
            <dt className="text-subtle">Place</dt>
            <dd className="mt-0.5 flex items-center gap-2">
              <span className="min-w-0 flex-1">{placed.spot.by === 'guess' ? 'Not known' : placed.spot.name} <span className="text-subtle">· {placed.spot.by === 'guess' && d.is_local ? 'not known' : BY[placed.spot.by]}</span></span>
              {canManage && !moving && <button className="shrink-0 font-medium text-accent hover:underline" onClick={() => setMoving(true)}>Change</button>}
            </dd>
          </div>
        </dl>
        {moving && <PlacePicker device={d} onDone={() => setMoving(false)} onPoint={() => { setMoving(false); onPoint() }} />}

        {(mine.length > 0 || sends.length > 0) && (
          <div>
            <h3 className="mb-1.5 text-[12px] font-medium text-muted">Moving right now</h3>
            <ul className="space-y-2.5">
              {mine.slice(0, 5).map((j) => (
                <li key={j.id} className="text-[12px]">
                  <div className="flex justify-between gap-2"><span className="truncate">{j.title}</span><span className="shrink-0 text-subtle tabular">{j.status === 'running' ? `${Math.floor((j.bytes_done / (j.bytes_total || 1)) * 100)}%` : j.status === 'paused' ? 'Paused' : 'Waiting'}</span></div>
                  <ProgressBar className="mt-1" value={j.bytes_done / (j.bytes_total || 1)} />
                </li>
              ))}
              {sends.length > 0 && (
                <li className="text-[12px]">
                  <div className="flex justify-between gap-2"><span className="truncate">{sends.length === 1 ? `Uploading ${sends[0].name}` : `Uploading ${sends.length} files`}</span></div>
                  <ProgressBar className="mt-1" value={sends.reduce((s, t) => s + t.loaded, 0) / (sends.reduce((s, t) => s + t.size, 0) || 1)} />
                </li>
              )}
            </ul>
          </div>
        )}

        {d.is_local && (
          <div>
            <h3 className="mb-1 text-[12px] font-medium text-muted">Connections</h3>
            {peers.length === 0 ? (
              <p className="text-[12px] text-subtle">No paired devices yet.</p>
            ) : (
              <ul className="-mx-2">
                {[...online, ...peers.filter((p) => !p.device.online)].map((p) => (
                  <li key={p.device.id}>
                    <button className="flex w-full items-center gap-2 rounded-md px-2 py-1.5 text-left hover:bg-hover" onClick={() => onSelect(p.device.id)}>
                      <StatusDot tone={p.device.online ? 'online' : 'offline'} />
                      <span className="min-w-0 flex-1 truncate">{p.device.name}</span>
                      <span className={cx('text-[12px] tabular', p.device.online ? 'text-muted' : 'text-subtle')}>{p.device.online ? `${p.device.latency_ms ?? '—'} ms` : 'Offline'}</span>
                    </button>
                  </li>
                ))}
              </ul>
            )}
          </div>
        )}
        {!d.is_local && <p className="text-[12px] text-subtle">Linked to {main.device.name}, end-to-end encrypted.</p>}
        <div className="flex flex-wrap gap-2">
          {!d.is_local && d.online && <Button size="sm" variant="primary" icon={<FolderOpen className="size-3.5" />} onClick={() => navigate('files', { device: d.id })}>Browse files</Button>}
          <Button size="sm" icon={<Settings2 className="size-3.5" />} onClick={() => navigate('devices')}>Devices</Button>
        </div>
        {d.introduced_by && <Badge>Introduced by another device</Badge>}
      </div>
    </section>
  )
}
