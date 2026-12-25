import { useEffect, useRef, useState, type RefObject } from 'react'
import type Hls from 'hls.js/light'
import type { FragmentLoaderContext, HlsConfig, LoaderCallbacks, LoaderConfiguration } from 'hls.js'
import { contentUrl, isTouch, libraryApi, type FileEntry, type VideoInfo } from '../services/api'
import { loadPart } from '../lib/loadPart'
import { ErrorNote, Spinner, cx } from './ui'

/** Containers browsers play themselves; the rest are converted (with ffmpeg). */
const PLAYABLE = new Set(['mp4', 'm4v', 'webm', 'mov', 'ogv', 'mp3', 'm4a', 'aac', 'flac', 'wav', 'ogg', 'oga', 'opus'])
const CODECS: Record<string, string> = {
  h264: 'video/mp4; codecs="avc1.640028"',
  hevc: 'video/mp4; codecs="hvc1.1.6.L120.90"',
  hevc10: 'video/mp4; codecs="hvc1.2.4.L120.90"',
  av1: 'video/mp4; codecs="av01.0.08M.08"',
  vp8: 'video/webm; codecs="vp8"',
  vp9: 'video/webm; codecs="vp9"',
}
const SOUNDS = new Set(['aac', 'mp3', 'opus', 'vorbis', 'flac'])

/** Whether this browser plays the file as it is. */
function playsAsIs(file: FileEntry, info: VideoInfo | null) {
  if (!PLAYABLE.has((file.extension ?? '').toLowerCase())) return false
  if (!info?.codec) return true
  const ten = /10|12/.test(info.pixels ?? '')
  if (info.codec === 'h264' && !/^yuvj?420p$/.test(info.pixels ?? '')) return false
  const type = CODECS[info.codec === 'hevc' && ten ? 'hevc10' : info.codec]
  if (!type || !document.createElement('video').canPlayType(type)) return false
  return !info.audio || SOUNDS.has(info.audio)
}

/** kbit/s each device sent at, lately. */
const speeds = new Map<string, { kbps: number; at: number }>()

/** How fast a device sends, from the first part of a file (0.7 s, or until
 *  200 KB came on a slow connection). */
async function measure(prefix: string, url: string): Promise<number> {
  const known = speeds.get(prefix)
  if (known && Date.now() - known.at < 3 * 60 * 1000) return known.kbps
  const stop = new AbortController()
  const timer = setTimeout(() => stop.abort(), 6000)
  let first = 0
  let last = 0
  let bytes = 0
  try {
    const res = await fetch(url, { headers: { Range: 'bytes=0-6291455' }, signal: stop.signal })
    const reader = res.body?.getReader()
    if (!res.ok || !reader) return 0
    for (;;) {
      const { done, value } = await reader.read()
      if (done) break
      last = performance.now()
      if (!first) first = last // What arrived with the answer says nothing yet.
      else bytes += value.length
      if (last - first > 2500 || (last - first > 700 && bytes > 200_000)) break
    }
  } catch { /* what arrived so far counts */ } finally {
    clearTimeout(timer)
    stop.abort()
  }
  const kbps = last > first ? (bytes * 8) / (last - first) : 0
  if (kbps) speeds.set(prefix, { kbps, at: Date.now() })
  return kbps
}

const loadHls = () => loadPart(() => import('hls.js/light'))

/**
 * Loads pieces of a converted video. The first one after a start, a jump or
 * a change of quality is made while the player waits, which says nothing
 * about the connection: that wait is left out of the times the player
 * judges it by. The pieces after it are made ahead, so waiting for those
 * counts (the computer may be too slow for this quality), as does a wait of
 * more than 8 seconds.
 */
