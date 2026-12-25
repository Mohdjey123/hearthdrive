// Typed client for the nexus-service `/api/v1` API.

import { withErrorCode } from '../lib/errors'

export type Availability =
  | 'online' | 'offline' | 'synchronizing' | 'downloading' | 'uploading' | 'missing' | 'error'

export type Role = 'owner' | 'administrator' | 'editor' | 'contributor' | 'viewer' | 'restricted'

export interface FileEntry {
  id: string
  root_id: string
  relative_path: string
  parent_path: string
  filename: string
  is_dir: boolean
  extension: string | null
  mime_type: string | null
  size: number
  created_at: number | null
  modified_at: number | null
  content_hash: string | null
  indexed_at: number
  availability: Availability
}

export interface RootSummary { id: string; name: string; online: boolean; read_only: boolean }

/** What someone may do in a shared folder: open it, change it, or only add files. */
export type FolderAccess = 'view' | 'edit' | 'add'
export interface FolderMember {
  /** `user:<id>`, `device:<id>` or `group:<id>`. */
  member: string
  access: FolderAccess
  added_at: number
  kind: 'person' | 'device' | 'group'
  name: string
  /** Why they can do less (or more) than `access` says. */
  note: string | null
}
/** A group of people on this computer ("Family"), to share folders with all of them. */
export interface PeopleGroup {
  id: string
  name: string
  created_at: number
  members: { user_id: string; username: string }[]
  /** Names of the folders shared with the group. */
  folders: string[]
}
export interface SharedFolder {
  id: string
  root: RootSummary
  path: string
  name: string
  created_by: string
  created_at: number
  /** `null` when the folder was moved or deleted outside HearthDrive. */
  file_id: string | null
  members: FolderMember[]
}
/** A folder someone shared with the person signed in. */
export interface SharedWithMe {
  id: string
  name: string
  root: RootSummary
  path: string
  access: FolderAccess
  shared_by: string
  /** They see all of its storage location anyway. */
  sees_all: boolean
}
export interface FileComment {
  id: string
  file_id: string
  author: string
  body: string
  created_at: number
  /** The moment of a video it is about. */
  at_ms?: number | null
  can_delete: boolean
  /** Written through a review link, by someone without an account. */
  guest?: boolean
  /** Private: who sees it besides its author (nobody, when empty). */
  visible_to?: string[]
}
/** Someone a private comment can be for. */
export interface CommentReader { member: string; kind: 'person' | 'group' | 'device'; name: string }
export interface CommentAudience { readers: CommentReader[]; review_links: number }
/** Small copies of a folder's videos. */
export interface OptimizeState {
  on: boolean
  height: number
  available: boolean
  inside: string | null
  videos: number
  done: number
  small: number
  failed: number
  video_bytes: number
  copy_bytes: number
  working: { name: string; progress: number } | null
}
export interface FileDetails extends FileEntry { root: RootSummary }
export interface FoundItem extends FileEntry { root_name: string }

export type FileKindFilter = 'image' | 'video' | 'audio' | 'document' | 'archive' | 'code' | 'other' | 'folder'

export interface SearchFilters {
  root_id?: string
  kind?: FileKindFilter
  modified_after?: number
  modified_before?: number
  min_size?: number
  max_size?: number
  tag?: string
  /** Only what can be opened now. */
  available?: boolean
}

export interface DuplicateGroup { hash: string; size: number; wasted: number; files: FoundItem[] }

export interface ArchiveListing {
  format: string
  entries: { path: string; size: number; is_dir: boolean }[]
  total_entries: number
  total_size: number
  truncated: boolean
}

export interface ScanState {
  root_id: string
  status: 'idle' | 'scanning' | 'error' | 'offline'
  files_seen: number
  bytes_seen: number
  started_at: number | null
  completed_at: number | null
  error: string | null
}

export interface StorageRoot {
  id: string
  device_id: string
  name: string
  absolute_path: string
  root_type: 'managed' | 'existing' | 'external'
  read_only: boolean
  enabled: boolean
  created_at: number
  online: boolean
  scanning: boolean
  stats: { files: number; dirs: number; bytes: number }
  scan: ScanState | null
  disk: { total_bytes: number; available_bytes: number } | null
}

export interface Drive {
  mount_point: string
  label: string
  file_system: string
  total_bytes: number
  available_bytes: number
  removable: boolean
  kind: string
}

export interface Device {
  id: string
  name: string
  device_type: string
  public_key: string | null
  network_address: string | null
  is_local: boolean
  last_seen: number | null
  status: string
  created_at: number
  role: Role
  latency_ms: number | null
  paired_at: number | null
  version: string | null
  online: boolean
  fingerprint: string | null
  addresses: string[]
  /** How traffic to the device flows right now: `direct <ip:port>` or `relay <url>`. */
  route: string | null
  /** Storage locations on this node the device may see; `null` means all. */
  allowed_roots: string[] | null
  roots: number
  indexed_bytes: number
  /** The paired device that introduced this one; `null` if paired directly. */
  introduced_by: string | null
  /** When it was blocked: its requests are refused and nothing is sent to it. */
  blocked_at: number | null
  /** Bytes per second received from and sent to it right now. */
  rx_bps: number
  tx_bps: number
  /** Why it cannot be reached, while it cannot. */
  unreachable: { reason: string; detail: string; since: number } | null
  /** It can be woken over the network (Wake-on-LAN). */
  can_wake: boolean
  /** Its time zone ("Europe/London"), once it has reported it. */
  time_zone?: string | null
  /** Where a person on this device says it is. */
  place?: Place | null
}

export interface Place { lat: number; lon: number; name: string }

/** What a paired device is doing right now. */
export type DeviceActivity = Pick<Device, 'id' | 'online' | 'latency_ms' | 'route' | 'rx_bps' | 'tx_bps'>

/** What HearthDrive read from inside a photo, video or song. */
export interface MediaInfo {
  kind: 'photo' | 'video' | 'music' | 'other'
  taken_at: number | null
  width: number | null
  height: number | null
  camera: string | null
  lens: string | null
  latitude: number | null
  longitude: number | null
  duration_ms: number | null
  title: string | null
  artist: string | null
  album: string | null
  album_artist: string | null
  track: number | null
  disc: number | null
  year: number | null
  genre: string | null
  show_name: string | null
  season: number | null
  episode: number | null
  media_type: 'film' | 'episode' | 'music' | 'home_video' | null
  error: string | null
}

export type PhotoItem = FileEntry & {
  media: MediaInfo
  thumb_url: string | null
  preview_url: string | null
  content_url?: string
}

export interface PhotoAlbum {
  id: string
  name: string
  created_by: string
  created_at: number
  cover_id: string | null
  cover_url: string | null
  items: number
  mine: boolean
  can_add: boolean
  members: { member: string; can_add: boolean }[]
}

export interface PhotoPlace { file_id: string; root_id: string; latitude: number; longitude: number; taken_at: number | null; thumb_url: string }

export type PhotoQuery = { kind?: 'photo' | 'video'; from?: number; to?: number; camera?: string; root_id?: string; place?: 1; people?: 1; offset?: number; limit?: number }

/** Photo calls for this computer (`''`) or a paired device's proxy prefix. */
export function photoApi(prefix = '') {
  return {
    list: (query: PhotoQuery = {}) => request<{ items: PhotoItem[]; more: boolean }>('GET', `${prefix}/photos${q(query)}`),
    months: (query: PhotoQuery = {}) =>
      request<{ months: { month: string; count: number }[]; cameras: [string, number][]; reading: boolean }>('GET', `${prefix}/photos/months${q(query)}`),
    places: () => request<PhotoPlace[]>('GET', `${prefix}/photos/places`),
    memories: () => request<{ year: number; years_ago: number; items: PhotoItem[] }[]>('GET', `${prefix}/photos/memories`),
    similar: () => request<PhotoItem[][]>('GET', `${prefix}/photos/similar`),
    albums: () => request<PhotoAlbum[]>('GET', `${prefix}/albums`),
    album: (id: string) => request<PhotoAlbum & { items: PhotoItem[] }>('GET', `${prefix}/albums/${id}`),
    createAlbum: (name: string, file_ids: string[] = []) => request<PhotoAlbum>('POST', `${prefix}/albums`, { name, file_ids }),
    changeAlbum: (id: string, b: { name?: string; cover_id?: string; add?: string[]; remove?: string[]; members?: { member: string; can_add: boolean }[] }) =>
      request<PhotoAlbum>('PATCH', `${prefix}/albums/${id}`, b),
    deleteAlbum: (id: string) => request<void>('DELETE', `${prefix}/albums/${id}`),
    /** A URL from the API (`/api/v1/...`), made absolute and routed to the device. */
    url: (path: string | null | undefined) => (path ? absoluteUrl(prefix ? path.replace(/^\/api\/v1/, `/api/v1${prefix}`) : path) : null),
  }
}

export interface Playback { file_id: string; position_ms: number; duration_ms: number | null; device_name: string | null; updated_at: number }
export type LibraryItem = FileEntry & { media: MediaInfo; playback: Playback | null }
export interface MusicAlbum { album: string; artist: string; year: number | null; tracks: number; duration_ms: number; first_file: string }
export interface LibraryCapabilities { transcode: boolean; ocr: boolean; faces: boolean; ocr_images: boolean }
/** How a video can be watched. URLs are the API's own. */
export interface VideoInfo {
  size: number
  duration_ms: number | null
  width: number | null
  height: number | null
  codec: string | null
  pixels: string | null
  audio: string | null
  hdr: boolean
  kbps: number | null
  original: string
  adaptive: string | null
  qualities: { height: number; kbps: number }[]
  small: { file_id: string; height: number; size: number; url: string } | null
}
export interface FileTag { tag: string; auto: boolean; added_by: string; added_at: number }
export interface DocText { method: string | null; chars: number; read_at: number; error: string | null }

