// A review link: watch or view the file here, and comment on it. link.js
// loads this only for such links and hands over the open connection.
//
// Names, comments and text files come from other people: everything is put
// on the page as text, never as HTML.

const $ = (id) => document.getElementById(id)
const POLL_MS = 15_000
const TEXT_LIMIT = 2_000_000
/** What one answer to the browser's player holds (see sw.js). */
const VIEW_PART = 1024 * 1024

/** @type {{ ask: Function, gather: Function, info: any, size: Function, words: Function, worker: Function, download: Function }} */
let ctx
let media = null
let started = false
let urls = []

// ---------------------------------------------------------------------------
// Who is looking

function remember(key, value) {
  try {
    if (value !== undefined) localStorage.setItem(key, value)
    return localStorage.getItem(key)
  } catch {
    return value ?? null // Private windows may keep nothing.
  }
}

/** A random key kept in this browser: with it people delete their own comments. */
const guest = (() => {
  const kept = remember('hearthdrive-guest')
  if (kept && /^[0-9a-f]{32}$/.test(kept)) return kept
  const key = Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => b.toString(16).padStart(2, '0')).join('')
  remember('hearthdrive-guest', key)
  return key
})()

// ---------------------------------------------------------------------------
// The file

export function clock(ms) {
  const s = Math.floor(ms / 1000)
  const two = (n) => String(n).padStart(2, '0')
  const h = Math.floor(s / 3600)
  return h ? `${h}:${two(Math.floor(s / 60) % 60)}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`
}

function make(tag, props = {}, ...children) {
  const el = Object.assign(document.createElement(tag), props)
  el.append(...children)
  return el
}

function stage(...children) {
  $('stage').replaceChildren(...children)
}

function note(text, bad = false) {
  $('v-note').textContent = text
  $('v-note').className = bad ? 'bad' : 'muted'
  $('v-note').hidden = !text
}

function blobUrl(parts, type) {
  const url = URL.createObjectURL(new Blob(parts, { type }))
  urls.push(url)
  return url
}

/** The whole file, to show it, saying how far it is. */
async function whole(length) {
  const total = Math.min(length ?? Infinity, ctx.info.size)
  const text = make('p', { className: 'wait', textContent: 'Loading…' })
  stage(text)
  const { answer, parts } = await ctx.gather({ op: 'get', view: true, length }, (got) => {
    text.textContent = `Loading… ${ctx.size(got)} of ${ctx.size(total)}`
  })
  if (!answer.ok) throw new Error(answer.message)
  return parts
}

async function showImage(review) {
  if (review.preview) {
    stage(make('p', { className: 'wait', textContent: 'Loading…' }))
    const { answer, parts } = await ctx.gather({ op: 'preview' })
    if (!answer.ok) throw new Error(answer.message)
    stage(make('img', { alt: ctx.info.name, src: blobUrl(parts, 'image/jpeg') }))
    if (!review.whole || !review.plain) return
    const full = make('button', { className: 'quiet', textContent: `Show the original (${ctx.size(ctx.info.size)})` })
    full.addEventListener('click', async () => {
      full.disabled = true
      try {
        const { answer, parts } = await ctx.gather({ op: 'get', view: true }, (got) => {
          full.textContent = `Loading… ${Math.floor((got / ctx.info.size) * 100)}%`
        })
        if (!answer.ok) throw new Error(answer.message)
        stage(make('img', { alt: ctx.info.name, src: blobUrl(parts, ctx.info.mime) }))
        full.remove()
      } catch (e) {
        full.disabled = false
        full.textContent = 'Show the original'
        note(ctx.words(e), true)
      }
    })
    $('v-tools').prepend(full)
    return
  }
  if (!review.plain) return nothing('Browsers cannot show this kind of picture.')
  stage(make('img', { alt: ctx.info.name, src: blobUrl(await whole(), ctx.info.mime) }))
}

function nothing(why) {
  stage(make('p', { className: 'wait', textContent: ctx.info.review.can_download ? `${why} Download it to open it.` : why }))
}

/** What people comment on by the moment. */
function player(kind) {
  media = make(kind, { controls: true, preload: 'metadata' })
  if (kind === 'video') media.playsInline = true
  media.addEventListener('timeupdate', moment)
  media.addEventListener('seeked', moment)
  media.addEventListener('play', () => (started = true))
  $('at-row').hidden = false
  moment()
  return media
}

/**
 * Plays the file itself: the service worker answers the player's requests
 * for parts of it by asking this page for them.
 */
