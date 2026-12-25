// The globe: the Earth, this device, its paired devices and the arcs between
// them. It only draws what it is told; every value comes from the service.

import {
  AdditiveBlending, BackSide, BufferAttribute, BufferGeometry, Color, Group, LinearMipmapLinearFilter, LinearSRGBColorSpace, Mesh, NoColorSpace, PerspectiveCamera, PlaneGeometry,
  Points, PointsMaterial, Raycaster, Scene, ShaderMaterial, SphereGeometry, Texture, TextureLoader, Vector2, Vector3, Vector4, WebGLRenderer,
} from 'three'
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js'
import large from './earth.jpg'
import small from './earth-small.jpg'
import { AIR_FRAGMENT, AIR_VERTEX, ARC_FRAGMENT, ARC_VERTEX, EARTH_FRAGMENT, EARTH_VERTEX, NODE_FRAGMENT, NODE_VERTEX } from './shaders'

export interface GlobeNode {
  id: string
  main: boolean
  lat: number
  lon: number
  /** At the spot of another device, whose light stands for both. */
  shares: boolean
  live: boolean
  /** Bytes per second from this device to the main one, and to it. */
  receiving: number
  sending: number
}

/** Where things are on the screen in this frame, in CSS pixels. */
export interface OnScreen {
  id: string
  x: number
  y: number
  /** 0 behind the Earth, 1 in full view. */
  seen: number
  /** The top of its arc. */
  arc: { x: number; y: number; seen: number } | null
}

interface Events {
  onFrame: (at: OnScreen[], width: number, height: number) => void
  onHover: (id: string | null) => void
  onSelect: (id: string | null) => void
  /** A click on the Earth while a place is being chosen. */
  onPlace: (lat: number, lon: number) => void
}

const RAD = Math.PI / 180
const SEGMENTS = 128
/** Below this, it is only devices saying hello. */
export const QUIET = 8192
const LAMPS = 12

function point(lat: number, lon: number, r = 1) {
  const phi = (lon + 180) * RAD
  const theta = (90 - lat) * RAD
  return new Vector3(-r * Math.sin(theta) * Math.cos(phi), r * Math.cos(theta), r * Math.sin(theta) * Math.sin(phi))
}

/** 0 for nothing, up to 1 for a very fast transfer. */
const busy = (bps: number) => (bps < QUIET ? 0 : Math.min(1, 0.4 + Math.log10(bps / QUIET) / 7))

/** Where the sun is above, to a degree or so. */
function sunNow() {
  const now = new Date()
  const day = (Date.UTC(now.getUTCFullYear(), now.getUTCMonth(), now.getUTCDate()) - Date.UTC(now.getUTCFullYear(), 0, 0)) / 864e5
  const hours = now.getUTCHours() + now.getUTCMinutes() / 60
  return point(-23.44 * Math.cos(((day + 10) / 365.24) * 2 * Math.PI), 180 - hours * 15)
}

class Node {
  readonly at = new Vector3()
  readonly mesh: Mesh<PlaneGeometry, ShaderMaterial>
  arc: Arc | null = null
  data: GlobeNode
  constructor(data: GlobeNode, plane: PlaneGeometry, screen: Vector2) {
    this.data = data
    this.mesh = new Mesh(
      plane,
      new ShaderMaterial({
        vertexShader: NODE_VERTEX,
        fragmentShader: NODE_FRAGMENT,
        uniforms: { screen: { value: screen }, size: { value: 60 }, live: { value: 0 }, central: { value: data.main ? 1 : 0 }, busy: { value: 0 }, marked: { value: 0 }, time: { value: 0 } },
        transparent: true,
        blending: AdditiveBlending,
        depthWrite: false,
      }),
    )
    this.mesh.frustumCulled = false
    this.mesh.renderOrder = data.main ? 4 : 3
  }
  dispose() {
    this.mesh.material.dispose()
    this.arc?.dispose()
  }
}