/** Media library calls for this computer (`''`) or a paired device's proxy prefix. */
export function libraryApi(prefix = '') {
  return {
    music: () => request<MusicAlbum[]>('GET', `${prefix}/library/music`),
    items: (type: 'music' | 'film' | 'episode' | 'home_video', f: { album?: string; artist?: string; show?: string } = {}) =>
      request<LibraryItem[]>('GET', `${prefix}/library/items${q({ type, ...f })}`),
    capabilities: () => request<LibraryCapabilities>('GET', `${prefix}/library/capabilities`),
    continueWatching: () => request<(FileEntry & { media: MediaInfo; playback: Playback })[]>('GET', `${prefix}/playback`),
    playback: (id: string) => request<Playback | null>('GET', `${prefix}/playback/${id}`),
    savePlayback: (id: string, b: { position_ms: number; duration_ms?: number; device?: string }) => request<void>('PUT', `${prefix}/playback/${id}`, b),
    video: (id: string) => request<VideoInfo>('GET', `${prefix}/files/${id}/video`),
    streamLink: (id: string) => request<{ url: string }>('POST', `${prefix}/files/${id}/stream-link`),
    tags: () => request<{ tag: string; files: number }[]>('GET', `${prefix}/tags`),
    fileTags: (id: string) => request<{ tags: FileTag[]; text: DocText | null }>('GET', `${prefix}/files/${id}/tags`),
    setFileTags: (id: string, tags: string[], keep_auto?: string[]) =>
      request<{ tags: FileTag[]; text: DocText | null }>('PUT', `${prefix}/files/${id}/tags`, { tags, keep_auto }),
    setDocumentSettings: (ocr_images: boolean) => request<LibraryCapabilities>('PUT', `${prefix}/documents/settings`, { ocr_images }),
    /** A URL from the API, made absolute and routed to the device. */
    url: (path: string) => absoluteUrl(prefix ? path.replace(/^\/api\/v1/, `/api/v1${prefix}`) : path),
  }
}

/** A document in a list: the file with its date, sender and amount. */
export interface DocItem extends FileEntry {
  title: string | null
  /** `YYYY-MM-DD`: typed, else found in the text, else the file's date. */
  doc_date: string | null
  sender: string | null
  amount: string | null
  has_note: boolean
  /** Tags separated by `|`. */
  tags: string | null
  method: string | null
  thumb_url: string | null
}
export interface DocCount { value: string; count: number }
export interface DocMeta {
  found_date: string | null
  found_sender: string | null
  found_amount: string | null
  title: string | null
  doc_date: string | null
  sender: string | null
  amount: string | null
  note: string | null
  edited_by: string | null
  edited_at: number | null
}
export interface DocDetails { meta: DocMeta; tags: FileTag[]; text: DocText | null; can_edit: boolean }
export type DocQuery = { q?: string; tag?: string; year?: string; sender?: string; offset?: number; limit?: number }
export type DocEdit = { title?: string; date?: string; sender?: string; amount?: string; note?: string }

/** Document calls for this computer (`''`) or a paired device's proxy prefix. */
export function docApi(prefix = '') {
  return {
    list: (query: DocQuery = {}) =>
      request<{ items: DocItem[]; more: boolean; years: DocCount[]; senders: DocCount[]; tags: DocCount[] }>('GET', `${prefix}/documents${q(query)}`),
    get: (id: string) => request<DocDetails>('GET', `${prefix}/documents/${id}`),
    update: (id: string, b: DocEdit) => request<DocDetails>('PATCH', `${prefix}/documents/${id}`, b),
    /** A URL from the API, made absolute and routed to the device. */
    url: (path: string | null | undefined) => (path ? absoluteUrl(prefix ? path.replace(/^\/api\/v1/, `/api/v1${prefix}`) : path) : null),
  }
}

/** A HearthDrive device heard on the local network. */
export interface NearbyDevice {
  id: string
  name: string
  device_type: string
  address: string
  fingerprint: string | null
  version: string
  paired: boolean
  /** The pairing link it offers while its Add device window is open. */
  invite: string | null
}

export type NetworkState = 'off' | 'starting' | 'online' | 'local_only'

export interface NetworkStatus {
  provider: 'p2p'
  display_name: string
  state: NetworkState
  connected: boolean
  detail: string
  relay_mode: 'default' | 'custom' | 'disabled'
  relay_url: string | null
  relay_error: string | null
  direct_addresses: string[]
  address_lookup: boolean
}

export interface NetworkInfo {
  status: NetworkStatus
  remote_enabled: boolean
  /** Ways other devices can reach this one: `relay:<url>` or `ip:port`. */
  advertised: string[]
  updated_at: number
  generation: number
  device_id: string
  fingerprint: string
}

export interface Invite { session_id: string; link: string; expires_at: number; fingerprint: string; addresses: string[] }

export interface PairingRequest {
  id: string
  session_id: string
  device_id: string
  name: string
  device_type: string
  public_key: string
  version: string | null
  remote_ip: string | null
  status: string
  created_at: number
  fingerprint: string | null
  addresses: string[]
}

export interface JoinState {
  id: string
  host_device_id: string
  host_name: string
  host_fingerprint: string
  /** How the host was reached: `direct <ip:port>` or `relay <url>`. */
  route: string | null
  status: 'waiting' | 'approved' | 'rejected' | 'expired' | 'failed'
  error: string | null
  created_at: number
}

export interface User {
  id: string
  username: string
  role: Role
  created_at: number
  /** Storage locations (here or on paired devices) the person is limited to; `null` = all. */
  allowed_roots: string[] | null
}
/** An account as People lists it, with how it signs in. */
export interface Person extends User {
  two_factor: boolean
  passkeys: number
  locked_at: number | null
}
export interface Me { user_id: string | null; username: string; role: Role; local: boolean; device_id: string | null }
export interface Session { token: string; expires_at: number; user: User }
/** The password was right; a code from the authenticator app is needed next. */
export interface CodeNeeded { two_factor: true; ticket: string }
/** Two-step sign-in is required here, and has to be set up first. */
export interface SetupNeeded { setup_two_factor: true; ticket: string }
export interface SignInPolicy {
  two_step_required: boolean
  /** People who have not set it up. */
  without: string[]
}

export interface Passkey { id: string; name: string; created_at: number; last_used_at: number | null }
export interface SignInSession {
  id: string
  /** The browser's user agent. */
  client: string | null
  /** password, password+code, password+recovery, passkey or setup. */
  method: string | null
  created_at: number
  last_used_at: number | null
  expires_at: number
  current: boolean
}
export interface SecurityStatus {
  two_factor: boolean
  two_factor_since: number | null
  /** Everyone has to use it here. */
  two_factor_required?: boolean
  recovery_codes_left: number
  passkeys: Passkey[]
  sessions: SignInSession[]
  /** Whether passkeys can be used from this page. */
  passkeys_here: boolean
}
/** What the browser needs to make a passkey (base64url fields). */
export interface PasskeyOptions {
  challenge: string
  rp: { id: string; name: string }
  user: { id: string; name: string; display_name: string }
  algorithms: number[]
  exclude: string[]
}
export interface PasskeyAnswer {
  credential_id: string
  client_data: string
  authenticator_data: string
  signature: string
  user_handle: string | null
}

export interface SystemInfo {
  node: { device_id: string; name: string; hostname: string; version: string; platform: string }
  started_at: number
  uptime_ms: number
  data_dir: string
  network: Omit<NetworkInfo, 'device_id' | 'fingerprint'>
  fingerprint: string
}

export interface ListResponse {
  root: RootSummary
  path: string
  items: FileEntry[]
  total: number
  offset: number
  limit: number
}

/** Paired devices in File Explorer (Windows). */
export interface VirtualDriveStatus {
  supported: boolean
  enabled: boolean
  /** Registered and serving File Explorer right now. */
  running: boolean
  path: string
  default_path: string
  error: string | null
  cache: VirtualDriveCache
  cache_status: {
    used_bytes: number
    files: number
    kept_bytes: number
    frequent: number
    cleared: number
    checked_at: number | null
  }
}

export interface VirtualDriveCache {
  /** Most space downloaded files take, in GB (0: no limit). */
  limit_gb: number
  /** Downloaded files not opened this many days are cleared (0: never). */
  clear_after_days: number
  /** Often used files stay downloaded and are refreshed when they change. */
  keep_frequent: boolean
}

export interface TrashItem {
  id: string
  root_id: string
  root_name: string
  original_path: string
  filename: string
  is_dir: boolean
  size: number
  deleted_at: number
}

/** An earlier content of a file, kept when it was replaced. */
export interface FileVersion {
  id: string
  file_id: string
  size: number
  modified_at: number | null
  content_hash: string | null
  created_at: number
  created_by: string | null
}

/** A link anyone can download a file or folder with, until it expires. */
export interface ShareLink {
  id: string
  file_id: string
  root_id: string
  /** What recipients download (a folder becomes "Name.zip"). */
  name: string
  is_dir: boolean
  size: number
  /**
   * `pc`: served by the computer itself, nothing uploaded. `send`: an
   * encrypted copy on a Send service. `tempsh`: links made before 0.1.23.
   */
  provider: 'pc' | 'send' | 'tempsh'
  /** The Send service, or the page a link from this PC opens. */
  service: string
  /** The full link, key included; set once it works. */
  url: string | null
  expires_at: number
  downloads: number | null
  downloaded: number
  has_password: boolean
  status: 'uploading' | 'active' | 'expired' | 'failed'
  error: string | null
  job_id: string | null
  created_by: string
  created_at: number
  bytes_done: number | null
  bytes_total: number | null
  /** For watching or viewing the file and commenting on it (since 1.2). */
  review?: boolean
  /** A review link that also offers the original. */
  can_download?: boolean
  /** Comments that came through a review link. */
  comments?: number
}

