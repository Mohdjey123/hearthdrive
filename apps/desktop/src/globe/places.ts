// Where a device is on the globe. Nothing is looked up on the internet:
// a device tells the ones it is paired with its time zone, and a person can
// say where it really is.

import type { Device } from '../services/api'
import table from './zones.json'

const ZONES = table as unknown as Record<string, [number, number]>

export interface Spot {
  lat: number
  lon: number
  /** "Toronto" */
  name: string
  /** Set by a person, by the device's time zone, or not known at all. */
  by: 'person' | 'zone' | 'guess'
}

export const zoneCity = (zone: string) => (zone.split('/').pop() ?? zone).replace(/_/g, ' ')

/** Every place there is a time zone for, to choose from. */
export const CITIES = Object.entries(ZONES)
  .map(([zone, [lat, lon]]) => ({ zone, name: zoneCity(zone), region: zone.split('/').slice(0, -1).join(', ').replace(/_/g, ' '), lat, lon }))
  .sort((a, b) => a.name.localeCompare(b.name))

export function spotOf(d: Device): Spot | null {
  if (d.place) return { ...d.place, name: d.place.name || 'Chosen place', by: 'person' }
  const at = d.time_zone ? ZONES[d.time_zone] : undefined
  return at ? { lat: at[0], lon: at[1], name: zoneCity(d.time_zone!), by: 'zone' } : null
}

const RAD = Math.PI / 180

export function degreesApart(a: { lat: number; lon: number }, b: { lat: number; lon: number }) {
  const c = Math.sin(a.lat * RAD) * Math.sin(b.lat * RAD) + Math.cos(a.lat * RAD) * Math.cos(b.lat * RAD) * Math.cos((a.lon - b.lon) * RAD)
  return Math.acos(Math.min(1, Math.max(-1, c))) / RAD
}

export interface Placed {
  device: Device
  /** Where it is, as far as is known. */
  spot: Spot
  /** Where it is drawn: devices in one place share one spot. */
  lat: number
  lon: number
  /** Drawn at the spot of a device before it. */
  shares: boolean
}

/** Closer than this (about 50 km), devices are in one place. */
const TOGETHER = 0.5

/** Puts this device and its paired ones on the globe. */
export function placeAll(devices: Device[]): Placed[] {
  const me = devices.find((d) => d.is_local)
  if (!me) return []
  const here: Spot = spotOf(me) ?? { ...ownSpot(), by: 'guess' }
  const out: Placed[] = [{ device: me, spot: here, lat: here.lat, lon: here.lon, shares: false }]
  const peers = devices.filter((d) => !d.is_local).sort((a, b) => a.created_at - b.created_at || a.id.localeCompare(b.id))
  for (const device of peers) {
    const spot: Spot = spotOf(device) ?? { ...here, by: 'guess' }
    const there = out.find((o) => !o.shares && degreesApart(o, spot) < TOGETHER)
    out.push({ device, spot, lat: (there ?? spot).lat, lon: (there ?? spot).lon, shares: !!there })
  }
  return out
}

/** The place of this browser's own time zone. */
function ownSpot() {
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const [lat, lon] = ZONES[zone] ?? [51.48, 0]
  return { lat, lon, name: ZONES[zone] ? zoneCity(zone) : 'Not known' }
}