async function playWhole(kind) {
  const el = player(kind)
  stage(make('p', { className: 'wait', textContent: 'Loading…' }))
  if (await ctx.worker()) {
    const id = crypto.randomUUID()
    let asked = false
    navigator.serviceWorker.addEventListener('message', async ({ data, ports }) => {
      if (data?.view !== id) return
      asked = true
      try {
        const { answer, parts } = await ctx.gather({ op: 'get', view: true, offset: data.start, length: Math.min(data.length, VIEW_PART) })
        if (!answer.ok) throw new Error(answer.message)
        const bytes = await new Blob(parts).arrayBuffer()
        ports[0].postMessage({ bytes, size: answer.size, mime: ctx.info.mime }, [bytes])
      } catch (e) {
        ports[0].postMessage({ error: ctx.words(e) })
      }
    })
    navigator.serviceWorker.startMessages()
    el.src = `view/${id}`
    stage(el)
    const ready = await new Promise((resolve) => {
      el.addEventListener('loadedmetadata', () => resolve(true), { once: true })
      el.addEventListener('error', () => resolve(false), { once: true })
      // Some players go past the service worker, and wait for ever.
      setTimeout(() => !asked && resolve(false), 5000)
    })
    if (ready) return
  }
  // In one go, then.
  el.src = blobUrl(await whole(), ctx.info.mime)
  el.addEventListener('error', () => {
    nothing('Your browser cannot play this file.')
    $('at-row').hidden = true
    media = null
  })
  stage(el)
}

/** The addresses hls.js asks for; `loader` answers them from the link. */
const MASTER = 'https://review.invalid/master.m3u8'

function playlist(url) {
  const { qualities, pieces, piece_secs: secs, duration_ms: total } = ctx.info.review
  const quality = url.match(/\/q\/(\d+)\.m3u8$/)
  if (!quality) {
    return ['#EXTM3U', '#EXT-X-VERSION:3', ...qualities.flatMap((q) => [
      `#EXT-X-STREAM-INF:BANDWIDTH=${q.kbps * 1500},AVERAGE-BANDWIDTH=${q.kbps * 1000},RESOLUTION=${q.width}x${q.height},NAME="${q.name}p"`,
      `https://review.invalid/q/${q.name}.m3u8`,
    ])].join('\n')
  }
  const lines = ['#EXTM3U', '#EXT-X-VERSION:3', `#EXT-X-TARGETDURATION:${secs}`, '#EXT-X-MEDIA-SEQUENCE:0', '#EXT-X-PLAYLIST-TYPE:VOD']
  for (let n = 0; n < pieces; n++) {
    const length = n + 1 === pieces ? Math.min(secs, Math.max(0.1, total / 1000 - n * secs)) : secs
    lines.push(`#EXTINF:${length.toFixed(3)},`, `https://review.invalid/q/${quality[1]}/${n}.ts`)
  }
  return [...lines, '#EXT-X-ENDLIST', ''].join('\n')
}

class LinkLoader {
  constructor() {
    this.stats = {
      aborted: false, loaded: 0, retry: 0, total: 0, chunkCount: 0, bwEstimate: 0,
      loading: { start: 0, first: 0, end: 0 }, parsing: { start: 0, end: 0 }, buffering: { start: 0, first: 0, end: 0 },
    }
  }

  load(context, config, callbacks) {
    this.context = context
    this.callbacks = callbacks
    const { stats } = this
    stats.loading.start = performance.now()
    const done = (data) => {
      if (stats.aborted) return
      stats.loading.first ||= performance.now()
      stats.loading.end = Math.max(performance.now(), stats.loading.first)
      stats.loaded = stats.total = data.byteLength ?? data.length
      callbacks.onSuccess({ url: context.url, data, code: 200 }, stats, context, null)
    }
    const piece = context.url.match(/\/q\/(\d+)\/(\d+)\.ts$/)
    if (!piece) {
      queueMicrotask(() => done(playlist(context.url)))
      return
    }
    const [v, n] = [Number(piece[1]), Number(piece[2])]
    // The first byte comes once the piece is made; only what follows says
    // how fast the connection is.
    const arriving = (got) => {
      // Enough already for another quality: the rest would only be in its way.
      if (stats.aborted) throw new Error('not needed any more')
      stats.loading.first ||= performance.now()
      stats.loaded = got
    }
    ctx.gather({ op: 'piece', v, n }, arriving, () => (stats.loading.start = performance.now()))
      .then(async ({ answer, parts }) => {
        if (!answer.ok) throw new Error(answer.message)
        done(await new Blob(parts).arrayBuffer())
      })
      .catch((e) => {
        if (!stats.aborted) callbacks.onError({ code: 0, text: ctx.words(e) }, context, null, stats)
      })
  }