function pieceLoader(Base: HlsConfig['loader']): HlsConfig['fLoader'] {
  let last = ''
  return class extends (Base as unknown as NonNullable<HlsConfig['fLoader']>) {
    load(context: FragmentLoaderContext, config: LoaderConfiguration, callbacks: LoaderCallbacks<FragmentLoaderContext>) {
      const { level, sn } = context.frag
      const follows = last === `${level}/${Number(sn) - 1}` || last === `${level}/${sn}`
      last = `${level}/${sn}`
      if (!follows) {
        const loading = this.stats.loading
        let sent = loading.start
        Object.defineProperty(loading, 'start', {
          configurable: true,
          enumerable: true,
          get: () => {
            const until = loading.first || performance.now()
            return sent && until - sent < 8000 ? until : sent
          },
          set: (t: number) => { sent = t },
        })
      }
      super.load(context, config, callbacks)
    }
  }
}

type Choice = 'auto' | 'original' | 'small' | number
type Source =
  | { kind: 'file'; url: string; what: 'original' | 'small' }
  | { kind: 'hls'; url: string; height: number | null }
  /** An older version of HearthDrive converts it from one end to the other. */
  | { kind: 'stream'; url: string; from: number }

const quality = (h: number) => (h >= 2160 ? '4K' : `${h}p`)

/**
 * Plays a video from this computer or a paired one. "Auto" plays the file
 * itself when the browser can and the connection keeps up, and otherwise
 * steps between smaller versions as the connection changes.
 */