export interface ShareServices {
  /** Links for review can be made there (since 1.2). */
  review?: boolean
  /** Videos play through them in smaller versions. */
  ffmpeg?: boolean
  send_url: string
  send: { MAX_FILE_SIZE: number; MAX_DOWNLOADS: number; MAX_EXPIRE_SECONDS: number } | null
  send_error: string | null
  /** The page links from this PC open, and the one used when none is set. */
  page_url: string
  default_page_url: string
  /** Why links from this PC cannot work right now. */
  pc_problem: string | null
  /** Downloads go through the public relays, which are slow (0.4 to 1 Mbit/s). */
  pc_public_relay: boolean
  can_configure: boolean
}

/** A copy or sync running on this node. */
export interface Job {
  id: string
  kind: 'copy' | 'sync' | 'backup' | 'share' | 'check'
  title: string
  /** "This computer → Laptop" */
  route: string
  by: string
  created_at: number
  status: 'queued' | 'running' | 'paused' | 'done' | 'failed' | 'cancelled'
  /** Why it waits (transfer hours). */
  note: string | null
  can_retry: boolean
  verified: number
  files_total: number
  files_done: number
  bytes_total: number
  bytes_done: number
  current: string | null
  errors: string[]
  retries: number
  started_at: number | null
  finished_at: number | null
  /** What the job works on: a sync pair, backup set, storage root or file id. */
  subject?: string | null
  /** The paired devices it sends to or fetches from. */
  devices?: string[]
}

export interface BackupSchedule {
  every_hours: number
  keep_last: number
  keep_daily: number
  keep_weekly: number
  keep_monthly: number
}

export interface Snapshot {
  id: string
  set_id: string
  taken_at: number
  files: number
  bytes: number
  new_files: number
  new_bytes: number
}

/** A folder backed up to a paired device as snapshots. */
export interface SnapshotSet extends BackupSchedule {
  id: string
  name: string
  local_root_id: string
  local_path: string
  device_id: string
  remote_root_id: string
  remote_path: string
  remote_label: string
  enabled: boolean
  created_by: string
  created_at: number
  last_run_at: number | null
  last_ok_at: number | null
  last_result: string | null
  last_error: string | null
  last_check_at: number | null
  last_check_result: string | null
  /** Contents and snapshot lists are encrypted on the device. */
  encrypted: boolean
  device_name: string
  local_label: string
  running: boolean
  snapshots: number
  latest: Snapshot | null
}

export interface SnapshotEntry {
  name: string
  path: string
  is_dir: boolean
  size: number
  modified_at: number | null
  files: number
}

export interface TransferSettings {
  /** Transfers running at the same time (1–4). */
  parallel: number
  /** KB/s for all copies, syncs and backups together; 0 for no limit. */
  limit_kbps: number
  /** "HH:MM", local time; both null for any time. */
  hours_start: string | null
  hours_end: string | null
  /** Transfers wait while this computer runs on battery. */
  pause_on_battery: boolean
  /** The computer does not go to sleep while transfers run. */
  keep_awake: boolean
}

export interface Backup {
  id: string
  device_id: string
  device_name: string
  root_id: string
  path: string
  /** "Storage / folder" on the computer. */
  label: string
  sources: string[]
  enabled: boolean
  created_by: string
  last_run_at: number | null
  last_ok_at: number | null
  last_result: string | null
  last_error: string | null
  created_at: number
}

export interface BackupStatus {
  /** Whether this device has photos to back up (phones). */
  available: boolean
  choices: { key: string; label: string }[]
  backup: Backup | null
  running: boolean
}

export interface SharedFile { name: string; size: number }

export interface UpdateRelease {
  platform: string
  version: string
  file: string
  size: number
  notes: string
  published_at: number
  /** A beta release (only devices taking betas get one). */
  beta: boolean
}

export interface UpdateStatus {
  version: string
  platform: string | null
  /** A newer version for this device, ready to install. */
  available: UpdateRelease | null
  /** `service`: this computer installs it; `app`: Android's installer; `store`: the Microsoft Store; `none`. */
  install: 'service' | 'app' | 'store' | 'none'
  install_note: string | null
  package_path: string | null
  auto_install: boolean
  from_github: boolean
  github_repo: string | null
  /** Also takes beta releases from GitHub. */
  beta: boolean
  can_configure: boolean
  checking: boolean
  downloading: string | null
  last_checked: number | null
  error: string | null
  /** Packages this device keeps and passes on to your other devices. */
  carried: UpdateRelease[]
}

/** The Android app's bridge (phones only). */
interface AndroidBridge {
  hasMediaAccess(): boolean
  requestMediaAccess(): void
  openAppSettings(): void
  /**
   * Hands the node's verified update package to Android's installer. On
   * Android 12 and later it installs without asking (HearthDrive closes while it
   * does); otherwise, or when Android wants to, Android asks.
   */
  installUpdate?(path: string): 'started' | 'permission' | 'missing'
  /**
   * The package to install by itself the next time the app goes to the
   * background (Android 12 and later), or '' for none.
   */
  installInBackground?(path: string): void
  /** Whether Android lets HearthDrive install updates without asking (Android 12 and later). */
  canUpdateQuietly?(): boolean
  /**
   * Opens Google's document scanner. The PDF lands in the share inbox as
   * `Scan <date> <time>.pdf` and the page hears `nexus-scanned`; when the
   * scanner cannot start it hears `nexus-scan-failed` with the reason.
   */
  scanDocument?(): void
  /**
   * Android's file picker for Upload: the page hears `nexus-picking` (detail:
   * how many) and then `nexus-picked` (detail: JSON `{batch, names}`, or '').
   */
  pickFiles?(): void
  /** Opens a file fetched with `fetch_for_app` in another app the person picks. */
  openFile?(path: string): 'opened' | 'none' | 'missing'
  /** Which theme the page shows, so that Android's clock and battery can be read over it. */
  setLightTheme?(light: boolean): void
  /** Android's share menu for files fetched with `fetch_for_app` (a JSON list of paths). */
  shareFiles?(pathsJson: string): 'shared' | 'missing'
  /** The page a home-screen shortcut opened the app at, once ('' for none). */
  takeLaunchRoute?(): string
  /** Whether HearthDrive may read all files on the phone ("All files access"). */
  hasAllFiles?(): boolean
  /** Asks for access to all files; the page hears `nexus-all-files` once the person is back. */
  requestAllFiles?(): void
}

/** The phone's own storage in HearthDrive (phones only). */
export interface PhoneStorage {
  /** Whether this device is a phone. */
  available: boolean
  path: string | null
  /** The storage location for it, once shown. */
  root_id: string | null
  /** Kept from paired devices. */
  private: boolean
}

export function androidBridge(): AndroidBridge | null {
  return (window as unknown as { NexusAndroid?: AndroidBridge }).NexusAndroid ?? null
}

export type SyncMode = 'two_way' | 'upload' | 'download' | 'copy'

export interface SyncPair {
  id: string
  local_root_id: string
  local_path: string
  local_label: string
  device_id: string
  device_name: string
  remote_root_id: string
  remote_path: string
  remote_label: string
  mode: SyncMode
  enabled: boolean
  created_by: string
  last_run_at: number | null
  last_ok_at: number | null
  last_result: string | null
  last_error: string | null
  created_at: number
  running: boolean
  /** Copies: days a file removed here stays on the copy. */
  keep_days: number
  /** Copies: the last read-back of the copy. */
  last_check_at: number | null
  last_check_result: string | null
  checking: boolean
  /** Copies: files removed here that the copy still keeps. */
  held_files: number
  held_bytes: number
}

/** A file removed here that a copy still keeps. */
export interface HeldFile {
  path: string
  is_dir: boolean
  size: number
  gone_at: number
}

/** What Windows reports about a physical disk. */
export interface PhysicalDisk {
  number: string
  model: string
  media: 'hdd' | 'ssd' | 'unknown'
  bus: string
  health: 'healthy' | 'warning' | 'unhealthy' | 'unknown'
  status: string
  size: number
  letters: string[]
  temperature_c: number | null
  temperature_max_c: number | null
  wear_percent: number | null
  power_on_hours: number | null
  read_errors: number | null
  write_errors: number | null
  /** Whether temperature, wear and errors could be read (needs administrator rights). */
  details: boolean
  /** HearthDrive storage locations on this disk. */
  storage: string[]
}

export interface DamagedFile {
  file_id: string
  path: string
  size: number
  found_at: number
  unreadable: boolean
  /** Where a repair would take the right content from. */
  repair_from: string[]
}

export interface RootHealth {
  id: string
  name: string
  path: string
  online: boolean
  since: number | null
  removable: boolean
  total_bytes: number | null
  available_bytes: number | null
  disk: string | null
  last_check: { checked_at: number; files: number; bytes: number; damaged: number; result: string } | null
  verifying: boolean
  damaged: DamagedFile[]
}

export interface StorageHealth {
  checked_at: number | null
  disks: PhysicalDisk[]
  disks_error: string | null
  roots: RootHealth[]
  problems: { level: 'error' | 'warning'; text: string; root_id: string | null }[]
}

