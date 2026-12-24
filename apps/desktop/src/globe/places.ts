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

/** The point `far` degrees from `from`, in the direction `turn` (degrees from north). */
function away(from: { lat: number; lon: number }, far: number, turn: number) {
  const [lat, d, t] = [from.lat * RAD, far * RAD, turn * RAD]
  const lat2 = Math.asin(Math.sin(lat) * Math.cos(d) + Math.cos(lat) * Math.sin(d) * Math.cos(t))
  const lon2 = from.lon * RAD + Math.atan2(Math.sin(t) * Math.sin(d) * Math.cos(lat), Math.cos(d) - Math.sin(lat) * Math.sin(lat2))
  return { lat: lat2 / RAD, lon: ((lon2 / RAD + 540) % 360) - 180 }
}

export interface Placed {
  device: Device
  /** Where it is, as far as is known. */
  spot: Spot
  /** Where it is drawn: devices in one place are spread around it. */
  lat: number
  lon: number
}

/** Closer than this, two devices would be drawn on top of each other. */
const TOGETHER = 4

/** Puts this device and its paired ones on the globe. */
export function placeAll(devices: Device[]): Placed[] {
  const me = devices.find((d) => d.is_local)
  if (!me) return []
  const here: Spot = spotOf(me) ?? { ...ownSpot(), by: 'guess' }
  const out: Placed[] = [{ device: me, spot: here, lat: here.lat, lon: here.lon }]
  const peers = devices.filter((d) => !d.is_local).sort((a, b) => a.created_at - b.created_at || a.id.localeCompare(b.id))
  for (const device of peers) {
    const spot: Spot = spotOf(device) ?? { ...here, by: 'guess' }
    let at = { lat: spot.lat, lon: spot.lon }
    // Around the place in a widening circle until there is room.
    for (let n = 0; n < 60 && out.some((o) => degreesApart(o, at) < TOGETHER); n++) {
      at = away(spot, 8 + Math.floor(n / 6) * 5, 62 + n * 63)
    }
    out.push({ device, spot, ...at })
  }
  return out
}

/** The place of this browser's own time zone. */
function ownSpot() {
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  const [lat, lon] = ZONES[zone] ?? [51.48, 0]
  return { lat, lon, name: ZONES[zone] ? zoneCity(zone) : 'Not known' }
}