/** The line of light from the main device (0) to another one (1). */
class Arc {
  readonly mesh: Mesh<BufferGeometry, ShaderMaterial>
  readonly points: Vector3[] = []
  readonly top = new Vector3()
  grown = 0
  constructor(from: Vector3, to: Vector3, screen: Vector2) {
    const angle = from.angleTo(to)
    const high = 0.018 + Math.min(0.42, angle * 0.2)
    // Around the globe along the shortest way; any way will do to the far side.
    const axis = new Vector3().crossVectors(from, to)
    if (axis.lengthSq() < 1e-9) axis.set(0, 1, 0)
    axis.normalize()
    for (let i = 0; i <= SEGMENTS; i++) {
      const t = i / SEGMENTS
      this.points.push(from.clone().applyAxisAngle(axis, angle * t).normalize().multiplyScalar(1.004 + high * Math.sin(Math.PI * t) ** 0.9))
    }
    this.top.copy(this.points[SEGMENTS / 2])
    const n = (SEGMENTS + 1) * 2
    const [pos, before, after] = [new Float32Array(n * 3), new Float32Array(n * 3), new Float32Array(n * 3)]
    const [side, along] = [new Float32Array(n), new Float32Array(n)]
    const index: number[] = []
    for (let i = 0; i <= SEGMENTS; i++) {
      for (let s = 0; s < 2; s++) {
        const k = i * 2 + s
        this.points[i].toArray(pos, k * 3)
        this.points[Math.max(0, i - 1)].toArray(before, k * 3)
        this.points[Math.min(SEGMENTS, i + 1)].toArray(after, k * 3)
        side[k] = s ? 1 : -1
        along[k] = i / SEGMENTS
      }
      if (i < SEGMENTS) index.push(i * 2, i * 2 + 1, i * 2 + 2, i * 2 + 1, i * 2 + 3, i * 2 + 2)
    }
    const g = new BufferGeometry()
    g.setAttribute('position', new BufferAttribute(pos, 3))
    g.setAttribute('before', new BufferAttribute(before, 3))
    g.setAttribute('after', new BufferAttribute(after, 3))
    g.setAttribute('side', new BufferAttribute(side, 1))
    g.setAttribute('along', new BufferAttribute(along, 1))
    g.setIndex(index)
    this.mesh = new Mesh(
      g,
      new ShaderMaterial({
        vertexShader: ARC_VERTEX,
        fragmentShader: ARC_FRAGMENT,
        uniforms: {
          screen: { value: screen }, width: { value: 13 }, grown: { value: 0 }, live: { value: 0 }, sending: { value: 0 }, receiving: { value: 0 },
          moved: { value: new Vector2() }, beat: { value: -1 }, marked: { value: 0 }, time: { value: 0 }, beads: { value: Math.max(1, Math.round(angle * 2.2)) },
        },
        transparent: true,
        blending: AdditiveBlending,
        depthWrite: false,
        side: 2,
      }),
    )
    this.mesh.frustumCulled = false
    this.mesh.renderOrder = 2
  }
  dispose() {
    this.mesh.geometry.dispose()
    this.mesh.material.dispose()
  }
}

export class Globe {
  private renderer: WebGLRenderer
  private scene = new Scene()
  private camera = new PerspectiveCamera(38, 1, 0.05, 50)
  private controls: OrbitControls
  private world = new Group()
  private nodes = new Map<string, Node>()
  private plane = new PlaneGeometry(2, 2)
  private screen = new Vector2(1, 1)
  private earth: Mesh<SphereGeometry, ShaderMaterial>
  private size = { w: 1, h: 1 }
  private frame = 0
  private last = 0
  private clock = 0
  private flight: { from: Vector3; to: Vector3; t: number } | null = null
  private touched = false
  private swayed = 0
  /** Some devices are out of sight from here. */
  private around = false
  private hovered: string | null = null
  private selected: string | null = null
  private press: { x: number; y: number; name?: string } | null = null
  private pointer: { x: number; y: number } | null = null
  private observer: ResizeObserver
  private placing = false
  private sunAt = 0
  private disposed = false
  /** The middle of the picture may be off to a side, beside a panel. */
  private shift = { x: 0, y: 0 }