interface UploadProgress { id: string; offset: number; size: number; pieces?: boolean }

export interface ActivityEntry {
  id: string
  action: string
  resource: string | null
  username: string | null
  timestamp: number
}

/** An entry of the history of all devices. */
export interface HistoryEntry extends ActivityEntry { device_id: string; device: string }
export interface HistoryDevice {
  id: string
  name: string
  /** `old`: its HearthDrive cannot be searched yet. */
  state: 'ok' | 'offline' | 'old' | 'refused'
  /** Everything; everything but sign-ins, accounts and devices; or only what this person did. */
  sees: 'all' | 'files' | 'own' | ''
}
export interface HistorySearch { q?: string; kinds?: string; device?: string; from?: number; until?: number }

export class ApiError extends Error {
  readonly status: number
  readonly code: string
  /** `code` is the kind of error, `id` the one people look up (HD-2001),
   *  which is put at the end of the message. */
  constructor(status: number, code: string, message: string, id?: string | null) {
    super(withErrorCode(message, code, id))
    this.status = status
    this.code = code
  }
}

interface Connection { baseUrl: string; token: string | null; local: boolean; dataDir?: string; shell?: 'desktop' | 'mobile' }

const TOKEN_KEY = 'nexus.session'
let conn: Connection = { baseUrl: '', token: null, local: false }
let unauthorizedHandler: (() => void) | null = null

export const isTauri = () => typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window

export type CloseAction = 'tray' | 'quit'

/** What closing the window does on a computer, or null outside the desktop app. */
export async function closeAction(): Promise<CloseAction | null> {
  if (!isTauri() || isMobile()) return null
  const { invoke } = await import('@tauri-apps/api/core')
  return invoke<CloseAction>('close_action')
}

export async function setCloseAction(action: CloseAction): Promise<void> {
  const { invoke } = await import('@tauri-apps/api/core')
  await invoke('set_close_action', { action })
}

/** Resolves the service address: from the Tauri shell, or the page origin. */
export async function initConnection(): Promise<Connection> {
  if (isTauri()) {
    const { invoke } = await import('@tauri-apps/api/core')
    const c = await invoke<{ base_url: string; token: string; data_dir: string; shell?: 'desktop' | 'mobile' }>('service_connection')
    conn = { baseUrl: c.base_url, token: c.token, local: true, dataDir: c.data_dir, shell: c.shell ?? 'desktop' }
  } else {
    let stored: string | null = null
    try { stored = localStorage.getItem(TOKEN_KEY) } catch { /* storage unavailable */ }
    const base = (import.meta.env.VITE_NEXUS_API as string | undefined) ?? window.location.origin
    conn = { baseUrl: base.replace(/\/$/, ''), token: stored, local: false }
  }
  return conn
}

export const connection = () => conn

/** The UI runs inside the phone app, which hosts its own node. */
export const isMobile = () => conn.shell === 'mobile'

/** Touch-first input: tap opens, press-and-hold selects. */
export const isTouch = () =>
  isMobile() || (typeof window !== 'undefined' && window.matchMedia?.('(pointer: coarse)').matches === true)

/** "phone" or "computer", for wording that names this device. */
export const thisDevice = () => (isMobile() ? 'phone' : 'computer')

export function setSessionToken(token: string | null) {
  if (conn.local) return
  conn.token = token
  try {
    if (token) localStorage.setItem(TOKEN_KEY, token)
    else localStorage.removeItem(TOKEN_KEY)
  } catch { /* storage unavailable */ }
}

export function onUnauthorized(handler: () => void) {
  unauthorizedHandler = handler
}

export const absoluteUrl = (path: string) => conn.baseUrl + path

/** A request that still goes out while the page is closing; its answer is not read. */
function farewell(method: string, path: string): void {
  const headers: Record<string, string> = {}
  if (conn.token) headers.Authorization = `Bearer ${conn.token}`
  try {
    void fetch(`${conn.baseUrl}/api/v1${path}`, { method, headers, keepalive: true }).catch(() => {})
  } catch { /* the page is going away anyway */ }
}

async function request<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = {}
  if (conn.token) headers.Authorization = `Bearer ${conn.token}`
  if (body !== undefined) headers['Content-Type'] = 'application/json'
  let res: Response
  try {
    res = await fetch(`${conn.baseUrl}/api/v1${path}`, {
      method,
      headers,
      body: body === undefined ? undefined : JSON.stringify(body),
    })
  } catch {
    throw new ApiError(0, 'unreachable', 'The HearthDrive service is not reachable', 'HD-7001')
  }
  if (!res.ok) {
    let code = 'error'
    let id: string | undefined
    let message = res.statusText || `Request failed (${res.status})`
    try {
      const j = await res.json()
      code = j.error?.code ?? code
      id = j.error?.id
      message = j.error?.message ?? message
    } catch { /* not JSON */ }
    if (res.status === 401 && !path.startsWith('/auth/login')) unauthorizedHandler?.()
    throw new ApiError(res.status, code, message, id)
  }
  if (res.status === 204) return undefined as T
  // 202 Accepted may or may not carry a body (a started job does).
  const text = await res.text()
  return (text ? JSON.parse(text) : undefined) as T
}

/** Like `request`, for calls that answer 202 Accepted with a body. */
async function requestJson<T>(method: string, path: string, body?: unknown): Promise<T> {
  const headers: Record<string, string> = { 'Content-Type': 'application/json' }
  if (conn.token) headers.Authorization = `Bearer ${conn.token}`
  let res: Response
  try {
    res = await fetch(`${conn.baseUrl}/api/v1${path}`, { method, headers, body: JSON.stringify(body) })
  } catch {
    throw new ApiError(0, 'unreachable', 'The HearthDrive service is not reachable', 'HD-7001')
  }
  const j = await res.json().catch(() => null)
  if (!res.ok) {
    if (res.status === 401) unauthorizedHandler?.()
    throw new ApiError(res.status, j?.error?.code ?? 'error', j?.error?.message ?? `Request failed (${res.status})`, j?.error?.id)
  }
  return j as T
}

const q = (params: Record<string, string | number | boolean | undefined | null>) => {
  const s = new URLSearchParams()
  for (const [k, v] of Object.entries(params)) if (v !== undefined && v !== null && v !== '') s.set(k, String(v))
  const str = s.toString()
  return str ? `?${str}` : ''
}

/**
 * File browsing calls. With a prefix of `/peers/{id}/proxy` the same calls go
 * to a paired device, relayed and signed by this computer's node.
 */
function createFileApi(prefix: string) {
  const r = <T,>(method: string, path: string, body?: unknown) => request<T>(method, prefix + path, body)
  return {
    prefix,
    systemInfo: () => r<SystemInfo>('GET', '/system/info'),
    roots: () => r<StorageRoot[]>('GET', '/storage/roots'),
    list: (p: { root_id: string; path?: string; sort?: string; order?: string; offset?: number; limit?: number }) =>
      r<ListResponse>('GET', `/files${q(p)}`),
    file: (id: string) => r<FileDetails>('GET', `/files/${id}`),
    link: (id: string, download = false) =>
      r<{ url: string; expires_in: number }>('POST', `/files/${id}/link${download ? '?download=1' : ''}`),
    createFolder: (root_id: string, path: string, name: string) =>
      r<FileDetails>('POST', '/files/folder', { root_id, path, name }),
    updateFile: (id: string, b: { name?: string; parent_path?: string }) => r<FileDetails>('PATCH', `/files/${id}`, b),
    deleteFile: (id: string) => r<TrashItem>('DELETE', `/files/${id}`),
    restoreFile: (id: string) => r<FileDetails>('POST', `/files/${id}/restore`),
    trash: () => r<TrashItem[]>('GET', '/trash'),
    purge: (id: string) => r<void>('DELETE', `/trash/${id}`),
    search: (query: string, filters: SearchFilters = {}) =>
      r<{ items: FoundItem[]; has_more: boolean }>(
        'GET',
        `/search${q({ q: query, limit: 200, ...filters, available: filters.available ? 1 : undefined })}`,
      ),
    duplicates: (min_size?: number, root_id?: string) => r<DuplicateGroup[]>('GET', `/files/duplicates${q({ min_size, root_id })}`),
    archive: (id: string) => r<ArchiveListing>('GET', `/files/${id}/archive`),
    extract: (id: string) => r<{ job_id: string; path: string }>('POST', `/files/${id}/extract`),
    fetchUrl: (b: { root_id: string; path: string; url: string; name?: string }) =>
      r<{ job_id: string; path: string }>('POST', '/files/fetch', b),
    recent: (limit = 10) => r<FoundItem[]>('GET', `/recent${q({ limit })}`),
    versions: (id: string) => r<FileVersion[]>('GET', `/files/${id}/versions`),
    restoreVersion: (id: string, version: string) => r<FileDetails>('POST', `/files/${id}/versions/${version}/restore`),
    deleteVersion: (id: string, version: string) => r<void>('DELETE', `/files/${id}/versions/${version}`),
    /** A download URL for an earlier version (absolute, ready to fetch). */
    versionUrl: async (id: string, version: string) => {
      const { url } = await r<{ url: string }>('POST', `/files/${id}/versions/${version}/link`)
      return absoluteUrl(prefix ? url.replace(/^\/api\/v1/, `/api/v1${prefix}`) : url)
    },
    shares: () => r<ShareLink[]>('GET', '/shares'),
    refreshShares: () => r<ShareLink[]>('POST', '/shares/refresh'),
    /** `expires_secs: 0` (links from this PC): for good. No `downloads`: no limit. */
    createShare: (b: { file_id: string; provider: 'pc' | 'send'; expires_secs?: number; downloads?: number; password?: string; review?: { download: boolean; earlier_comments: boolean } }) =>
      r<ShareLink>('POST', '/shares', b),
    deleteShare: (id: string) => r<void>('DELETE', `/shares/${id}`),
    sharedWithMe: () => r<SharedWithMe[]>('GET', '/shared-folders/mine'),
    comments: (id: string) => r<FileComment[]>('GET', `/files/${id}/comments`),
    /** With `visible_to` (of `commentAudience`), private: only offered where that call is known. */
    addComment: (id: string, body: string, at_ms?: number, visible_to?: string[]) =>
      r<FileComment>('POST', `/files/${id}/comments`, { body, at_ms, visible_to }),
    commentAudience: (id: string) => r<CommentAudience>('GET', `/files/${id}/comments/audience`),
    optimize: (id: string) => r<OptimizeState>('GET', `/files/${id}/optimize`),
    setOptimize: (id: string, height: number) => r<OptimizeState>('PUT', `/files/${id}/optimize`, { height }),
    stopOptimize: (id: string) => r<void>('DELETE', `/files/${id}/optimize`),
    deleteComment: (id: string, comment: string) => r<void>('DELETE', `/files/${id}/comments/${comment}`),
    shareServices: () => r<ShareServices>('GET', '/shares/services'),
    /** Empty restores the default; a field left out stays as it is. */
    setShareServices: (b: { send_url?: string; page_url?: string }) => r<ShareServices>('PUT', '/shares/services', b),
  }
}

