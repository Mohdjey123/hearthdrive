// Turns a download the page receives over iroh into an ordinary browser
// download, piece by piece. The page registers a download with a message
// (its name, size, type and a port for the pieces), then opens `dl/<id>`;
// this answers that request with a stream fed from the port.
//
// For review links the page's player asks for `view/<id>`, a part at a time;
// this hands each request to the page, which fetches that part. Nothing
// else is intercepted, and nothing is cached.

const pending = new Map()

self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()))

self.addEventListener('message', (event) => {
  // A page that was loaded past this worker (Shift and Reload) wants it back.
  if (event.data?.claim) return event.waitUntil(self.clients.claim())
  const { id, name, size, mime } = event.data || {}
  const port = event.ports[0]
  if (!id || !port) return
  const stream = new ReadableStream(
    {
      start(controller) {
        port.onmessage = ({ data }) => {
          if (data.chunk) controller.enqueue(data.chunk)
          else if (data.done) controller.close()
          else if (data.error) controller.error(new Error(data.error))
        }
      },
      pull() {
        port.postMessage({ pull: true })
      },
      cancel() {
        port.postMessage({ cancel: true })
      },
    },
    { highWaterMark: 4 },
  )
  pending.set(id, { stream, name, size, mime })
  // Forget it if the page never asks for it.
  setTimeout(() => pending.delete(id), 60_000)
  port.postMessage({ ready: true })
})

const PART = 1024 * 1024

/** One part of the file, from the page that is showing it. */
function part(client, view, start, length) {
  return new Promise((resolve, reject) => {
    const { port1, port2 } = new MessageChannel()
    port1.onmessage = ({ data }) => (data.error ? reject(new Error(data.error)) : resolve(data))
    client.postMessage({ view, start, length }, [port2])
  })
}

async function answerView(event, view) {
  const client = await self.clients.get(event.clientId)
  if (!client) return new Response('Not found', { status: 404 })
  const range = event.request.headers.get('Range')?.match(/^bytes=(\d+)-(\d*)$/)
  const start = range ? Number(range[1]) : 0
  const wanted = range?.[2] ? Number(range[2]) - start + 1 : Infinity
  let first
  try {
    first = await part(client, view, start, Math.min(wanted, PART))
  } catch {
    return Response.error()
  }
  const headers = {
    // Only ever played: a page in a file could otherwise run as this site.
    'Content-Type': /^(audio|video)\//.test(first.mime ?? '') ? first.mime : 'application/octet-stream',
    'X-Content-Type-Options': 'nosniff',
    'Accept-Ranges': 'bytes',
    'Cache-Control': 'no-store',
  }
  if (range) {
    // A shorter part than asked for is allowed; the player asks for more.
    headers['Content-Range'] = `bytes ${start}-${start + first.bytes.byteLength - 1}/${first.size}`
    headers['Content-Length'] = String(first.bytes.byteLength)
    return new Response(first.bytes, { status: 206, headers })
  }
  let at = 0
  let next = first
  headers['Content-Length'] = String(first.size)
  const stream = new ReadableStream({
    async pull(controller) {
      next ??= await part(client, view, at, PART)
      controller.enqueue(new Uint8Array(next.bytes))
      at += next.bytes.byteLength
      if (at >= first.size || !next.bytes.byteLength) controller.close()
      next = null
    },
  })
  return new Response(stream, { headers })
}

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url)
  if (url.origin !== self.location.origin) return
  const view = url.pathname.match(/\/view\/([0-9a-f-]{36})$/)
  if (view) return event.respondWith(answerView(event, view[1]))
  const match = url.pathname.match(/\/dl\/([0-9a-f-]{36})$/)
  const entry = match && pending.get(match[1])
  if (!entry) return
  pending.delete(match[1])
  const ascii = entry.name.replace(/[^\x20-\x7e]/g, '_').replace(/["\\]/g, '_')
  event.respondWith(
    new Response(entry.stream, {
      headers: {
        'Content-Type': entry.mime || 'application/octet-stream',
        'Content-Length': String(entry.size),
        'Content-Disposition': `attachment; filename="${ascii}"; filename*=UTF-8''${encodeURIComponent(entry.name)}`,
        'X-Content-Type-Options': 'nosniff',
      },
    }),
  )
})