  abort() {
    if (this.stats.aborted || this.stats.loading.end) return
    this.stats.aborted = true
    this.callbacks?.onAbort?.(this.stats, this.context, null)
  }

  destroy() {
    // Called after every piece: one that arrived counts for the speed.
    if (!this.stats.loading.end) this.stats.aborted = true
    this.callbacks = null
  }

  getCacheAge() {
    return null
  }

  getResponseHeader() {
    return null
  }
}

async function showVideo(review) {
  if (!review.qualities.length) {
    if (review.whole) return playWhole('video')
    return nothing('This video cannot be read.')
  }
  const { default: Hls } = await import('./hls.light.min.mjs')
  if (!Hls.isSupported()) {
    if (review.can_download) return playWhole('video')
    return nothing('This browser cannot play it. Open the link on a computer, or update the browser.')
  }
  const el = player('video')
  // iPhones play from pieces only when nothing else could show the video.
  el.disableRemotePlayback = true
  stage(el)
  const hls = new Hls({
    enableWorker: false,
    loader: LinkLoader,
    startFragPrefetch: true,
    maxBufferLength: 30,
    maxMaxBufferLength: 60,
    backBufferLength: 60,
    capLevelToPlayerSize: true,
    // Connections through the free relays carry less than 1 Mbit/s, and the
    // first picture should not wait for more than the smallest needs.
    startLevel: 0,
    abrEwmaDefaultEstimate: 600_000,
    fragLoadPolicy: {
      default: {
        maxTimeToFirstByteMs: 45_000,
        maxLoadTimeMs: 90_000,
        timeoutRetry: { maxNumRetry: 3, retryDelayMs: 0, maxRetryDelayMs: 0 },
        errorRetry: { maxNumRetry: 5, retryDelayMs: 1000, maxRetryDelayMs: 8000 },
      },
    },
  })
  const pick = $('quality')
  hls.on(Hls.Events.MANIFEST_PARSED, () => {
    pick.replaceChildren(make('option', { value: '-1', textContent: 'Auto' }), ...hls.levels.map((l, i) => make('option', { value: String(i), textContent: l.name })).reverse())
    $('quality-row').hidden = hls.levels.length < 2
  })
  pick.addEventListener('change', () => {
    const level = Number(pick.value)
    if (level >= 0) hls.config.capLevelToPlayerSize = false
    hls.nextLevel = level
  })
  hls.on(Hls.Events.LEVEL_SWITCHED, (_, d) => {
    pick.options[0].textContent = hls.autoLevelEnabled ? `Auto (${hls.levels[d.level]?.name})` : 'Auto'
  })
  let recovered = 0
  hls.on(Hls.Events.FRAG_LOADED, () => note(''))
  hls.on(Hls.Events.ERROR, (_, d) => {
    if (!d.fatal) return
    if (d.type === Hls.ErrorTypes.MEDIA_ERROR && recovered++ < 3) return hls.recoverMediaError()
    note('The video stopped: the computer it is on may be offline or asleep. Press play to go on.', true)
    el.addEventListener('play', () => hls.startLoad(el.currentTime), { once: true })
    el.pause()
  })
  hls.loadSource(MASTER)
  hls.attachMedia(el)
}

async function showFile(review) {
  switch (review.kind) {
    case 'video':
      return showVideo(review)
    case 'audio':
      return playWhole('audio')
    case 'image':
      return showImage(review)
    case 'pdf': {
      const url = blobUrl(await whole(), 'application/pdf')
      if (navigator.pdfViewerEnabled === false) {
        return stage(make('p', { className: 'wait' }, make('a', { className: 'button', href: url, target: '_blank', textContent: 'Open the PDF' })))
      }
      return stage(make('iframe', { title: ctx.info.name, src: url }))
    }
    case 'text': {
      const parts = await whole(TEXT_LIMIT)
      const text = new TextDecoder().decode(await new Blob(parts).arrayBuffer())
      stage(make('pre', { textContent: text, tabIndex: 0 }))
      if (ctx.info.size > TEXT_LIMIT) note(`Only the first ${ctx.size(TEXT_LIMIT)} are shown.`)
      return
    }
    default:
      return nothing('This kind of file cannot be shown here.')
  }
}

// ---------------------------------------------------------------------------
// Comments

let shown = ''