  constructor(
    private box: HTMLElement,
    private events: Events,
    private calm: boolean,
    phone: boolean,
  ) {
    this.renderer = new WebGLRenderer({ antialias: true, alpha: false, powerPreference: 'low-power' })
    this.renderer.setPixelRatio(Math.min(window.devicePixelRatio, 2))
    // Space: the page's own background there (SPACE in Globe.tsx), #0b0b0a.
    this.renderer.setClearColor(new Color(11 / 255, 11 / 255, 10 / 255), 1)
    this.renderer.outputColorSpace = LinearSRGBColorSpace
    const canvas = this.renderer.domElement
    canvas.className = 'absolute inset-0 size-full touch-none outline-none'
    canvas.setAttribute('aria-hidden', 'true')
    box.prepend(canvas)

    this.earth = new Mesh(
      new SphereGeometry(1, 160, 96),
      new ShaderMaterial({ vertexShader: EARTH_VERTEX, fragmentShader: EARTH_FRAGMENT, uniforms: { map: { value: new Texture() }, sun: { value: sunNow() }, lamps: { value: Array.from({ length: LAMPS }, () => new Vector4()) } } }),
    )
    // Dark until its picture is there.
    this.earth.visible = false
    new TextureLoader().load(phone || this.renderer.capabilities.maxTextureSize < 4096 ? small : large, (map) => {
      if (this.disposed) return map.dispose()
      map.colorSpace = NoColorSpace
      map.anisotropy = Math.min(8, this.renderer.capabilities.getMaxAnisotropy())
      map.minFilter = LinearMipmapLinearFilter
      this.earth.material.uniforms.map.value = map
      this.earth.visible = true
      this.box.dataset.ready = 'true'
    })
    const air = new Mesh(
      new SphereGeometry(1.2, 96, 64),
      new ShaderMaterial({ vertexShader: AIR_VERTEX, fragmentShader: AIR_FRAGMENT, side: BackSide, transparent: true, blending: AdditiveBlending, depthWrite: false }),
    )
    air.renderOrder = 1
    this.world.add(this.earth, air)
    this.scene.add(this.world, stars())

    this.controls = new OrbitControls(this.camera, canvas)
    Object.assign(this.controls, { enablePan: false, enableDamping: !calm, dampingFactor: 0.06, rotateSpeed: 0.45, zoomSpeed: 0.7, minDistance: 1.45, maxDistance: 7 })
    this.controls.addEventListener('start', () => {
      this.touched = true
      this.flight = null
    })
    this.camera.position.copy(point(20, 0, 3.2))

    canvas.addEventListener('pointerdown', this.onDown)
    canvas.addEventListener('pointermove', this.onMove)
    canvas.addEventListener('pointerup', this.onUp)
    canvas.addEventListener('pointercancel', this.onCancel)
    canvas.addEventListener('pointerleave', this.onLeave)
    box.addEventListener('pointerdown', this.onName)
    box.addEventListener('wheel', this.onNameWheel, { passive: false })
    this.observer = new ResizeObserver(() => this.resize())
    this.observer.observe(box)
    this.resize()
    this.frame = requestAnimationFrame(this.tick)
  }

  /** What is there now. New devices' arcs grow out of the main one. */
  update(list: GlobeNode[]) {
    const first = this.nodes.size === 0 && list.length > 0
    for (const [id, node] of this.nodes) {
      if (list.some((n) => n.id === id)) continue
      this.world.remove(node.mesh)
      if (node.arc) this.world.remove(node.arc.mesh)
      node.dispose()
      this.nodes.delete(id)
    }
    const main = list.find((n) => n.main)
    const moved = main && !this.nodes.get(main.id)?.at.equals(point(main.lat, main.lon, 1.004))
    for (const data of list) {
      let node = this.nodes.get(data.id)
      const at = point(data.lat, data.lon, 1.004)
      if (!node) {
        node = new Node(data, this.plane, this.screen)
        this.nodes.set(data.id, node)
        this.world.add(node.mesh)
      }
      const wasLive = node.data.live
      node.data = data
      // No line to a device in the same place.
      const apart = !data.main && !!main && (data.lat !== main.lat || data.lon !== main.lon)
      if (node.arc && !apart) {
        this.world.remove(node.arc.mesh)
        node.arc.dispose()
        node.arc = null
      }
      if (apart && (!node.arc || moved || !node.at.equals(at))) {
        if (node.arc) {
          this.world.remove(node.arc.mesh)
          node.arc.dispose()
        }
        node.arc = new Arc(point(main.lat, main.lon), at.clone().normalize(), this.screen)
        node.arc.grown = this.calm ? 1 : 0
        this.world.add(node.arc.mesh)
      } else if (node.arc && data.live && !wasLive && !this.calm) {
        node.arc.grown = 0
      }
      node.at.copy(at)
      node.mesh.position.copy(at)
      node.mesh.visible = !data.shares
    }
    if (first) this.recenter(true)
  }

  /** A device just answered: its light runs along the arc once. */
  beat(id: string) {
    const arc = this.nodes.get(id)?.arc
    if (arc && !this.calm && arc.mesh.material.uniforms.beat.value < 0) arc.mesh.material.uniforms.beat.value = 0
  }