export type FileApi = ReturnType<typeof createFileApi>

export const peerPrefix = (deviceId: string) => `/peers/${encodeURIComponent(deviceId)}/proxy`

const fileApis = new Map<string, FileApi>()
/** File calls for this computer (`''`) or a paired device's proxy prefix. */
export function fileApi(prefix = ''): FileApi {
  let a = fileApis.get(prefix)
  if (!a) {
    a = createFileApi(prefix)
    fileApis.set(prefix, a)
  }
  return a
}

export const api = {
  ...fileApi(''),
  health: () => request<{ status: string; version: string }>('GET', '/health'),
  setupStatus: () => request<{ needs_setup: boolean; node_name: string }>('GET', '/setup/status'),
  setup: (b: { node_name: string; username: string; password: string }) => request<Session>('POST', '/setup', b),
  login: (username: string, password: string) => request<Session | CodeNeeded | SetupNeeded>('POST', '/auth/login', { username, password }),
  loginSetup: (ticket: string) => request<{ secret: string; uri: string }>('POST', '/auth/login/setup', { ticket }),
  loginSetupFinish: (ticket: string, code: string) =>
    request<Session & { recovery_codes: string[] }>('POST', '/auth/login/setup/finish', { ticket, code }),
  signInPolicy: () => request<SignInPolicy>('GET', '/auth/policy'),
  setSignInPolicy: (b: { two_step_required: boolean; password: string; code?: string }) => request<SignInPolicy>('PUT', '/auth/policy', b),
  loginCode: (ticket: string, code: string) => request<Session>('POST', '/auth/login/code', { ticket, code }),
  passkeyStart: () => request<{ challenge: string; rp_id: string }>('POST', '/auth/passkey/start'),
  passkeySignIn: (b: PasskeyAnswer & { challenge: string }) => request<Session>('POST', '/auth/passkey', b),
  security: () => request<SecurityStatus>('GET', '/auth/security'),
  securityLog: (limit = 100) => request<ActivityEntry[]>('GET', `/auth/security/log${q({ limit })}`),
  setupTwoFactor: (password: string) => request<{ secret: string; uri: string }>('POST', '/auth/2fa/setup', { password }),
  enableTwoFactor: (code: string) => request<{ recovery_codes: string[] }>('POST', '/auth/2fa/enable', { code }),
  disableTwoFactor: (password: string, code: string) => request<void>('POST', '/auth/2fa/disable', { password, code }),
  newRecoveryCodes: (password: string, code: string) => request<{ recovery_codes: string[] }>('POST', '/auth/2fa/recovery-codes', { password, code }),
  addPasskeyStart: (password: string, code?: string) => request<PasskeyOptions>('POST', '/auth/passkeys/start', { password, code }),
  addPasskey: (b: { challenge: string; client_data: string; attestation_object: string; name: string }) => request<Passkey>('POST', '/auth/passkeys', b),
  removePasskey: (id: string) => request<void>('DELETE', `/auth/passkeys/${id}`),
  endSession: (id: string) => request<void>('DELETE', `/auth/sessions/${id}`),
  endOtherSessions: () => request<{ ended: number }>('POST', '/auth/sessions/end-others'),
  logout: () => request<void>('POST', '/auth/logout'),
  me: () => request<Me>('GET', '/auth/me'),
  history: (search: HistorySearch, after?: HistoryEntry, limit = 100) =>
    request<{ entries: HistoryEntry[]; more: boolean; devices: HistoryDevice[] }>('GET', `/history${q({ ...search, limit, after_time: after?.timestamp, after_id: after?.id })}`),
  /** A file with everything the search finds. Its address works once. */
  exportHistory: async (format: 'csv' | 'json', search: HistorySearch) => {
    const made = await request<{ url: string; filename: string; entries: number; cut: boolean; devices: HistoryDevice[] }>('POST', '/history/export', { ...search, format })
    return { ...made, url: absoluteUrl(made.url) }
  },
  activity: (limit = 20) => request<ActivityEntry[]>('GET', `/activity${q({ limit })}`),

  drives: () => request<Drive[]>('GET', '/storage/drives'),
  addRoot: (b: { path: string; name?: string; read_only?: boolean }) => request<StorageRoot>('POST', '/storage/roots', b),
  removeRoot: (id: string) => request<void>('DELETE', `/storage/roots/${id}`),
  phoneStorage: () => request<PhoneStorage>('GET', '/storage/phone'),
  setPhoneStorage: (b: { enabled?: boolean; private?: boolean }) => request<PhoneStorage>('PUT', '/storage/phone', b),
  rescanRoot: (id: string) => request<void>('POST', `/storage/roots/${id}/scan`),

  devices: () => request<Device[]>('GET', '/devices'),
  deviceActivity: () => request<DeviceActivity[]>('GET', '/devices/activity'),
  updateDevice: (id: string, b: { name?: string; role?: Role; allowed_roots?: string[]; all_roots?: boolean; blocked?: boolean; place?: Place; clear_place?: boolean }) =>
    request<void>('PATCH', `/devices/${id}`, b),

  users: () => request<Person[]>('GET', '/users'),
  sharedFolders: () => request<SharedFolder[]>('GET', '/shared-folders'),
  shareFolder: (b: { root_id: string; path: string; name?: string; members: { member: string; access: FolderAccess }[] }) =>
    request<SharedFolder>('POST', '/shared-folders', b),
  updateSharedFolder: (id: string, b: { name?: string; members?: { member: string; access: FolderAccess }[] }) =>
    request<SharedFolder>('PATCH', `/shared-folders/${id}`, b),
  unshareFolder: (id: string) => request<void>('DELETE', `/shared-folders/${id}`),
  groups: () => request<PeopleGroup[]>('GET', '/groups'),
  createGroup: (b: { name: string; members: string[] }) => request<PeopleGroup>('POST', '/groups', b),
  updateGroup: (id: string, b: { name?: string; members?: string[] }) => request<PeopleGroup>('PATCH', `/groups/${id}`, b),
  removeGroup: (id: string) => request<void>('DELETE', `/groups/${id}`),
  createUser: (b: { username: string; password: string; role: Role }) => request<User>('POST', '/users', b),
  updateUser: (id: string, b: { role?: Role; password?: string; allowed_roots?: string[]; all_roots?: boolean; locked?: boolean; two_factor?: false }) =>
    request<User>('PATCH', `/users/${id}`, b),
  removeUser: (id: string) => request<void>('DELETE', `/users/${id}`),

  /** Starts copying files and folders between devices ('' or undefined = this
   *  device). Resolves at once; the copy runs in the background (see `jobs`). */
  copyItems: (b: { from_device?: string; file_ids: string[]; to_device?: string; root_id: string; path: string; remove_originals?: boolean }) =>
    requestJson<Job>('POST', '/transfers/copy', b),
  jobs: () => request<Job[]>('GET', '/transfers'),
  cancelJob: (id: string) => request<void>('POST', `/transfers/${id}/cancel`),
  clearJobs: () => request<void>('POST', '/transfers/clear'),
  pauseJob: (id: string) => request<void>('POST', `/transfers/${id}/pause`),
  resumeJob: (id: string) => request<void>('POST', `/transfers/${id}/resume`),
  runJobNext: (id: string) => request<void>('POST', `/transfers/${id}/first`),
  retryJob: (id: string) => request<Job>('POST', `/transfers/${id}/retry`),
  transferSettings: () => request<TransferSettings & { can_configure: boolean }>('GET', '/transfers/settings'),
  setTransferSettings: (s: TransferSettings) => request<TransferSettings & { can_configure: boolean }>('PUT', '/transfers/settings', s),

  backup: () => request<BackupStatus>('GET', '/backup'),
  setBackup: (b: { device_id: string; root_id: string; path: string; sources: string[]; enabled?: boolean }) =>
    request<BackupStatus>('PUT', '/backup', b),
  updateBackup: (b: { enabled: boolean }) => request<BackupStatus>('PATCH', '/backup', b),
  removeBackup: () => request<void>('DELETE', '/backup'),
  runBackup: () => request<void>('POST', '/backup/run'),

  sharedFiles: () => request<SharedFile[]>('GET', '/shared'),
  /** Sends shared files, or with `batch` files picked for Upload (Android), in the background. */
  sendShared: (b: { names: string[]; device_id: string; root_id: string; path: string; batch?: string }) =>
    requestJson<{ id: string }>('POST', '/shared/send', b),
  discardShared: (names: string[] = []) => request<void>('POST', '/shared/discard', { names }),

  snapshotSets: () => request<SnapshotSet[]>('GET', '/snapshots'),
  createSnapshotSet: (b: { local_root_id: string; local_path: string; device_id: string; remote_root_id: string; remote_path: string; schedule: BackupSchedule; encrypt: boolean }) =>
    request<SnapshotSet & { recovery_key: string | null }>('POST', '/snapshots', b),
  openSnapshotSet: (b: { device_id: string; remote_root_id: string; remote_path: string; recovery_key: string; local_root_id: string; local_path: string }) =>
    request<SnapshotSet>('POST', '/snapshots/open', b),
  snapshotRecoveryKey: (id: string, password: string, code?: string) =>
    request<{ recovery_key: string }>('POST', `/snapshots/${id}/recovery-key`, { password, code }),
  updateSnapshotSet: (id: string, b: { enabled?: boolean; schedule?: BackupSchedule }) => request<SnapshotSet>('PATCH', `/snapshots/${id}`, b),
  removeSnapshotSet: (id: string) => request<void>('DELETE', `/snapshots/${id}`),
  runSnapshotSet: (id: string) => request<void>('POST', `/snapshots/${id}/run`),
  checkSnapshotSet: (id: string) => request<void>('POST', `/snapshots/${id}/check`),
  snapshotHistory: (id: string) => request<Snapshot[]>('GET', `/snapshots/${id}/history`),
  snapshotFiles: (id: string, snap: string, path: string) =>
    request<SnapshotEntry[]>('GET', `/snapshots/${id}/${snap}/files?path=${encodeURIComponent(path)}`),
  restoreSnapshot: (id: string, snap: string, b: { paths: string[]; to: 'beside' | 'original' }) =>
    request<{ job_id: string; folder: string }>('POST', `/snapshots/${id}/${snap}/restore`, b),
  syncPairs: () => request<SyncPair[]>('GET', '/sync'),
  createSync: (b: {
    local_root_id: string
    local_path: string
    device_id: string
    remote_root_id: string
    remote_path: string
    mode: SyncMode
    keep_days?: number
  }) => request<SyncPair>('POST', '/sync', b),
  updateSync: (id: string, b: { enabled?: boolean; mode?: SyncMode; keep_days?: number }) => request<SyncPair>('PATCH', `/sync/${id}`, b),
  checkCopy: (id: string) => request<void>('POST', `/sync/${id}/check`),
  heldFiles: (id: string) => request<HeldFile[]>('GET', `/sync/${id}/held`),
  bringBack: (id: string, paths: string[]) => request<{ job_id: string }>('POST', `/sync/${id}/held/restore`, { paths }),
  /** Drive health here, or on a paired device with its proxy prefix. */
  storageHealth: (prefix = '') => request<StorageHealth>('GET', `${prefix}/storage/health`),
  refreshHealth: () => request<StorageHealth>('POST', '/storage/health/refresh'),
  verifyRoot: (id: string) => request<void>('POST', `/storage/roots/${id}/verify`),
  repairDamaged: (fileId: string) => request<{ job_id: string }>('POST', `/storage/health/damaged/${fileId}/repair`),
  acceptDamaged: (fileId: string) => request<void>('POST', `/storage/health/damaged/${fileId}/accept`),
  removeSync: (id: string) => request<void>('DELETE', `/sync/${id}`),
  runSync: (id: string) => request<void>('POST', `/sync/${id}/run`),

  updates: () => request<UpdateStatus>('GET', '/updates'),
  checkUpdates: () => request<UpdateStatus>('POST', '/updates/check'),
  setAutoUpdate: (auto_install: boolean) => request<UpdateStatus>('PUT', '/updates/settings', { auto_install }),
  setGithubUpdates: (from_github: boolean) => request<UpdateStatus>('PUT', '/updates/settings', { from_github }),
  setBetaUpdates: (beta: boolean) => request<UpdateStatus>('PUT', '/updates/settings', { beta }),
  installUpdate: () => request<UpdateRelease>('POST', '/updates/install'),
  introductions: () => request<{ enabled: boolean }>('GET', '/devices/introductions'),
  setIntroductions: (enabled: boolean) => request<{ enabled: boolean }>('PUT', '/devices/introductions', { enabled }),
  autostart: () => request<{ supported: boolean; enabled: boolean }>('GET', '/system/autostart'),
  virtualDrive: () => request<VirtualDriveStatus>('GET', '/vdrive'),
  setVirtualDrive: (b: { enabled: boolean; path?: string }) => request<VirtualDriveStatus>('PUT', '/vdrive', b),
  setVirtualDriveCache: (b: VirtualDriveCache) => request<VirtualDriveStatus>('PUT', '/vdrive/cache', b),
  setAutostart: (enabled: boolean) => request<{ supported: boolean; enabled: boolean }>('PUT', '/system/autostart', { enabled }),
  removeDevice: (id: string) => request<void>('DELETE', `/devices/${id}`),
  createInvite: () => request<Invite>('POST', '/devices/pair'),
  cancelInvite: (sessionId: string) => request<void>('DELETE', `/devices/pair/${sessionId}`),
  pairingRequests: () => request<PairingRequest[]>('GET', '/devices/pair/requests'),
  approvePairing: (id: string, role?: Role) =>
    request<{ device_id: string }>('POST', `/devices/pair/requests/${id}/approve`, { role }),
  rejectPairing: (id: string) => request<void>('POST', `/devices/pair/requests/${id}/reject`),
  join: (link: string) => request<JoinState>('POST', '/pairing/join', { link }),
  nearbyDevices: () => request<NearbyDevice[]>('GET', '/devices/nearby'),
  /** Commands that can be run on a device ('' for this computer). */
  deviceCommands: (deviceId: string) =>
    request<{ name: string; label: string; description: string }[]>('GET', `${deviceId ? peerPrefix(deviceId) : ''}/commands`),
  runCommand: (deviceId: string, name: string) =>
    request<{ message: string }>('POST', `${deviceId ? peerPrefix(deviceId) : ''}/commands/${encodeURIComponent(name)}`),
  wakeDevice: (id: string) => request<{ sent: number; relayed_by: string[] }>('POST', `/devices/${id}/wake`),
  joinStatus: (id: string) => request<JoinState>('GET', `/pairing/join/${id}`),

  network: () => request<NetworkInfo>('GET', '/network'),
  refreshNetwork: () => request<NetworkInfo>('POST', '/network/refresh'),
  setRemoteAccess: (remote_enabled: boolean) => request<NetworkInfo>('PUT', '/network', { remote_enabled }),
}