/** Keeps "At 0:42" at where the player is. */
function moment() {
  if (media) $('at-text').textContent = `At ${clock(media.currentTime * 1000)}`
}

function commentRow(c) {
  const row = make('li')
  const head = make('div', { className: 'c-head' }, make('strong', { textContent: c.author }))
  if (c.at_ms !== null && media) {
    const at = make('button', { type: 'button', className: 'moment', textContent: clock(c.at_ms), title: 'Go to this moment' })
    at.addEventListener('click', () => {
      if (!media) return
      media.currentTime = c.at_ms / 1000
      media.scrollIntoView({ block: 'nearest', behavior: 'smooth' })
    })
    head.append(at)
  }
  head.append(make('time', { className: 'muted', textContent: new Date(c.created_at).toLocaleString([], { dateStyle: 'medium', timeStyle: 'short' }) }))
  if (c.mine) {
    const del = make('button', { type: 'button', className: 'link', textContent: 'Delete' })
    del.addEventListener('click', async () => {
      if (del.dataset.sure !== 'yes') {
        del.dataset.sure = 'yes'
        del.textContent = 'Delete it?'
        setTimeout(() => {
          del.dataset.sure = ''
          del.textContent = 'Delete'
        }, 4000)
        return
      }
      del.disabled = true
      await send({ op: 'uncomment', comment: c.id })
    })
    head.append(del)
  }
  row.append(head, make('p', { className: 'c-body', textContent: c.body }))
  return row
}

async function readComments() {
  const { answer, parts } = await ctx.gather({ op: 'comments', guest })
  if (!answer.ok) throw Object.assign(new Error(answer.message), { refused: true })
  const text = await new Blob(parts).text()
  const mark = `${text}${Boolean(media)}`
  if (mark === shown) return
  shown = mark
  const list = JSON.parse(text)
  $('c-list').replaceChildren(...list.map(commentRow))
  $('c-none').hidden = list.length > 0
  $('c-title').textContent = list.length ? `Comments (${list.length})` : 'Comments'
}

function commentError(text) {
  $('c-error').textContent = text
  $('c-error').hidden = !text
}

async function send(request) {
  try {
    const answer = await ctx.ask({ ...request, guest })
    if (!answer.ok) throw new Error(answer.message)
    commentError('')
    await readComments()
    return true
  } catch (e) {
    commentError(ctx.words(e))
    return false
  }
}

async function poll() {
  if (!document.hidden) {
    try {
      await readComments()
    } catch (e) {
      if (e.refused) return commentError(ctx.words(e)) // The link is gone.
    }
  }
  setTimeout(poll, POLL_MS)
}

export async function open(context) {
  ctx = context
  const { review, name, size: bytes } = ctx.info
  document.title = `${name} · HearthDrive`
  $('v-name').textContent = name
  $('v-facts').textContent = [
    review.by && `Shared by ${review.by}`,
    review.duration_ms ? clock(review.duration_ms) : ctx.size(bytes),
    ctx.info.expires_at && `open until ${new Date(ctx.info.expires_at).toLocaleDateString([], { dateStyle: 'medium' })}`,
  ].filter(Boolean).join(' · ')
  $('v-download').hidden = !review.can_download
  $('v-download').textContent = `Download (${ctx.size(bytes)})`
  $('v-download').addEventListener('click', ctx.download)
  $('c-name').value = remember('hearthdrive-name') ?? ''

  const body = $('c-body')
  // Writing about a moment: the player waits there.
  body.addEventListener('focus', () => media?.pause())
  body.addEventListener('keydown', (e) => {
    if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) $('c-form').requestSubmit()
  })
  $('c-form').addEventListener('submit', async (e) => {
    e.preventDefault()
    const who = $('c-name').value.trim()
    if (!body.value.trim()) return commentError('Write a comment first.')
    if (!who) {
      $('c-name').focus()
      return commentError('Enter your name first.')
    }
    remember('hearthdrive-name', who)
    $('c-send').disabled = true
    const at = media && started && $('c-at').checked ? Math.round(media.currentTime * 1000) : null
    if (await send({ op: 'comment', name: who, body: body.value, at_ms: at })) body.value = ''
    $('c-send').disabled = false
  })
  document.addEventListener('visibilitychange', () => !document.hidden && readComments().catch(() => {}))

  $('review').hidden = false
  // The comments are small and need not wait for the file.
  void poll()
  try {
    await showFile(review)
    if (media) await readComments().catch(() => {}) // Now with moments to go to.
  } catch (e) {
    nothing(ctx.words(e))
  }
}