  mark(selected: string | null, hovered: string | null) {
    this.selected = selected
    this.hovered = hovered
  }

  /** Turns so that all devices are in view. */
  recenter(now = false) {
    const all = [...this.nodes.values()]
    if (!all.length) return
    const middle = all.reduce((s, n) => s.add(n.at), new Vector3())
    // On opposite sides of the Earth there is no middle: this device, then.
    if (middle.length() < 0.25 * all.length) middle.copy((all.find((n) => n.data.main) ?? all[0]).at)
    middle.normalize()
    const widest = Math.max(0.2, ...all.map((n) => n.at.angleTo(middle)))
    this.around = widest > 1.15
    this.touched = false
    this.swayed = 0
    this.fly(middle, this.distance(widest), now)
  }

  /** Turns to one device. */
  face(id: string) {
    const node = this.nodes.get(id)
    const main = [...this.nodes.values()].find((n) => n.data.main)
    if (!node || !main) return
    this.touched = true
    const middle = node.data.main ? node.at.clone() : node.at.clone().add(main.at)
    if (middle.length() < 0.3) middle.copy(node.at)
    middle.normalize()
    this.fly(middle, this.distance(node.at.angleTo(middle)))
  }

  zoom(by: number) {
    this.touched = true
    const far = Math.min(this.controls.maxDistance, Math.max(this.controls.minDistance, this.camera.position.length() * by))
    this.fly(this.camera.position.clone().normalize(), far)
  }

  choosePlace(on: boolean) {
    this.placing = on
    this.renderer.domElement.style.cursor = on ? 'crosshair' : ''
  }

  /** Room taken by panels at the right and the bottom, in CSS pixels. */
  leaveRoom(right: number, bottom: number) {
    this.shift = { x: right / 2, y: bottom / 2 }
    this.resize()
  }

  dispose() {
    this.disposed = true
    this.box.removeEventListener('pointerdown', this.onName)
    this.box.removeEventListener('wheel', this.onNameWheel)
    cancelAnimationFrame(this.frame)
    this.observer.disconnect()
    this.controls.dispose()
    this.nodes.forEach((n) => n.dispose())
    this.scene.traverse((o) => {
      const m = o as Mesh<BufferGeometry, ShaderMaterial>
      m.geometry?.dispose()
      m.material?.dispose?.()
    })
    ;(this.earth.material.uniforms.map.value as Texture).dispose()
    this.renderer.dispose()
    this.renderer.domElement.remove()
  }

  /** How far away to be, so that everything within `angle` of the middle is
      in view, beside the panel and with room for the names. */
  private distance(angle: number) {
    const { w, h } = this.size
    const half = Math.max(80, Math.min(w / 2 - this.shift.x - 90, h / 2 - this.shift.y - 90))
    const room = Math.tan((this.camera.fov / 2) * RAD) * (half / (h / 2))
    // Past the horizon there is nothing to see: then the whole Earth.
    const a = Math.min(angle, 1.15)
    return Math.max(2.1, Math.cos(a) + Math.sin(a) / room, a > 1 ? 1 / Math.sin(Math.atan(room * 1.12)) : 0)
  }

  private fly(way: Vector3, far: number, now = false) {
    const to = way.clone().multiplyScalar(Math.min(this.controls.maxDistance, far))
    if (now || this.calm) {
      this.camera.position.copy(to)
      this.flight = null
    } else this.flight = { from: this.camera.position.clone(), to, t: 0 }
  }

  private resize() {
    const { clientWidth: w, clientHeight: h } = this.box
    if (!w || !h) return
    this.size = { w, h }
    this.screen.set(w, h)
    this.renderer.setSize(w, h, false)
    this.camera.aspect = w / h
    this.camera.setViewOffset(w, h, this.shift.x, this.shift.y, w, h)
  }

  private tick = (now: number) => {
    this.frame = requestAnimationFrame(this.tick)
    const quiet = !this.flight && !this.press && ![...this.nodes.values()].some((n) => n.data.sending + n.data.receiving > QUIET)
    // Half the frames are enough for a slow turn.
    if (quiet && now - this.last < 30) return
    const dt = Math.min(0.1, (now - this.last) / 1000)
    this.last = now
    this.clock += dt
    if (now - this.sunAt > 60_000) {
      this.sunAt = now
      this.earth.material.uniforms.sun.value.copy(sunNow())
    }
    this.move(dt)
    for (const node of this.nodes.values()) this.light(node, dt)
    const lit = [...this.nodes.values()].filter((n) => !n.data.shares).slice(0, LAMPS)
    ;(this.earth.material.uniforms.lamps.value as Vector4[]).forEach((lamp, i) => {
      const n = lit[i]
      if (n) lamp.set(n.at.x, n.at.y, n.at.z, n.mesh.material.uniforms.live.value * (n.data.main ? 1.5 : 1))
      else lamp.set(0, 0, 0, 0)
    })
    this.renderer.render(this.scene, this.camera)
    this.report()
  }