/**
 * Signed URL for previews and streaming (no auth header needed). For a paired
 * device the ticket is issued by that device and fetched through the proxy.
 */
export async function contentUrl(id: string, download = false, prefix = '') {
  const { url } = await fileApi(prefix).link(id, download)
  return absoluteUrl(prefix ? url.replace(/^\/api\/v1/, `/api/v1${prefix}`) : url)
}

/** Files larger than this are sent in pieces that survive a dropped connection. */
const CHUNK = 8 * 1024 * 1024
const RESUME_KEY = 'nexus.uploads'

/** Unfinished uploads by file, so choosing the same file again continues it. */
function resumable(key: string, id?: string | null): string | undefined {
  try {
    const all = JSON.parse(localStorage.getItem(RESUME_KEY) ?? '{}') as Record<string, string>
    if (id === undefined) return all[key]
    if (id === null) delete all[key]
    else all[key] = id
    localStorage.setItem(RESUME_KEY, JSON.stringify(all))
  } catch { /* storage unavailable: uploads still work, they just restart */ }
  return undefined
}

/** Worth another try: the connection dropped or the service is busy. */
const retryable = (e: unknown) =>
  e instanceof ApiError && (e.status === 0 || e.status === 408 || e.status === 409 || e.status === 429 || e.status === 502 || e.status === 503 || e.status === 504)

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms))

/** A connection this fast gets several pieces of a large file at once: a
 *  piece on its way is lost when a slow one drops. */
const FAST_PIECE_MS = 2000
/** Pieces on their way at once, over all files: browsers open six
 *  connections to one address, and the rest of the app needs some. */
const PIECES = 3
let piecesFree = PIECES
const piecesWaiting: (() => void)[] = []
async function oneOfThePieces<T>(send: () => Promise<T>): Promise<T> {
  if (piecesFree > 0) piecesFree--
  else await new Promise<void>((r) => piecesWaiting.push(r))
  try {
    return await send()
  } finally {
    const next = piecesWaiting.shift()
    if (next) next()
    else piecesFree++
  }
}

/** PUTs one piece, reporting progress within it. */
function putPiece(url: string, blob: Blob, onProgress: (loaded: number) => void, live: Set<XMLHttpRequest>) {
  return new Promise<UploadProgress>((resolve, reject) => {
    const xhr = new XMLHttpRequest()
    live.add(xhr)
    xhr.onloadend = () => live.delete(xhr)
    xhr.open('PUT', url)
    if (conn.token) xhr.setRequestHeader('Authorization', `Bearer ${conn.token}`)
    xhr.setRequestHeader('Content-Type', 'application/octet-stream')
    xhr.upload.onprogress = (e) => onProgress(e.loaded)
    xhr.onload = () => {
      let body: any = null
      try { body = JSON.parse(xhr.responseText) } catch { /* empty */ }
      if (xhr.status >= 200 && xhr.status < 300) resolve(body)
      else reject(new ApiError(xhr.status, body?.error?.code ?? 'error', body?.error?.message ?? `Upload failed (${xhr.status})`, body?.error?.id))
    }
    xhr.onerror = () => reject(new ApiError(0, 'unreachable', 'Connection lost during upload', 'HD-4003'))
    xhr.onabort = () => reject(new ApiError(0, 'cancelled', 'Cancelled'))
    xhr.send(blob)
  })
}

