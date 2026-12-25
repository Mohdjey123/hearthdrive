import { lazy, type ComponentType } from 'react'
import { loadPart } from '../lib/loadPart'

// Pages come in when they are first opened, so the app itself starts with
// only what its first screen needs. Overview and Files are that screen and
// stay in the main file.

const loads: (() => Promise<unknown>)[] = []

// eslint-disable-next-line @typescript-eslint/no-explicit-any
function page<P extends ComponentType<any>>(load: () => Promise<P>) {
  loads.push(load)
  return lazy(async () => ({ default: await loadPart(load) }))
}

export const Duplicates = page(() => import('./Duplicates').then((m) => m.Duplicates))
export const Automation = page(() => import('./Automation').then((m) => m.Automation))
export const Plugins = page(() => import('./Plugins').then((m) => m.Plugins))
export const Photos = page(() => import('./Photos').then((m) => m.Photos))
export const Media = page(() => import('./Media').then((m) => m.Media))
export const Documents = page(() => import('./Documents').then((m) => m.Documents))
export const Storage = page(() => import('./Storage').then((m) => m.Storage))
export const Globe = page(() => import('./Globe').then((m) => m.Globe))
export const Devices = page(() => import('./Devices').then((m) => m.Devices))
export const Transfers = page(() => import('./Transfers').then((m) => m.Transfers))
export const Sync = page(() => import('./Sync').then((m) => m.Sync))
export const Backup = page(() => import('./Backup').then((m) => m.Backup))
export const Backups = page(() => import('./Backups').then((m) => m.Backups))
export const Copies = page(() => import('./Copies').then((m) => m.Copies))
export const Health = page(() => import('./Health').then((m) => m.Health))
export const Shares = page(() => import('./Shares').then((m) => m.Shares))
export const History = page(() => import('./History').then((m) => m.History))
export const Settings = page(() => import('./Settings').then((m) => m.Settings))
export const Terminal = page(() => import('./Terminal').then((m) => m.Terminal))
export const Setup = page(() => import('./Setup').then((m) => m.Setup))
export const Login = page(() => import('./Login').then((m) => m.Login))

/** Fetches the other pages one by one while nothing else goes on, so opening
 *  one shows no wait. One that fails now is fetched when it is opened. */
export function loadPagesWhenIdle() {
  let stopped = false
  const next = async (at: number) => {
    if (stopped || at >= loads.length) return
    await loads[at]().catch(() => {})
    setTimeout(() => void next(at + 1), 50)
  }
  const timer = setTimeout(() => void next(0), 1500)
  return () => {
    stopped = true
    clearTimeout(timer)
  }
}