  private move(dt: number) {
    if (this.flight) {
      const f = this.flight
      f.t = Math.min(1, f.t + dt / 1.5)
      const e = f.t < 0.5 ? 4 * f.t ** 3 : 1 - (-2 * f.t + 2) ** 3 / 2
      const [a, b] = [f.from.clone().normalize(), f.to.clone().normalize()]
      const angle = a.angleTo(b)
      const axis = new Vector3().crossVectors(a, b)
      if (axis.lengthSq() < 1e-8) axis.set(0, 1, 0)
      this.camera.position.copy(a.applyAxisAngle(axis.normalize(), angle * e).multiplyScalar(f.from.length() + (f.to.length() - f.from.length()) * e))
      if (f.t === 1) this.flight = null
    } else if (!this.touched && !this.calm) {
      // Left alone, it sways a little, so that it looks round. When devices
      // are on the far side too, it keeps turning, so that each has its turn.
      const sway = Math.sin(this.swayed * 0.22) * 0.16
      this.swayed += dt
      const next = Math.sin(this.swayed * 0.22) * 0.16
      this.camera.position.applyAxisAngle(new Vector3(0, 1, 0), this.around ? -dt * 0.045 : next - sway)
    }
    this.controls.update()
  }

  private light(node: Node, dt: number) {
    const u = node.mesh.material.uniforms
    const near = (v: number, to: number, speed: number) => v + (to - v) * Math.min(1, dt * speed)
    const marked = node.data.id === this.hovered || node.data.id === this.selected ? 1 : 0
    const [sending, receiving] = node.data.live ? [busy(node.data.sending), busy(node.data.receiving)] : [0, 0]
    u.live.value = near(u.live.value, node.data.live ? 1 : 0, 3)
    u.marked.value = near(u.marked.value, marked, 10)
    u.busy.value = this.calm ? 0 : near(u.busy.value, Math.max(sending, receiving), 4)
    u.size.value = node.data.main ? 86 : 54
    u.time.value = this.clock
    const arc = node.arc
    if (!arc) return
    const a = arc.mesh.material.uniforms
    arc.grown = Math.min(1, arc.grown + dt / 1.6)
    a.grown.value = 1 - (1 - arc.grown) ** 3
    a.live.value = u.live.value
    a.marked.value = u.marked.value
    a.sending.value = near(a.sending.value, sending, 4)
    a.receiving.value = near(a.receiving.value, receiving, 4)
    if (!this.calm) {
      a.time.value = this.clock
      a.moved.value.x += dt * (0.35 + sending * 1.1)
      a.moved.value.y += dt * (0.35 + receiving * 1.1)
      if (a.beat.value >= 0) a.beat.value = a.beat.value > 1.3 ? -1 : a.beat.value + dt / 1.4
    }
  }

  private project(at: Vector3) {
    const p = at.clone().project(this.camera)
    // Behind the Earth, or just around its edge?
    const eye = this.camera.position
    const ray = at.clone().sub(eye)
    const reach = ray.length()
    ray.normalize()
    const along = -eye.dot(ray)
    const pass = Math.sqrt(Math.max(0, eye.lengthSq() - along * along))
    const hidden = along > 0 && along < reach && pass < 1
    return { x: ((p.x + 1) / 2) * this.size.w, y: ((1 - p.y) / 2) * this.size.h, seen: hidden ? Math.max(0, 1 - (1 - pass) * 45) : 1 }
  }

  private report() {
    this.events.onFrame(
      [...this.nodes.values()].map((n) => ({ id: n.data.id, ...this.project(n.at), arc: n.arc && this.project(n.arc.top) })),
      this.size.w,
      this.size.h,
    )
    if (this.pointer && !this.press) {
      const id = this.placing ? null : this.find(this.pointer.x, this.pointer.y)
      if (!this.placing) this.renderer.domElement.style.cursor = id ? 'pointer' : 'grab'
      if (id !== this.told) this.events.onHover((this.told = id))
    }
  }
  private told: string | null = null

