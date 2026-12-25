import { type CSSProperties, useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ArrowDown, ArrowUp, LocateFixed, Minus, Plus, QrCode } from 'lucide-react'
import { api, isMobile, thisDevice, type Device, type DeviceActivity } from '../services/api'
import { subscribe } from '../services/events'
import { useResource } from '../hooks/useResource'
import { useJobs } from '../hooks/useJobs'
import { navigate } from '../hooks/useRoute'
import { useRole } from '../stores/session'
import { useTransfers } from '../stores/transfers'
import { routeParts } from '../components/Pairing'
import { toast, toastError } from '../components/Toasts'
import { Button, ErrorNote, IconButton, StatusDot, cx } from '../components/ui'
import { formatBytes } from '../lib/format'
import { canDraw, Globe as Scene, QUIET, type OnScreen } from '../globe/scene'
import { placeAll, type Placed } from '../globe/places'
import { Inspector, type Sample } from '../globe/Inspector'

/** The paired devices with their live state, asked for every second while the page shows. */
function useLiveDevices() {
  const devices = useResource(() => api.devices(), [], (e) => e.type.startsWith('device.') || e.type === 'network.changed', 'devices')
  const [live, setLive] = useState<Map<string, DeviceActivity>>(new Map())
  const history = useRef(new Map<string, Sample[]>())
  useEffect(() => {
    let stopped = false
    let timer: ReturnType<typeof setTimeout>
    const ask = async () => {
      if (!document.hidden) {
        try {
          const list = await api.deviceActivity()
          if (stopped) return
          for (const a of list) {
            const past = history.current.get(a.id) ?? []
            history.current.set(a.id, [...past, { rx: a.rx_bps, tx: a.tx_bps }].slice(-60))
          }
          setLive(new Map(list.map((a) => [a.id, a])))
        } catch {
          // The service is away: the page keeps what it last knew.
        }
      }
      if (!stopped) timer = setTimeout(ask, 1000)
    }
    void ask()
    return () => {
      stopped = true
      clearTimeout(timer)
    }
  }, [])
  const list = useMemo(() => (devices.data ?? []).map((d): Device => (d.is_local ? d : { ...d, ...live.get(d.id) })), [devices.data, live])
  return { list, history: history.current, error: devices.error, loaded: !!devices.data, reload: devices.reload }
}

function status(d: Device) {
  if (d.is_local) return `This ${thisDevice()}`
  if (d.blocked_at !== null) return 'Blocked'
  return d.online ? 'Connected' : 'Offline'
}

const moving = (d: Device) => !d.is_local && d.online && Math.max(d.rx_bps, d.tx_bps) > QUIET

function Rates({ d }: { d: Device }) {
  // Of a transfer one way, the answers going back are not worth a number.
  const least = Math.max(QUIET, Math.max(d.rx_bps, d.tx_bps) / 20)
  return (
    <span className="flex items-center gap-2 tabular">
      {d.rx_bps > least && <span className="flex items-center"><ArrowDown className="size-3" />{formatBytes(d.rx_bps)}/s</span>}
      {d.tx_bps > least && <span className="flex items-center"><ArrowUp className="size-3" />{formatBytes(d.tx_bps)}/s</span>}
    </span>
  )
}

/** Where a name goes beside its device: above, below, right or left, and
 *  further rows of those for devices that share a place. */
const SLOTS: ((w: number, h: number) => [number, number])[] = [0, 1, 2].flatMap((row) => [
  (w: number, h: number): [number, number] => [-w / 2, -h - 20 - row * (h + 10)],
  (w: number, h: number): [number, number] => [-w / 2, 20 + row * (h + 10)],
  ...(row ? [-1, 1] : [0]).flatMap((up) => [
    (_: number, h: number): [number, number] => [22, -h / 2 + up * row * (h + 10)],
    (w: number, h: number): [number, number] => [-w - 22, -h / 2 + up * row * (h + 10)],
  ]),
])

/** Space is darker than the app's other pages, and what lies over it fades into it. */
const SPACE = { '--nx-bg': '#0b0b0a' } as CSSProperties

