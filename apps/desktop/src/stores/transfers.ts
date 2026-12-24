// Client-side upload queue. Uploads stream straight to the destination
// volume; progress, speed, cancel and retry are tracked here.

import { useSyncExternalStore } from 'react'
import { BUNDLE_FILES, BUNDLE_SIZE, SMALL_FILE, takesBundles, uploadBundle, uploadFile } from '../services/api'

export type TransferStatus = 'queued' | 'uploading' | 'done' | 'error' | 'cancelled'

export interface Transfer {
  id: string
  name: string
  size: number
  loaded: number
  status: TransferStatus
  error?: string
  rootId: string
  rootName: string
  path: string
  /** Proxy prefix when uploading to a paired device; '' for this computer. */
  prefix: string
  startedAt?: number
  finishedAt?: number
  speed: number
  file: File
  /** It was in a bundle that was cut off, and may have arrived. */
  again?: boolean
}

/** Files, or bundles of small ones, sent at once. */
const CONCURRENCY = 2
let running = 0
let transfers: Transfer[] = []
const listeners = new Set<() => void>()
const aborters = new Map<string, () => void>()
const completionListeners = new Set<(t: Transfer) => void>()

function emit() {
  transfers = [...transfers]
  listeners.forEach((l) => l())
}

function patch(id: string, changes: Partial<Transfer>) {
  const t = transfers.find((x) => x.id === id)
  if (t) Object.assign(t, changes)
}

const isSmall = (t: Transfer) => t.size <= SMALL_FILE && takesBundles(t.prefix)

function pump() {
  if (running < CONCURRENCY) {
    // Once through the list: it may hold thousands.
    const queued = transfers.filter((t) => t.status === 'queued')
    let at = 0
    while (running < CONCURRENCY && at < queued.length) {
      const first = queued[at++]
      if (!isSmall(first)) {
        start(first)
        continue
      }
      const group = [first]
      let size = first.size
      for (; at < queued.length && group.length < BUNDLE_FILES; at++) {
        const t = queued[at]
        if (!isSmall(t) || t.rootId !== first.rootId || t.path !== first.path || t.prefix !== first.prefix || !!t.again !== !!first.again || size + t.size > BUNDLE_SIZE) break
        size += t.size
        group.push(t)
      }
      if (group.length > 1 || first.again) startBundle(group)
      else start(first)
    }
  }
  emit()
}

/** Sends small files to one folder in one request. */
function startBundle(group: Transfer[]) {
  running++
  const began = Date.now()
  const ids = group.map((t) => t.id)
  // `transfers` holds the same objects until one is replaced.
  group.forEach((t) => Object.assign(t, { status: 'uploading', startedAt: began, loaded: 0 }))
  const cancelled = new Set<string>()
  let lastEmit = 0
  const first = group[0]
  const { promise, abort } = uploadBundle(first.rootId, first.path, group.map((t) => t.file), first.prefix, !!first.again, (loaded) => {
    const now = Date.now()
    const speed = (loaded / Math.max(1, now - began)) * 1000
    let left = loaded
    for (const t of group) {
      t.loaded = Math.min(t.size, left)
      t.speed = speed
      left -= t.loaded
    }
    if (now - lastEmit > 120) {
      lastEmit = now
      emit()
    }
  })
  for (const id of ids) {
    aborters.set(id, () => {
      cancelled.add(id)
      abort()
    })
  }
  const back = (t: Transfer, again: boolean) => patch(t.id, { status: 'queued', loaded: 0, speed: 0, again })
  promise
    .then((errors) => {
      group.forEach((t, i) => {
        const error = errors?.[i]
        if (!errors) back(t, false)
        else if (error) patch(t.id, { status: 'error', error: error.message, finishedAt: Date.now() })
        else {
          patch(t.id, { status: 'done', loaded: t.size, finishedAt: Date.now() })
          completionListeners.forEach((l) => l(t))
        }
      })
    })
    .catch(async (e: Error & { code?: string }) => {
      if (e.code !== 'cancelled') {
        // Each is tried once more: together if some may have arrived.
        const retry = !first.again
        group.forEach((t) => (retry ? back(t, true) : patch(t.id, { status: 'error', error: e.message, finishedAt: Date.now() })))
        return
      }
      group.filter((t) => cancelled.has(t.id)).forEach((t) => patch(t.id, { status: 'cancelled', finishedAt: Date.now() }))
      // The rest goes on, once what had arrived is in its place.
      await new Promise((r) => setTimeout(r, 1000))
      group.filter((t) => !cancelled.has(t.id)).forEach((t) => back(t, true))
    })
    .finally(() => {
      ids.forEach((id) => aborters.delete(id))
      running--
      pump()
    })
}

function start(t: Transfer) {
  running++
  t.status = 'uploading'
  t.startedAt = Date.now()
  t.loaded = 0
  let lastLoaded = 0
  let lastTime = Date.now()
  let lastEmit = 0
  const { promise, abort } = uploadFile(t.rootId, t.path, t.file, (loaded) => {
    const now = Date.now()
    if (now - lastTime >= 500) {
      const instant = ((loaded - lastLoaded) / (now - lastTime)) * 1000
      t.speed = t.speed ? t.speed * 0.6 + instant * 0.4 : instant
      lastLoaded = loaded
      lastTime = now
    }
    t.loaded = loaded
    if (now - lastEmit > 120) {
      lastEmit = now
      emit()
    }
  }, t.prefix)
  aborters.set(t.id, abort)
  promise
    .then(() => {
      patch(t.id, { status: 'done', loaded: t.size, finishedAt: Date.now() })
      completionListeners.forEach((l) => l(t))
    })
    .catch((e: Error & { code?: string }) => {
      if (e.code === 'cancelled') patch(t.id, { status: 'cancelled', finishedAt: Date.now() })
      else patch(t.id, { status: 'error', error: e.message, finishedAt: Date.now() })
    })
    .finally(() => {
      aborters.delete(t.id)
      running--
      pump()
    })
}

export function enqueueUploads(rootId: string, rootName: string, path: string, files: File[], prefix = '') {
  for (const file of files) {
    transfers.unshift({
      id: crypto.randomUUID(),
      name: file.name,
      size: file.size,
      loaded: 0,
      status: 'queued',
      rootId,
      rootName,
      path,
      prefix,
      speed: 0,
      file,
    })
  }
  pump()
}

export function cancelTransfer(id: string) {
  const t = transfers.find((x) => x.id === id)
  if (!t) return
  if (t.status === 'queued') patch(id, { status: 'cancelled' })
  aborters.get(id)?.()
  emit()
}

export function retryTransfer(id: string) {
  const t = transfers.find((x) => x.id === id)
  if (!t || (t.status !== 'error' && t.status !== 'cancelled')) return
  patch(id, { status: 'queued', error: undefined, loaded: 0, speed: 0 })
  pump()
}

export function clearFinished() {
  transfers = transfers.filter((t) => t.status === 'queued' || t.status === 'uploading')
  emit()
}

export function onUploadComplete(listener: (t: Transfer) => void) {
  completionListeners.add(listener)
  return () => completionListeners.delete(listener)
}

export function useTransfers(): Transfer[] {
  return useSyncExternalStore(
    (cb) => {
      listeners.add(cb)
      return () => listeners.delete(cb)
    },
    () => transfers,
  )
}