  /** The device, or the arc to it, under the pointer. */
  private find(x: number, y: number, reach = 1) {
    let best: string | null = null
    let near = Infinity
    for (const n of this.nodes.values()) {
      const p = this.project(n.at)
      const d = p.seen > 0.4 ? Math.hypot(p.x - x, p.y - y) : Infinity
      if (d < 20 * reach && d < near) [best, near] = [n.data.id, d]
    }
    if (best) return best
    for (const n of this.nodes.values()) {
      for (let i = 4; n.arc && i < SEGMENTS - 3; i += 2) {
        const p = this.project(n.arc.points[i])
        const d = p.seen > 0.4 ? Math.hypot(p.x - x, p.y - y) : Infinity
        if (d < 9 * reach && d < near) [best, near] = [n.data.id, d]
      }
    }
    return best
  }

  private at(e: PointerEvent) {
    const r = this.renderer.domElement.getBoundingClientRect()
    return { x: e.clientX - r.left, y: e.clientY - r.top }
  }
  private onDown = (e: PointerEvent) => {
    this.press = this.at(e)
    if (!this.placing) this.renderer.domElement.style.cursor = 'grabbing'
  }
  /** The names lie over the globe. A finger or a mouse that lands on one still
      turns and zooms it: the canvas takes the pointer from there. */
  private onName = (e: PointerEvent) => {
    const canvas = this.renderer.domElement
    if (e.target === canvas || this.placing) return
    canvas.dispatchEvent(new PointerEvent(e.type, e))
    const name = (e.target as Element).closest<HTMLElement>('[data-device]')?.dataset.device
    if (this.press && name) this.press.name = name
  }
  private onNameWheel = (e: WheelEvent) => {
    if (e.target === this.renderer.domElement) return
    e.preventDefault()
    this.renderer.domElement.dispatchEvent(new WheelEvent(e.type, e))
  }
  private onMove = (e: PointerEvent) => {
    this.pointer = e.pointerType === 'mouse' ? this.at(e) : null
  }
  private onLeave = () => {
    this.pointer = null
    if (this.told) this.events.onHover((this.told = null))
  }
  private onCancel = () => {
    this.press = null
  }
  private onUp = (e: PointerEvent) => {
    const from = this.press
    const at = this.at(e)
    this.press = null
    // A turn of the globe is not a click.
    if (!from || Math.hypot(at.x - from.x, at.y - from.y) > 6) return
    if (!this.placing) return this.events.onSelect(from.name ?? this.find(at.x, at.y, e.pointerType === 'mouse' ? 1 : 1.6))
    const ray = new Raycaster()
    ray.setFromCamera(new Vector2((at.x / this.size.w) * 2 - 1, 1 - (at.y / this.size.h) * 2), this.camera)
    const hit = ray.ray.origin.clone()
    const b = hit.dot(ray.ray.direction)
    const c = b * b - hit.lengthSq() + 1
    if (c < 0) return
    hit.addScaledVector(ray.ray.direction, -b - Math.sqrt(c))
    const lat = Math.asin(Math.min(1, Math.max(-1, hit.y))) / RAD
    const lon = ((Math.atan2(hit.z, -hit.x) / RAD + 360) % 360) - 180
    this.events.onPlace(Math.round(lat * 100) / 100, Math.round(lon * 100) / 100)
  }
}

function stars() {
  const n = 1400
  const at = new Float32Array(n * 3)
  const color = new Float32Array(n * 3)
  let seed = 7
  const next = () => (seed = (seed * 16807) % 2147483647) / 2147483647
  for (let i = 0; i < n; i++) {
    const [z, a] = [next() * 2 - 1, next() * Math.PI * 2]
    const r = Math.sqrt(1 - z * z)
    at.set([r * Math.cos(a) * 20, z * 20, r * Math.sin(a) * 20], i * 3)
    const b = 0.1 + next() ** 6 * 0.6
    color.set([b, b * 0.97, b * 0.88], i * 3)
  }
  const g = new BufferGeometry()
  g.setAttribute('position', new BufferAttribute(at, 3))
  g.setAttribute('color', new BufferAttribute(color, 3))
  return new Points(g, new PointsMaterial({ size: 1.6, sizeAttenuation: false, vertexColors: true, depthWrite: false }))
}

export function canDraw() {
  try {
    return !!document.createElement('canvas').getContext('webgl2')
  } catch {
    return false
  }
}