export function Globe() {
  const { list, history, error, loaded, reload } = useLiveDevices()
  const jobs = useJobs()
  const uploads = useTransfers()
  const { manages: canManage } = useRole()
  const box = useRef<HTMLDivElement>(null)
  const scene = useRef<Scene | null>(null)
  const labels = useRef(new Map<string, HTMLElement>())
  const pills = useRef(new Map<string, HTMLElement>())
  const slots = useRef(new Map<string, number>())
  const [drawable, setDrawable] = useState(canDraw)
  const [hovered, setHovered] = useState<string | null>(null)
  const [selected, setSelected] = useState<string | null>(null)
  const [pointing, setPointing] = useState<string | null>(null)
  const pointingAt = useRef<string | null>(null)
  pointingAt.current = pointing

  // Placing depends on who and where, not on every second's speeds.
  const key = list.map((d) => `${d.id}|${d.time_zone}|${d.place ? `${d.place.lat},${d.place.lon},${d.place.name}` : ''}`).join()
  // eslint-disable-next-line react-hooks/exhaustive-deps
  const spots = useMemo(() => new Map(placeAll(list).map((p) => [p.device.id, p])), [key])
  const placed: Placed[] = list.flatMap((d) => {
    const p = spots.get(d.id)
    return p ? [{ ...p, device: d }] : []
  })
  const main = placed.find((p) => p.device.is_local)
  const peers = placed.filter((p) => !p.device.is_local)
  const chosen = placed.find((p) => p.device.id === selected)

  const savePlace = useCallback(
    async (lat: number, lon: number) => {
      const id = pointingAt.current
      setPointing(null)
      if (!id) return
      try {
        await api.updateDevice(id, { place: { lat, lon, name: `${Math.abs(lat).toFixed(1)}° ${lat < 0 ? 'S' : 'N'}, ${Math.abs(lon).toFixed(1)}° ${lon < 0 ? 'W' : 'E'}` } })
        toast('Place saved')
        reload()
      } catch (e) {
        toastError(e)
      }
    },
    [reload],
  )

  /** Puts the names beside their devices without covering each other. */
  const onFrame = useCallback((at: OnScreen[], width: number, height: number) => {
    // The title's corner and the row of devices are taken already.
    const taken: [number, number, number, number][] = [[0, 0, 260, 100], [0, height - 96, width, 96]]
    const free = (x: number, y: number, w: number, h: number) => taken.every(([a, b, c, d]) => x + w < a || x > a + c || y + h < b || y > b + d)
    for (const p of at) {
      const el = labels.current.get(p.id)
      if (el) {
        const [w, h] = [el.offsetWidth, el.offsetHeight]
        const before = slots.current.get(p.id) ?? 0
        const order = [before, ...SLOTS.keys()]
        const slot = order.find((s) => {
          const [dx, dy] = SLOTS[s](w, h)
          const [x, y] = [p.x + dx, p.y + dy]
          return x > 4 && y > 4 && x + w < width - 4 && y + h < height - 4 && free(x - 4, y - 4, w + 8, h + 8)
        }) ?? before
        slots.current.set(p.id, slot)
        const [dx, dy] = SLOTS[slot](w, h)
        if (p.seen > 0.3) taken.push([p.x + dx, p.y + dy, w, h])
        el.style.transform = `translate(${Math.round(p.x + dx)}px, ${Math.round(p.y + dy)}px)`
        el.style.opacity = String(p.seen)
        el.style.pointerEvents = p.seen > 0.5 ? '' : 'none'
      }
    }
    // Once every name has its place: speeds, on the line to a device, or
    // beside the name of one in the same place, which has no line.
    for (const p of at) {
      const pill = pills.current.get(p.id)
      const el = labels.current.get(p.id)
      if (!pill || !el) continue
      const [w, h] = [pill.offsetWidth, pill.offsetHeight]
      const [dx, dy] = SLOTS[slots.current.get(p.id) ?? 0](el.offsetWidth, el.offsetHeight)
      const [left, top] = [p.x + dx, p.y + dy]
      const middle = top + (el.offsetHeight - h) / 2
      const spots = p.arc
        ? [0, 1, -1].map((row) => [p.arc!.x - w / 2, p.arc!.y - h / 2 + row * (h + 4)])
        : [[left + el.offsetWidth + 6, middle], [left - w - 6, middle], [left + (el.offsetWidth - w) / 2, top + el.offsetHeight + 4], [left + (el.offsetWidth - w) / 2, top - h - 4]]
      const spot = spots.find(([x, y]) => x > 0 && x + w < width && free(x, y, w, h))
      if (spot) {
        taken.push([spot[0], spot[1], w, h])
        pill.style.transform = `translate(${Math.round(spot[0])}px, ${Math.round(spot[1])}px)`
      }
      pill.style.opacity = String(spot ? (p.arc ?? p).seen : 0)
    }
  }, [])

  useEffect(() => {
    if (!drawable || !box.current) return
    const calm = window.matchMedia('(prefers-reduced-motion: reduce)').matches
    try {
      const s = new Scene(box.current, { onFrame, onHover: setHovered, onSelect: setSelected, onPlace: (lat, lon) => void savePlace(lat, lon) }, calm, isMobile())
      scene.current = s
      return () => {
        s.dispose()
        scene.current = null
      }
    } catch {
      setDrawable(false)
    }
  }, [drawable, onFrame, savePlace])

  useEffect(() => {
    scene.current?.update(
      placed.map(({ device: d, lat, lon, shares }) => ({
        id: d.id, main: d.is_local, lat, lon, shares, live: d.is_local || (d.online && d.blocked_at === null), receiving: d.is_local ? 0 : d.rx_bps, sending: d.is_local ? 0 : d.tx_bps,
      })),
    )
  })
  useEffect(() => scene.current?.mark(selected, hovered), [selected, hovered])
  useEffect(() => scene.current?.choosePlace(!!pointing), [pointing])
  // Each time a device answers, its light runs along the arc once.
  useEffect(() => subscribe((e) => e.type === 'device.online' && scene.current?.beat(e.device_id)), [])
  useEffect(() => {
    if (selected && loaded && !list.some((d) => d.id === selected)) setSelected(null)
  }, [selected, list, loaded])
  useEffect(() => {
    const wide = window.matchMedia('(min-width: 768px)').matches
    scene.current?.leaveRoom(selected && wide ? 340 : 0, selected && !wide ? 260 : 0)
    if (selected) scene.current?.face(selected)
  }, [selected])
  useEffect(() => {
    if (!selected && !pointing) return
    const onKey = (e: KeyboardEvent) => e.key === 'Escape' && (pointing ? setPointing(null) : setSelected(null))
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [selected, pointing])

  const online = peers.filter((p) => p.device.online)
  const busy = online.map((p) => p.device).filter(moving)
  const [rx, tx] = [busy.reduce((s, d) => s + d.rx_bps, 0), busy.reduce((s, d) => s + d.tx_bps, 0)]
  const shared = placed.some((p) => p.shares)

  const least = Math.max(rx, tx) / 20

  return (
    // Always dark: it is space.
    <div data-theme="dark" style={SPACE} className="relative -m-4 h-[calc(100%+2rem)] min-h-[420px] overflow-hidden bg-bg text-fg md:-m-6 md:h-[calc(100%+3rem)]">
      <div ref={box} className="absolute inset-0 touch-none overflow-hidden" data-testid="globe">
        {drawable &&
          peers.map(({ device: d }) => {
            const show = moving(d) || ((hovered === d.id || selected === d.id) && d.online)
            return show ? (
              <div
                key={d.id}
                ref={(el) => void (el ? pills.current.set(d.id, el) : pills.current.delete(d.id))}
                className="pointer-events-none absolute top-0 left-0 rounded-full border border-line-strong bg-bg/80 px-2.5 py-1 text-[11px] font-medium whitespace-nowrap text-fg opacity-0 backdrop-blur-sm"
              >
                {moving(d) ? <Rates d={d} /> : `${d.route ? routeParts(d.route).kind : 'Connected'}${d.latency_ms != null ? ` · ${d.latency_ms} ms` : ''}`}
              </div>
            ) : null
          })}
        {drawable &&
          placed.map(({ device: d }) => (
            <button
              key={d.id}
              data-device={d.id}
              ref={(el) => void (el ? labels.current.set(d.id, el) : labels.current.delete(d.id))}
              onClick={() => setSelected(d.id)}
              onPointerEnter={() => setHovered(d.id)}
              onPointerLeave={() => setHovered(null)}
              aria-label={`${d.name}, ${status(d)}`}
              className={cx(
                pointing && 'pointer-events-none',
                'absolute top-0 left-0 max-w-44 rounded-lg border px-3 py-1.5 text-center opacity-0 backdrop-blur-sm transition-[border-color,background-color]',
                selected === d.id ? 'border-accent bg-elevated/90' : hovered === d.id ? 'border-accent/60 bg-elevated/85' : d.is_local ? 'border-accent/45 bg-elevated/80' : 'border-line-strong/80 bg-bg/70',
              )}
            >
              <span className={cx('block text-[10px] font-semibold tracking-[0.12em] uppercase', d.is_local || d.online ? 'text-accent' : 'text-subtle')}>{status(d)}</span>
              <span className={cx('block truncate text-[13px] leading-tight font-semibold', !d.is_local && !d.online && 'text-muted')}>{d.name}</span>
            </button>
          ))}
      </div>

      <header className="pointer-events-none absolute top-0 left-0 bg-[radial-gradient(ellipse_at_top_left,rgb(11_11_10/0.9),rgb(11_11_10/0.6)_45%,transparent_70%)] p-4 pr-28 pb-20 md:p-6 md:pr-32 md:pb-24">
        <h1 className="text-[20px] font-semibold tracking-tight">Globe</h1>
        <p className="mt-0.5 text-[13px] text-muted" aria-live="polite">
          {!loaded ? 'Finding your devices…' : peers.length === 0 ? 'No paired devices yet' : `${online.length} of ${peers.length} device${peers.length === 1 ? '' : 's'} connected`}
        </p>
        {busy.length > 0 && (
          <p className="mt-1 flex items-center gap-3 text-[13px] text-accent tabular">
            {rx > least && <span className="flex items-center gap-0.5"><ArrowDown className="size-3.5" />{formatBytes(rx)}/s</span>}
            {tx > least && <span className="flex items-center gap-0.5"><ArrowUp className="size-3.5" />{formatBytes(tx)}/s</span>}
          </p>
        )}
        {error && !loaded && <div className="pointer-events-auto mt-3"><ErrorNote>{error.message}</ErrorNote></div>}
      </header>

      {!drawable && (
        <div className="absolute inset-x-0 top-24 mx-auto max-w-md px-4 text-center text-muted">This {thisDevice()} cannot draw 3D pictures, so here are your devices as a list.</div>
      )}
      {loaded && peers.length === 0 && (
        <div className="absolute inset-x-0 bottom-28 flex justify-center px-4">
          <Button variant="primary" icon={<QrCode className="size-3.5" />} onClick={() => navigate('devices')}>Pair a device</Button>
        </div>
      )}
      {pointing && (
        <div className="absolute inset-x-0 top-4 z-10 flex justify-center px-4">
          <div className="flex items-center gap-3 rounded-full border border-accent/60 bg-panel/90 py-1.5 pr-1.5 pl-4 backdrop-blur-md">
            <span>Click where {list.find((d) => d.id === pointing)?.name} is</span>
            <Button size="sm" onClick={() => setPointing(null)}>Cancel</Button>
          </div>
        </div>
      )}

      {drawable && (
        <div className="absolute bottom-28 left-4 flex flex-col rounded-lg border border-line bg-panel/80 p-0.5 backdrop-blur-sm md:bottom-24 md:left-6">
          <IconButton label="Zoom in" className="max-md:hidden" onClick={() => scene.current?.zoom(0.8)}><Plus className="size-4" /></IconButton>
          <IconButton label="Zoom out" className="max-md:hidden" onClick={() => scene.current?.zoom(1.25)}><Minus className="size-4" /></IconButton>
          <IconButton label="Show all devices" onClick={() => { setSelected(null); scene.current?.recenter() }}><LocateFixed className="size-4" /></IconButton>
        </div>
      )}

      <nav aria-label="Devices" className="absolute inset-x-0 bottom-0 bg-gradient-to-t from-bg to-transparent px-4 pt-8 pb-3 md:px-6 md:pb-4">
        <ul className="flex gap-2 overflow-x-auto pb-1">
          {placed.map(({ device: d }) => (
            <li key={d.id} className="shrink-0">
              <button
                onClick={() => setSelected(selected === d.id ? null : d.id)}
                onPointerEnter={() => setHovered(d.id)}
                onPointerLeave={() => setHovered(null)}
                aria-pressed={selected === d.id}
                className={cx('flex items-center gap-2 rounded-full border px-3 py-1.5 text-[12.5px] transition-colors', selected === d.id ? 'border-accent bg-accent-soft' : 'border-line bg-panel/80 hover:border-line-strong hover:bg-hover')}
              >
                <StatusDot tone={d.is_local || d.online ? 'online' : 'offline'} />
                <span className="max-w-40 truncate">{d.name}</span>
                {moving(d) ? <span className="text-accent"><Rates d={d} /></span> : d.online && !d.is_local && d.latency_ms != null ? <span className="text-subtle tabular">{d.latency_ms} ms</span> : null}
              </button>
            </li>
          ))}
        </ul>
        {shared && <p className="mt-1 text-[11.5px] text-subtle">Devices in the same place share one light. Places are approximate.</p>}
      </nav>

      {chosen && main && (
        <div className="absolute inset-x-3 bottom-3 flex max-h-[58%] flex-col justify-end md:inset-x-auto md:top-6 md:right-6 md:bottom-24 md:max-h-none md:w-80 md:justify-start">
          <Inspector
            key={chosen.device.id}
            placed={chosen}
            main={main}
            peers={peers}
            samples={history.get(chosen.device.id) ?? []}
            jobs={jobs}
            uploads={uploads}
            canManage={canManage}
            onClose={() => setSelected(null)}
            onPoint={() => setPointing(chosen.device.id)}
            onSelect={setSelected}
          />
        </div>
      )}
    </div>
  )
}