/**
 * Uploads a file, reporting progress. Large files go in pieces: when the
 * connection drops the upload asks how much arrived and continues from
 * there, and retrying (even after closing the app) picks up where it stopped.
 */
export function uploadFile(
  rootId: string,
  path: string,
  file: File,
  onProgress: (loaded: number) => void,
  prefix = '',
): { promise: Promise<FileDetails>; abort: () => void } {
  if (file.size <= CHUNK) return uploadWhole(rootId, path, file, onProgress, prefix)
  let aborted = false
  const live = new Set<XMLHttpRequest>()
  let uploadId: string | undefined
  const key = [prefix, rootId, path, file.name, file.size, file.lastModified].join('|')
  const base = `${prefix}/files/uploads`
  const cancelled = () => new ApiError(0, 'cancelled', 'Cancelled')

  /** How much the server has, trying again while it cannot be reached. */
  const offsetOf = async (id: string) => {
    for (let attempt = 1; ; attempt++) {
      try {
        return (await request<UploadProgress>('GET', `${base}/${id}`)).offset
      } catch (e) {
        if (aborted) throw cancelled()
        if (!retryable(e) || attempt > 8) throw e
        await sleep(Math.min(30_000, 1000 * 2 ** attempt))
      }
    }
  }

  /** Sends everything from `from` on, several pieces at a time. */
  const sendRest = async (id: string, from: number) => {
    let next = from
    let failed = false
    const loaded = new Map<number, number>()
    const worker = async () => {
      while (next < file.size && !failed && !aborted) {
        const start = next
        const end = (next = Math.min(file.size, start + CHUNK))
        await oneOfThePieces(async () => {
          if (failed || aborted) return
          const progress = (n: number) => {
            loaded.set(start, n)
            onProgress(from + [...loaded.values()].reduce((a, b) => a + b, 0))
          }
          await putPiece(`${conn.baseUrl}/api/v1${base}/${id}?offset=${start}&piece=1`, file.slice(start, end), progress, live)
          progress(end - start)
        })
      }
    }
    try {
      await Promise.all(Array.from({ length: PIECES }, worker))
    } catch (e) {
      failed = true
      live.forEach((x) => x.abort())
      throw e
    }
  }

  const promise = (async () => {
    let id = resumable(key)
    let offset = 0
    if (id) {
      try { offset = await offsetOf(id) } catch { id = undefined }
    }
    if (!id) {
      const created = await request<UploadProgress>('POST', base, {
        root_id: rootId, path, name: file.name, size: file.size, modified_at: file.lastModified || undefined,
      })
      id = created.id
      offset = 0
      resumable(key, id)
    }
    uploadId = id
    onProgress(offset)
    let failures = 0
    let several = false
    while (offset < file.size) {
      if (aborted) throw cancelled()
      const start = offset
      const end = Math.min(file.size, start + CHUNK)
      try {
        if (several) {
          await sendRest(id, start)
          offset = file.size
        } else {
          const began = performance.now()
          const r = await putPiece(`${conn.baseUrl}/api/v1${base}/${id}?offset=${start}`, file.slice(start, end), (n) => onProgress(start + n), live)
          offset = r.offset
          several = !!r.pieces && end - start === CHUNK && performance.now() - began < FAST_PIECE_MS
        }
        failures = 0
      } catch (e) {
        several = false
        if (aborted || (e as ApiError).code === 'cancelled') throw cancelled()
        if (!retryable(e) || ++failures > 8) throw e
        await sleep(Math.min(30_000, 1000 * 2 ** failures))
        offset = await offsetOf(id)
      }
      onProgress(offset)
    }
    const done = await request<FileDetails>('POST', `${base}/${id}/complete`)
    resumable(key, null)
    return done
  })()
  return {
    promise,
    abort: () => {
      aborted = true
      live.forEach((x) => x.abort())
      // Cancelled on purpose: free the space the partial upload holds.
      if (uploadId) {
        resumable(key, null)
        void request<void>('DELETE', `${base}/${uploadId}`).catch(() => {})
      }
    },
  }
}

/** Files up to this size go many to a request ... */
export const SMALL_FILE = 1024 * 1024
/** ... of at most this size and number. */
export const BUNDLE_SIZE = 2 * 1024 * 1024
export const BUNDLE_FILES = 100
/** Where bundles are not known (an older version), by proxy prefix. */
const noBundles = new Set<string>()
export const takesBundles = (prefix: string) => !noBundles.has(prefix)

/**
 * Uploads small files to one folder in one request: one after the other,
 * each would wait for an answer first. Resolves with what went wrong with
 * each file, or `undefined`; with `null` if the device does not know how.
 * `again`: some may have arrived with a request that was cut off.
 */
export function uploadBundle(
  rootId: string,
  path: string,
  files: File[],
  prefix: string,
  again: boolean,
  onProgress: (loaded: number) => void,
): { promise: Promise<(ApiError | undefined)[] | null>; abort: () => void } {
  const xhr = new XMLHttpRequest()
  const parts: BlobPart[] = []
  let heads = 0
  for (const file of files) {
    const head = new TextEncoder().encode(JSON.stringify({
      root_id: rootId, path, name: file.name, size: file.size, modified_at: file.lastModified || undefined, again,
    }))
    const length = new DataView(new ArrayBuffer(4))
    length.setUint32(0, head.length, true)
    parts.push(length, head, file)
    heads += 4 + head.length
  }
  const promise = new Promise<(ApiError | undefined)[] | null>((resolve, reject) => {
    xhr.open('POST', `${conn.baseUrl}/api/v1${prefix}/files/bundle`)
    if (conn.token) xhr.setRequestHeader('Authorization', `Bearer ${conn.token}`)
    xhr.setRequestHeader('Content-Type', 'application/octet-stream')
    xhr.upload.onprogress = (e) => onProgress(Math.max(0, e.loaded - heads))
    xhr.onload = () => {
      let body: any = null
      try { body = JSON.parse(xhr.responseText) } catch { /* empty */ }
      const error = (e: any, status: number) =>
        new ApiError(status, e?.code ?? 'error', e?.message ?? `Upload failed (${status})`, e?.id)
      if (xhr.status === 405 || (xhr.status === 404 && body?.error?.code === 'unknown_route')) {
        noBundles.add(prefix)
        resolve(null)
      } else if (xhr.status >= 200 && xhr.status < 300 && Array.isArray(body) && body.length === files.length) {
        resolve(body.map((r) => (r?.file ? undefined : error(r?.error, 500))))
      } else reject(error(body?.error, xhr.status))
    }
    xhr.onerror = () => reject(new ApiError(0, 'unreachable', 'Connection lost during upload', 'HD-4003'))
    xhr.onabort = () => reject(new ApiError(0, 'cancelled', 'Cancelled'))
    xhr.send(new Blob(parts))
  })
  return { promise, abort: () => xhr.abort() }
}

/** Uploads a small file in one request. */
function uploadWhole(
  rootId: string,
  path: string,
  file: File,
  onProgress: (loaded: number) => void,
  prefix: string,
): { promise: Promise<FileDetails>; abort: () => void } {
  const xhr = new XMLHttpRequest()
  const promise = new Promise<FileDetails>((resolve, reject) => {
    xhr.open('POST', `${conn.baseUrl}/api/v1${prefix}/files/upload${q({ root_id: rootId, path, name: file.name })}`)
    if (conn.token) xhr.setRequestHeader('Authorization', `Bearer ${conn.token}`)
    xhr.setRequestHeader('Content-Type', 'application/octet-stream')
    xhr.upload.onprogress = (e) => onProgress(e.loaded)
    xhr.onload = () => {
      let body: any = null
      try { body = JSON.parse(xhr.responseText) } catch { /* empty */ }
      if (xhr.status >= 200 && xhr.status < 300) resolve(body)
      else reject(new ApiError(xhr.status, body?.error?.code ?? 'error', body?.error?.message ?? `Upload failed (${xhr.status})`, body?.error?.id))
    }
    xhr.onerror = () => reject(new ApiError(0, 'unreachable', 'Connection lost during upload', 'HD-4003'))
    xhr.onabort = () => reject(new ApiError(0, 'cancelled', 'Cancelled'))
    xhr.send(file)
  })
  return { promise, abort: () => xhr.abort() }
}

/* ---------- Automation rules and storage suggestions ---------- */

export interface RuleConditions {
  subfolders?: boolean
  kinds?: string[]
  extensions?: string[]
  name_contains?: string | null
  text_contains?: string | null
  tag?: string | null
  older_than_days?: number | null
  larger_than_mb?: number | null
  smaller_than_mb?: number | null
}

export type RuleAction =
  | { type: 'tag'; tags: string[] }
  | { type: 'move'; folder: string }
  | { type: 'copy'; device_id?: string | null; root_id: string; folder: string }
  | { type: 'trash' }

export type RuleTrigger = 'added' | 'hourly' | 'daily'

