// Turns a download the page receives over iroh into an ordinary browser
// download, piece by piece. The page registers a download with a message
// (its name, size, type and a port for the pieces), then opens `dl/<id>`;
// this answers that request with a stream fed from the port. Nothing else
// is intercepted or cached.

const pending = new Map()

self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (event) => event.waitUntil(self.clients.claim()))

self.addEventListener('message', (event) => {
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

self.addEventListener('fetch', (event) => {
  const url = new URL(event.request.url)
  if (url.origin !== self.location.origin) return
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
