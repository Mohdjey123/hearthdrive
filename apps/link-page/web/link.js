// Downloads a "Link from this PC" share straight from the computer that has
// it. Everything the link needs is after the # in the address, which the
// browser never sends to this page's server.
import init, { Link } from './pkg/hearthdrive_link.js'

const $ = (id) => document.getElementById(id)
const VIEWS = ['connecting', 'password', 'ready', 'progress', 'done', 'failed']
const CONNECT_TIMEOUT_MS = 45_000

let link = null
let info = null
let password = null
/** A download that broke part way and can continue (File System Access only). */
let partial = null

function show(view) {
  for (const v of VIEWS) $(v).hidden = v !== view
}

function fail(message, canResume = false) {
  $('error').textContent = message
  $('resume').hidden = !canResume
  show('failed')
}

function size(bytes) {
  if (bytes < 1000) return `${bytes} bytes`
  const units = ['KB', 'MB', 'GB', 'TB']
  let n = bytes / 1000
  let i = 0
  while (n >= 1000 && i < units.length - 1) {
    n /= 1000
    i++
  }
  return `${n >= 100 ? n.toFixed(0) : n.toFixed(1)} ${units[i]}`
}

function words(e) {
  const text = typeof e === 'string' ? e : e?.message ?? String(e)
  return text || 'Something went wrong.'
}

function withTimeout(promise, ms, message) {
  return Promise.race([promise, new Promise((_, reject) => setTimeout(() => reject(new Error(message)), ms))])
}

async function connect() {
  show('connecting')
  if (!location.hash || location.hash.length < 10) {
    fail('This page opens HearthDrive share links, and the link you used is not complete. Ask for it again, and copy all of it.')
    return
  }
  try {
    await init()
    if (link) {
      link.close().catch(() => {})
      link = null
    }
    link = await withTimeout(
      Link.open(location.hash),
      CONNECT_TIMEOUT_MS,
      'Could not reach the computer. It may be switched off, asleep or offline. Try again later, or ask the person who sent the link.',
    )
    await ask()
  } catch (e) {
    fail(words(e))
  }
}

/** Asks what the link holds, with the password when one was given. */
async function ask() {
  const answer = JSON.parse(await link.info(password))
  if (answer.ok) {
    info = answer
    showReady()
    return
  }
  if (answer.error === 'password' || answer.error === 'wrong_password' || answer.error === 'too_many') {
    show('password')
    $('pw-error').hidden = answer.error === 'password'
    $('pw-error').textContent = answer.message
    $('pw').value = ''
    $('pw').focus()
    return
  }
  fail(answer.message)
}

function showReady() {
  $('name').textContent = info.name
  $('facts').textContent = `${size(info.size)}${info.is_dir ? ' · a folder, as a zip file' : ''}`
  if (info.expires_at) {
    $('until').hidden = false
    $('until').textContent = `This link works until ${new Date(info.expires_at).toLocaleString()}.`
  }
  show('ready')
  $('download').focus()
}

// ---------------------------------------------------------------------------
// Where the file goes

/** Chrome and Edge on computers: write straight to a file the person picks. */
async function fileSink() {
  const handle = await window.showSaveFilePicker({ suggestedName: info.name })
  const writable = await handle.createWritable()
  return {
    write: (chunk) => writable.write(chunk),
    close: () => writable.close(),
    abort: () => writable.abort().catch(() => {}),
    resumable: { handle, writable },
  }
}

let workerReady = null

function registerWorker() {
  if (!('serviceWorker' in navigator) || !window.isSecureContext) return null
  workerReady ??= navigator.serviceWorker.register('sw.js').then(() => navigator.serviceWorker.ready)
  return workerReady
}

/**
 * Other browsers: a service worker turns what arrives into an ordinary
 * download, piece by piece, without holding the whole file in memory.
 */