/** A rule as it is written: what the editor sends. */
export interface RuleDraft {
  name: string
  enabled?: boolean
  trigger: RuleTrigger
  root_id: string
  path: string
  when: RuleConditions
  then: RuleAction
}

export interface Rule {
  id: string
  name: string
  enabled: boolean
  trigger: RuleTrigger
  root_id: string
  path: string
  created_by: string
  created_at: number
  last_run: number | null
  last_result: string | null
  files_done: number
  when: RuleConditions | null
  then: RuleAction | null
  root_name: string | null
}

export interface RulePreviewItem { file: FileEntry; target: string | null }
export interface RuleRunReport { matched: number; done: number; failed: number; errors: string[]; job_id: string | null }

export interface StorageRoom {
  device_id: string
  device_name: string
  root_id: string | null
  root_name: string | null
  available_bytes: number | null
}

export interface StorageSuggestion {
  id: string
  kind: 'full' | 'duplicates' | 'sort'
  title: string
  detail: string
  root_id: string
  bytes: number
  files: FileEntry[]
  rule: RuleDraft | null
  room_on: StorageRoom[]
}

export const rulesApi = {
  list: () => request<Rule[]>('GET', '/rules'),
  create: (r: RuleDraft) => request<Rule>('POST', '/rules', r),
  update: (id: string, r: RuleDraft) => request<Rule>('PUT', `/rules/${id}`, r),
  remove: (id: string) => request<void>('DELETE', `/rules/${id}`),
  run: (id: string) => request<RuleRunReport>('POST', `/rules/${id}/run`),
  preview: (id: string) => request<RulePreviewItem[]>('GET', `/rules/${id}/preview`),
  previewDraft: (r: RuleDraft) => request<RulePreviewItem[]>('POST', '/rules/preview', r),
  suggestions: () => request<StorageSuggestion[]>('GET', '/storage/suggestions'),
}

/* ---------- Tokens for programs, WebDAV and S3 ---------- */

export interface ProgramSettings { enabled: boolean; port: number; lan: boolean }
export interface ProgramStatus { running: boolean; error: string | null; addresses: string[] }
export interface ApiToken {
  id: string
  user_id: string
  username: string | null
  name: string
  read_only: boolean
  created_at: number
  last_used: number | null
  expires_at: number | null
}
export interface CreatedToken extends ApiToken { secret_token: string; access_key: string; secret_key: string }

export const programsApi = {
  get: () => request<{ settings: ProgramSettings; status: ProgramStatus }>('GET', '/programs'),
  set: (s: ProgramSettings) => request<{ settings: ProgramSettings; status: ProgramStatus }>('PUT', '/programs', s),
  tokens: () => request<ApiToken[]>('GET', '/tokens'),
  createToken: (b: { name: string; read_only: boolean; expires_days?: number }) => request<CreatedToken>('POST', '/tokens', b),
  removeToken: (id: string) => request<void>('DELETE', `/tokens/${encodeURIComponent(id)}`),
}

/* ---------- Encrypted folders and plugins ---------- */

export interface EncryptionState { encrypted: boolean; locked_files: number; open_files: number }
export interface PluginCommand {
  plugin: string
  plugin_name: string
  /** From the plugin store (runs inside HearthDrive) rather than the plugins folder. */
  store?: boolean
  id: string
  label: string
  description: string
  for: 'file' | 'folder' | 'none'
  extensions: string[]
  program?: string
  args?: string[]
}
export interface PluginInfo {
  id: string
  folder: string
  enabled: boolean
  changed: boolean
  error: string | null
  manifest: { name: string; description: string; version: string; commands: Omit<PluginCommand, 'plugin' | 'plugin_name'>[] } | null
}
export interface PluginRun { exit_code: number | null; output: string; took_ms: number; timed_out: boolean }
export type PluginAccess = 'read' | 'add' | 'rename'
export type PluginSetting = { key: string; label: string; help: string } & (
  | { type: 'number'; min: number; max: number; default: number; unit: string }
  | { type: 'choice'; options: { value: string; label: string }[]; default: string }
  | { type: 'toggle'; default: boolean }
)
export type PluginSettingValue = string | number | boolean
/** A plugin in the store, and how it is installed on this computer. */
export interface StorePlugin {
  id: string
  name: string
  summary: string
  description: string
  category: string
  version: string
  needs: PluginAccess[]
  needs_text: string[]
  commands: { id: string; label: string; description: string; for: 'file' | 'folder'; extensions: string[] }[]
  settings: PluginSetting[]
  installed: null | {
    enabled: boolean
    /** An update made it need more than it was given: off until allowed again. */
    needs_more: boolean
    roots: string[] | null
    settings: Record<string, PluginSettingValue>
    installed_at: number
  }
}

export const toolsApi = {
  encryption: (id: string) => request<EncryptionState>('GET', `/files/${id}/encryption`),
  lockFolder: (id: string, password: string) => request<Job>('POST', `/files/${id}/encryption/lock`, { password }),
  unlockFolder: (id: string, password: string) => request<Job>('POST', `/files/${id}/encryption/unlock`, { password }),
  plugins: () => request<{ folder: string; plugins: PluginInfo[]; store: StorePlugin[] }>('GET', '/plugins'),
  installPlugin: (id: string, roots: string[] | null) => request<StorePlugin>('POST', `/plugins/store/${encodeURIComponent(id)}`, { roots }),
  changePlugin: (id: string, change: { enabled?: boolean; roots?: string[] | null; settings?: Record<string, PluginSettingValue> }) =>
    request<StorePlugin>('PATCH', `/plugins/store/${encodeURIComponent(id)}`, change),
  removePlugin: (id: string) => request<StorePlugin>('DELETE', `/plugins/store/${encodeURIComponent(id)}`),
  setPlugin: (id: string, enabled: boolean) => request<PluginInfo>('PUT', `/plugins/${encodeURIComponent(id)}`, { enabled }),
  pluginCommands: (file_id?: string) => request<PluginCommand[]>('GET', `/plugins/commands${file_id ? `?file_id=${encodeURIComponent(file_id)}` : ''}`),
  runPlugin: (c: Pick<PluginCommand, 'plugin' | 'id' | 'store'>, file_id?: string) =>
    request<PluginRun>('POST', `/plugins/${c.store ? 'store/' : ''}${encodeURIComponent(c.plugin)}/commands/${encodeURIComponent(c.id)}`, { file_id }),
}

/* ---------- Upload links (file requests) ---------- */

export interface UploadLink {
  id: string
  root_id: string
  root_name: string
  path: string
  title: string
  message: string
  user_id: string
  created_by: string
  created_at: number
  expires_at: number | null
  max_bytes: number
  received_bytes: number
  received_files: number
  last_used_at: number | null
  /** The page's path on the address for programs. */
  link_path: string
  /** The link at each address that can open it, local network first; empty while that address is off. */
  urls: string[]
  reachable_from_network: boolean
  /** Expired or full. */
  expired: boolean
}

export const uploadLinksApi = {
  list: () => request<UploadLink[]>('GET', '/upload-links'),
  create: (b: { root_id: string; path: string; title?: string; message?: string; expires_days?: number; max_mb?: number }) =>
    request<UploadLink>('POST', '/upload-links', b),
  remove: (id: string) => request<void>('DELETE', `/upload-links/${encodeURIComponent(id)}`),
}

// ---------------------------------------------------------------------------
// Terminal

export interface TerminalChunk {
  seq: number
  /** `in` is what was typed, `info` comes from HearthDrive. */
  kind: 'out' | 'err' | 'in' | 'info'
  text: string
}

export interface TerminalSession {
  id: string
  shell: string
  cwd: string
  busy: boolean
  closed: string | null
  /** Pass as `after` to read only what comes next. */
  next: number
  chunks: TerminalChunk[]
}

/** A shell on a device ('' for this one). */
export const terminalApi = (deviceId: string) => {
  const p = deviceId ? peerPrefix(deviceId) : ''
  return {
    info: () => request<TerminalInfo>('GET', `${p}/terminal`),
    open: (cwd?: string) => request<TerminalSession>('POST', `${p}/terminal/sessions`, { cwd }),
    /** Waits a few seconds on the device for new output. */
    read: (id: string, after: number) => request<TerminalSession>('GET', `${p}/terminal/sessions/${encodeURIComponent(id)}?after=${after}`),
    input: (id: string, text: string) => request<void>('POST', `${p}/terminal/sessions/${encodeURIComponent(id)}/input`, { text }),
    stop: (id: string) => request<void>('POST', `${p}/terminal/sessions/${encodeURIComponent(id)}/stop`),
    close: (id: string) => request<void>('DELETE', `${p}/terminal/sessions/${encodeURIComponent(id)}`),
    /** Closes it while the window or tab is closing. */
    closeOnExit: (id: string) => farewell('DELETE', `${p}/terminal/sessions/${encodeURIComponent(id)}`),
  }
}

export interface TerminalInfo {
  enabled: boolean
  shell: string
  can_configure: boolean
  /** The Termux (SSH) shell, for whoever can change it. */
  ssh: { on: boolean; port: number; user: string; public_key: string; trusted: boolean } | null
}

/** Whether paired devices may open a terminal on this device. */
export const setTerminalEnabled = (enabled: boolean) => request<void>('PUT', '/terminal/settings', { enabled })

/** Termux instead of the built-in shell, and how to reach it. */
export const setTerminalShell = (ssh: { on?: boolean; port?: number; user?: string; forget_host?: boolean }) =>
  request<void>('PUT', '/terminal/settings', { ssh })

/** Connects to Termux with the saved settings. */
export const testTerminalShell = () => request<{ message: string }>('POST', '/terminal/settings/test')
