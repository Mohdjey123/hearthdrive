// Pages and big libraries are files of their own, fetched when needed. That
// fails in two ways: the connection is away for a moment, or the app was
// updated while this window was open and the file is gone.

const wait = (ms: number) => new Promise((done) => setTimeout(done, ms))

/** Waits until the app's own address answers again. */
async function reachable() {
  for (;;) {
    try {
      const r = await fetch(window.location.pathname, { cache: 'no-store' })
      if (r.ok) return
    } catch { /* still away */ }
    await wait(2000)
  }
}

/** Starts over with the version that is there now, once a minute at most.
 *  Only while it can be reached: a reload without a connection would leave
 *  the browser's error page in place of the app. */
function startOver() {
  const last = Number(sessionStorage.getItem('nexus-reloaded') ?? 0)
  if (Date.now() - last < 60_000) return
  sessionStorage.setItem('nexus-reloaded', String(Date.now()))
  window.location.reload()
}

/** Loads a part of the app, for as long as it takes. */
export async function loadPart<T>(load: () => Promise<T>): Promise<T> {
  for (;;) {
    try {
      return await load()
    } catch { /* away, or gone */ }
    await reachable()
    try {
      return await load()
    } catch (e) {
      console.error('A part of the app could not be loaded', e)
      startOver()
    }
    await wait(5000)
  }
}