export function VideoPlayer({ file, prefix = '', startAt = 0, video, className, onPlace }: {
  file: FileEntry
  prefix?: string
  /** Seconds. */
  startAt?: number
  video?: RefObject<HTMLVideoElement | null>
  className?: string
  /** Where the viewer is, in milliseconds: every 10 seconds and at the end. */
  onPlace?: (position: number, duration: number | undefined) => void
}) {
  const own = useRef<HTMLVideoElement>(null)
  const ref = video ?? own
  const [info, setInfo] = useState<VideoInfo | null>(null)
  const [choice, setChoice] = useState<Choice>('auto')
  const [source, setSource] = useState<Source | null>(null)
  const [playing, setPlaying] = useState<number | null>(null)
  const [error, setError] = useState('')
  /** Where the next source starts, and whether it plays. */
  const place = useRef({ at: startAt, play: true })
  const speed = useRef(0)
  const hls = useRef<Hls | null>(null)
  const lib = libraryApi(prefix)

  const adaptive = (i: VideoInfo | null, height: number | null): Source | null =>
    i?.adaptive ? { kind: 'hls', url: lib.url(i.adaptive), height } : null
  const small = (i: VideoInfo | null): Source | null => (i?.small ? { kind: 'file', url: lib.url(i.small.url), what: 'small' } : null)

  // What "auto" starts with.
  useEffect(() => {
    let live = true
    setInfo(null)
    setSource(null)
    setChoice('auto')
    setError('')
    place.current = { at: startAt, play: true }
    speed.current = 0
    if (prefix) void loadHls().catch(() => {}) // Ready by the time it may be needed.
    ;(async () => {
      const i = await lib.video(file.id).catch(() => null)
      if (!live) return
      setInfo(i)
      const direct = playsAsIs(file, i)
      if (!i) {
        // An older version of HearthDrive there.
        const caps = direct ? null : await lib.capabilities().catch(() => null)
        const next: Source = caps?.transcode
          ? { kind: 'stream', url: lib.url((await lib.streamLink(file.id)).url), from: startAt }
          : { kind: 'file', url: await contentUrl(file.id, false, prefix), what: 'original' }
        if (live) setSource(next)
        return
      }
      const original: Source = { kind: 'file', url: lib.url(i.original), what: 'original' }
      if (!prefix) {
        setSource(direct ? original : (small(i) ?? adaptive(i, null) ?? original))
        return
      }
      const needs = i.kbps || (i.duration_ms ? (i.size * 8) / i.duration_ms : 0)
      const light = small(i) ?? adaptive(i, null)
      // A light video needs no measuring: the player steps down if it stalls.
      if (direct && (!light || (needs > 0 && needs < 1500))) return setSource(original)
      const kbps = (speed.current = await measure(prefix, original.url))
      if (!live) return
      if (direct && needs > 0 && kbps > needs * 1.5) setSource(original)
      else if (i.small && i.duration_ms && kbps > ((i.small.size * 8) / i.duration_ms) * 1.5) setSource(small(i))
      else setSource(adaptive(i, null) ?? light ?? original)
    })().catch((e) => live && setError(e instanceof Error ? e.message : String(e)))
    return () => { live = false }
  }, [file.id, prefix])

  const switchTo = (next: Source | null) => {
    if (!next) return
    const v = ref.current
    if (v && v.readyState > 0) {
      const from = source?.kind === 'stream' ? source.from : 0
      place.current = { at: from + v.currentTime, play: !v.paused }
    }
    setError('')
    setSource(next)
  }

  const choose = (c: Choice) => {
    setChoice(c)
    if (!info) return
    if (c === 'original') switchTo({ kind: 'file', url: lib.url(info.original), what: 'original' })
    else if (c === 'small') switchTo(small(info))
    else if (source?.kind === 'hls' && hls.current) {
      // The player changes quality without starting again.
      const levels = hls.current.levels
      hls.current.nextLevel = c === 'auto' ? -1 : levels.findIndex((l) => l.name === `${c}p`)
    } else switchTo(adaptive(info, c === 'auto' ? null : c) ?? source)
  }

  // Says where the viewer is. (Before the effect below, whose clean-up
  // empties the player.)
  const report = useRef(onPlace)
  report.current = onPlace
  useEffect(() => {
    if (!source) return
    const v = ref.current
    const say = () => {
      if (!v || v.readyState === 0 || !Number.isFinite(v.currentTime)) return
      const from = source.kind === 'stream' ? source.from : 0
      const total = info?.duration_ms ?? (source.kind !== 'stream' && Number.isFinite(v.duration) ? v.duration * 1000 : undefined)
      report.current?.(Math.round((from + v.currentTime) * 1000), total ? Math.round(total) : undefined)
    }
    const t = setInterval(say, 10000)
    v?.addEventListener('pause', say)
    return () => {
      clearInterval(t)
      v?.removeEventListener('pause', say)
      say()
    }
  }, [source])

  // Puts the source into the <video>.
  useEffect(() => {
    const v = ref.current
    if (!v || !source) return
    let live = true
    let stalled: ReturnType<typeof setTimeout> | undefined
    const { at, play } = place.current
    setPlaying(null)
    const begin = () => {
      if (source.kind === 'file' && at > 0) v.currentTime = at
      if (play) void v.play().catch(() => {})
    }
    const stepDown = () => {
      if (!live || source.kind === 'hls') return
      const next = adaptive(info, null)
      if (next) switchTo(next)
    }
    const onWaiting = () => {
      clearTimeout(stalled)
      if (choice === 'auto' && prefix && source.kind === 'file') stalled = setTimeout(stepDown, 2500)
    }
    const onPlaying = () => clearTimeout(stalled)
    const onError = () => {
      if (source.kind === 'file' && info?.adaptive) return stepDown()
      if (source.kind !== 'hls') setError('This video cannot be played here. Install ffmpeg on the computer that holds it, and HearthDrive converts it while it plays.')
    }
    v.addEventListener('loadedmetadata', begin, { once: true })
    v.addEventListener('waiting', onWaiting)
    v.addEventListener('playing', onPlaying)
    v.addEventListener('error', onError)
    if (source.kind !== 'hls') {
      v.src = source.url
    } else {
      void loadHls().then(({ default: Player }) => {
        if (!live) return
        if (!Player.isSupported()) {
          v.src = source.url
          return
        }
        const h = new Player({
          enableWorker: false, // The app's policy allows no blob: workers.
          startPosition: at || -1,
          startFragPrefetch: true,
          fLoader: pieceLoader(Player.DefaultConfig.loader),
          maxBufferLength: 30,
          maxMaxBufferLength: 60,
          backBufferLength: 30,
          abrEwmaDefaultEstimate: prefix ? (speed.current || 3000) * 800 : 100_000_000,
          fragLoadPolicy: {
            default: {
              maxTimeToFirstByteMs: 25_000,
              maxLoadTimeMs: 60_000,
              timeoutRetry: { maxNumRetry: 3, retryDelayMs: 0, maxRetryDelayMs: 0 },
              errorRetry: { maxNumRetry: 5, retryDelayMs: 500, maxRetryDelayMs: 4000 },
            },
          },
        })
        hls.current = h
        h.on(Player.Events.MANIFEST_PARSED, () => {
          const wanted = source.height
          if (wanted) h.currentLevel = h.levels.findIndex((l) => l.name === `${wanted}p`)
        })
        h.on(Player.Events.LEVEL_SWITCHED, (_, d) => live && setPlaying(Number.parseInt(h.levels[d.level]?.name ?? '', 10) || null))
        h.on(Player.Events.FRAG_LOADED, () => {
          if (prefix && h.bandwidthEstimate) speeds.set(prefix, { kbps: h.bandwidthEstimate / 1000, at: Date.now() })
        })
        h.on(Player.Events.ERROR, (_, d) => {
          if (!d.fatal || !live) return
          if (d.type === Player.ErrorTypes.MEDIA_ERROR) h.recoverMediaError()
          else setError('The video stopped. The device that holds it may be offline, or ffmpeg there cannot read the file.')
        })
        h.loadSource(source.url)
        h.attachMedia(v)
      }).catch(() => live && setError('The video player could not be loaded. Restart HearthDrive.'))
    }
    return () => {
      live = false
      clearTimeout(stalled)
      v.removeEventListener('loadedmetadata', begin)
      v.removeEventListener('waiting', onWaiting)
      v.removeEventListener('playing', onPlaying)
      v.removeEventListener('error', onError)
      hls.current?.destroy()
      hls.current = null
      v.removeAttribute('src')
      v.load()
    }
  }, [source])

  // Android's Back button steps back through the web view's history. Full
  // screen has its own entry there, so Back leaves full screen and the video
  // stays open. Leaving it any other way steps back over that entry.
  useEffect(() => {
    const v = ref.current
    if (!v || !isTouch()) return
    const onChange = () => {
      if (document.fullscreenElement === v) history.pushState({ fullscreen: true }, '')
      else if (history.state?.fullscreen) history.back()
    }
    const onPop = () => {
      if (document.fullscreenElement === v && !history.state?.fullscreen) void document.exitFullscreen().catch(() => {})
    }
    v.addEventListener('fullscreenchange', onChange)
    window.addEventListener('popstate', onPop)
    return () => {
      v.removeEventListener('fullscreenchange', onChange)
      window.removeEventListener('popstate', onPop)
    }
  }, [])

  const now = !source ? '' : source.kind === 'hls' ? (playing ? quality(playing) : '') : source.kind === 'stream' ? 'converted' : source.what === 'small' ? `small copy, ${quality(info?.small?.height ?? 0)}` : 'original'
  return (
    <div className="w-full">
      {error && <div className="mb-2"><ErrorNote>{error}</ErrorNote></div>}
      <div className="relative flex min-h-[30vh] items-center justify-center rounded bg-black">
        {!source && !error && <Spinner />}
        <video ref={ref} controls={!!source} playsInline className={cx('w-full rounded bg-black', className ?? 'max-h-[68vh]', !source && 'hidden')} />
      </div>
      {info && (info.adaptive || info.small) && (
        <div className="mt-2 flex items-center gap-2 text-[12.5px] text-muted">
          <label className="flex items-center gap-2">
            Quality
            <select
              className="h-7 rounded-md border border-line bg-panel px-2 text-[12.5px] text-fg"
              value={String(choice)}
              onChange={(e) => choose(/^\d+$/.test(e.target.value) ? Number(e.target.value) : (e.target.value as Choice))}
            >
              <option value="auto">Auto{choice === 'auto' && now ? ` (${now})` : ''}</option>
              {playsAsIs(file, info) && <option value="original">Original{info.height ? ` (${info.width}×${info.height})` : ''}</option>}
              {info.small && <option value="small">Small copy ({quality(info.small.height)})</option>}
              {info.qualities.map((x) => <option key={x.height} value={x.height}>{quality(x.height)}</option>)}
            </select>
          </label>
        </div>
      )}
    </div>
  )
}