async function workerSink() {
  const reg = await registerWorker()
  const id = crypto.randomUUID()
  const channel = new MessageChannel()
  // The worker asks for each piece ("pull") as the browser saves, so a
  // slow disk slows the download instead of filling memory.
  let credits = 0
  let waiting = null
  let cancelled = false
  let ready
  const started = new Promise((resolve) => (ready = resolve))
  const wake = () => {
    const w = waiting
    waiting = null
    w?.()
  }
  channel.port1.onmessage = ({ data }) => {
    if (data.ready) ready()
    if (data.pull) {
      credits++
      wake()
    }
    if (data.cancel) {
      cancelled = true
      wake()
    }
  }
  reg.active.postMessage({ id, name: info.name, size: info.size, mime: info.mime }, [channel.port2])
  await started
  const frame = document.createElement('iframe')
  frame.hidden = true
  frame.src = new URL(`dl/${id}`, location.href).href
  document.body.appendChild(frame)
  return {
    async write(chunk) {
      while (!credits && !cancelled) await new Promise((r) => (waiting = r))
      if (cancelled) throw new Error('The download was cancelled in the browser.')
      credits--
      channel.port1.postMessage({ chunk }, [chunk.buffer])
    },
    async close() {
      channel.port1.postMessage({ done: true })
      setTimeout(() => frame.remove(), 60_000)
    },
    abort() {
      channel.port1.postMessage({ error: 'The download stopped.' })
    },
  }
}

/** Last resort (and iPhones): gather the file in memory, then save it. */
function memorySink() {
  const parts = []
  return {
    write: (chunk) => void parts.push(chunk),
    close() {
      const url = URL.createObjectURL(new Blob(parts, { type: info.mime || 'application/octet-stream' }))
      const a = document.createElement('a')
      a.href = url
      a.download = info.name
      document.body.appendChild(a)
      a.click()
      a.remove()
      setTimeout(() => URL.revokeObjectURL(url), 60_000)
    },
    abort() {
      parts.length = 0
    },
  }
}

const apple = /iPhone|iPad|iPod/.test(navigator.userAgent) || (navigator.platform === 'MacIntel' && navigator.maxTouchPoints > 1)

async function pickSink() {
  if (typeof window.showSaveFilePicker === 'function') return fileSink()
  if (!apple) {
    try {
      if (await registerWorker()) return await workerSink()
    } catch (e) {
      // Some browsers (private windows, embedded browsers) refuse service
      // workers: keep the file in memory instead.
      console.warn('Saving through memory instead:', e)
      workerReady = null
    }
  }
  return memorySink()
}

// ---------------------------------------------------------------------------
// Downloading

async function download(sink, offset) {
  show('progress')
  const total = info.size
  let done = offset
  const started = performance.now()
  const bar = $('bar')
  const tick = () => {
    const pct = total ? Math.min(100, (done / total) * 100) : 100
    bar.firstElementChild.style.width = `${pct}%`
    bar.setAttribute('aria-valuenow', String(Math.round(pct)))
    const secs = (performance.now() - started) / 1000
    const speed = secs > 1 ? (done - offset) / secs : 0
    $('p-text').textContent = `${size(done)} of ${size(total)}${speed ? ` · ${size(speed)}/s` : ''}`
  }
  tick()
  const timer = setInterval(tick, 500)
  try {
    const answer = JSON.parse(
      await link.download(password, offset, (chunk) => {
        done += chunk.length
        return sink.write(chunk)
      }),
    )
    if (!answer.ok) {
      sink.abort()
      fail(answer.message)
      return
    }
    await sink.close()
    partial = null
    tick()
    $('done-text').textContent = `${info.name} (${size(total)}) is in your downloads.`
    show('done')
  } catch (e) {
    if (sink.resumable) {
      partial = { sink, offset: done }
      fail(`${words(e)} ${size(done)} of ${size(total)} arrived.`, true)
    } else {
      sink.abort()
      fail(words(e))
    }
  } finally {
    clearInterval(timer)
  }
}

$('download').addEventListener('click', async () => {
  if (!info) return
  let sink
  try {
    sink = await pickSink()
  } catch (e) {
    if (e?.name === 'AbortError') return // closed the save dialog
    fail(words(e))
    return
  }
  await download(sink, 0)
})

$('again').addEventListener('click', () => showReady())

$('resume').addEventListener('click', async () => {
  if (!partial) return
  const { sink, offset } = partial
  try {
    // Reconnect first: the old connection is usually what broke.
    link?.close().catch(() => {})
    link = await withTimeout(Link.open(location.hash), CONNECT_TIMEOUT_MS, 'Could not reach the computer again.')
    await sink.resumable.writable.seek(offset)
    await download(sink, offset)
  } catch (e) {
    fail(words(e), true)
  }
})

$('retry').addEventListener('click', () => {
  partial?.sink.abort()
  partial = null
  connect()
})

$('password').addEventListener('submit', async (e) => {
  e.preventDefault()
  $('pw-go').disabled = true
  password = $('pw').value
  try {
    await ask()
  } catch (err) {
    fail(words(err))
  } finally {
    $('pw-go').disabled = false
  }
})

registerWorker()?.catch(() => {})
connect()
