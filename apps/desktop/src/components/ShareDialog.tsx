import { useEffect, useState } from 'react'
import { Check, Copy, Download, Lock, MessageSquare, Monitor, ShieldCheck, Share2 } from 'lucide-react'
import { fileApi, type FileEntry, type ShareLink } from '../services/api'
import { useResource } from '../hooks/useResource'
import { markUsed } from '../stores/menu'
import { navigate } from '../hooks/useRoute'
import { formatBytes, previewKind } from '../lib/format'
import { copyText } from './Pairing'
import { Button, ErrorNote, Field, Input, Modal, ProgressBar, Spinner, cx } from './ui'

const SEND_EXPIRY: [number, string][] = [
  [300, '5 minutes'],
  [3600, '1 hour'],
  [86400, '1 day'],
  [3 * 86400, '3 days'],
  [7 * 86400, '7 days'],
]
/** Links from this PC can last longer, or for good (0). */
const PC_EXPIRY: [number, string][] = [
  [3600, '1 hour'],
  [86400, '1 day'],
  [7 * 86400, '7 days'],
  [30 * 86400, '30 days'],
  [0, 'Until I take it down'],
]
const DOWNLOADS = [1, 2, 3, 5, 10, 20, 50, 100]
/** `expires_at` of a link that never expires. */
const NEVER = 253_402_300_799_000

export function expiryLabel(secs: number) {
  return [...SEND_EXPIRY, ...PC_EXPIRY].find(([s]) => s === secs)?.[1] ?? `${Math.round(secs / 3600)} hours`
}

export function neverExpires(link: ShareLink) {
  return link.expires_at >= NEVER
}

const select = 'h-8 w-full rounded-md border border-line bg-bg px-2 text-fg outline-none focus:border-accent'

/** Hands a link to the phone's share sheet, or copies it. */
export async function passOn(link: ShareLink) {
  if (!link.url) return
  if (typeof navigator.share === 'function' && /Android|iPhone|iPad/i.test(navigator.userAgent)) {
    try {
      await navigator.share({ title: link.name, url: link.url })
      return
    } catch (e) {
      if ((e as Error).name === 'AbortError') return
    }
  }
  await copyText(link.url, 'Link copied')
}

type Provider = 'pc' | 'send'

/**
 * Makes a link anyone can download a file or folder with, or watch or view
 * a file and comment on it. From this PC
 * (the default), the computer sends it itself while someone downloads, and
 * nothing is uploaded. Send uploads a copy, encrypted first, for when the
 * computer will be off.
 */
export function ShareDialog({ file, prefix, onClose }: { file: FileEntry; prefix: string; onClose: () => void }) {
  const fapi = fileApi(prefix)
  const services = useResource(() => fapi.shareServices(), [prefix])
  const [provider, setProvider] = useState<Provider>('pc')
  const [expires, setExpires] = useState(7 * 86400)
  const [downloads, setDownloads] = useState<number | null>(null)
  const [password, setPassword] = useState('')
  /** For watching or viewing and commenting, rather than downloading. */
  const [review, setReview] = useState(false)
  const [original, setOriginal] = useState(false)
  const [earlier, setEarlier] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [link, setLink] = useState<ShareLink | null>(null)

  const limits = services.data?.send
  const sendDown = !!services.data && !limits
  const pcProblem = services.data?.pc_problem ?? null
  // Older computers (before links from this PC) answer without it.
  const pcOffered = !!services.data && 'page_url' in services.data
  const pcDown = !!services.data && (!pcOffered || !!pcProblem)
  // Folders have nothing to view, and older computers would make an
  // ordinary download link of it.
  const canReview = !!services.data?.review && !file.is_dir && !pcProblem
  const expiryChoices =
    provider === 'pc' ? PC_EXPIRY : SEND_EXPIRY.filter(([s]) => !limits || s <= limits.MAX_EXPIRE_SECONDS)
  const downloadChoices = DOWNLOADS.filter((n) => provider === 'pc' || !limits || n <= limits.MAX_DOWNLOADS)

  useEffect(() => {
    if (pcDown && !sendDown) setProvider('send')
  }, [pcDown, sendDown])
  // Each kind of link starts from its own sensible limits.
  useEffect(() => {
    if (provider === 'pc') {
      setExpires(7 * 86400)
      setDownloads(null)
    } else {
      const choices = SEND_EXPIRY.filter(([s]) => !limits || s <= limits.MAX_EXPIRE_SECONDS)
      setExpires(choices.some(([s]) => s === 86400) ? 86400 : (choices[choices.length - 1]?.[0] ?? 86400))
      setDownloads(1)
    }
  }, [provider, limits?.MAX_EXPIRE_SECONDS])

  // Follow the packing or upload until the link works.
  const uploading = link?.status === 'uploading'
  useEffect(() => {
    if (!uploading || !link) return
    const t = setInterval(() => {
      fapi.shares()
        .then((all) => {
          const now = all.find((s) => s.id === link.id)
          if (now) setLink(now)
        })
        .catch(() => {})
    }, 1000)
    return () => clearInterval(t)
  }, [uploading, link?.id])

  const tooBig = provider === 'send' && !file.is_dir && !!limits && file.size > limits.MAX_FILE_SIZE

  const create = async () => {
    setBusy(true)
    setError('')
    try {
      const made = await fapi.createShare({
        file_id: file.id,
        provider,
        expires_secs: expires,
        ...(review ? { review: { download: original, earlier_comments: earlier } } : downloads != null ? { downloads } : {}),
        password: password || undefined,
      })
      setLink(made)
      markUsed('shares')
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  const kind = previewKind(file)
  const name = file.is_dir ? `${file.filename}.zip` : file.filename
  const what = file.is_dir ? 'the folder' : 'the file'

  if (link) {
    const pct = link.bytes_total ? (link.bytes_done ?? 0) / link.bytes_total : 0
    const pc = link.provider === 'pc'
    const limit = link.downloads == null ? null : link.downloads === 1 ? '1 download' : `${link.downloads} downloads`
    const lasts = pc && neverExpires(link) ? 'until you take it down' : `for ${expiryLabel(expires)}`
    return (
      <Modal
        open
        onClose={onClose}
        title={`Share ${file.filename}`}
        footer={
          <>
            <Button variant="ghost" onClick={() => { onClose(); navigate('shares') }}>All links</Button>
            <Button variant="primary" onClick={onClose}>Done</Button>
          </>
        }
      >
        {link.status === 'uploading' ? (
          <div className="space-y-2">
            <p>
              {pc ? 'Packing' : 'Encrypting and uploading'} <span className="font-medium">{name}</span>…
            </p>
            <ProgressBar value={pct} />
            <p className="text-[12px] text-subtle">
              {link.bytes_total ? `${formatBytes(link.bytes_done ?? 0)} of ${formatBytes(link.bytes_total)}` : file.is_dir ? 'Packing the folder' : 'Starting'}
              {' · '}You can close this; the link appears under Sharing when it is ready.
            </p>
          </div>
        ) : link.status === 'active' && link.url ? (
          <div className="space-y-3">
            <p className="flex items-center gap-1.5 font-medium"><Check className="size-4 text-success" /> The link is ready</p>
            <div className="flex gap-2">
              <Input readOnly aria-label="Link" value={link.url} onFocus={(e) => e.target.select()} className="font-mono text-[12px]" />
              <Button variant="primary" icon={<Copy className="size-3.5" />} onClick={() => void copyText(link.url!, 'Link copied')}>Copy</Button>
            </div>
            {typeof navigator.share === 'function' && (
              <Button icon={<Share2 className="size-3.5" />} onClick={() => void passOn(link)}>Send with another app</Button>
            )}
            <p className="text-[12px] text-subtle">
              {link.review
                ? `Works ${lasts}, while this computer is on. People open it in a browser and comment without an account; their comments appear on ${file.filename} here.`
                : pc
                ? `Works ${lasts}${limit ? ` or for ${limit}, whichever comes first` : ''}, while this computer is on. Nothing was uploaded: the computer sends ${what} itself when someone downloads it.`
                : `Works for ${limit} or ${expiryLabel(expires)}, whichever comes first. Anyone with the link can download ${what}, even while this computer is off.`}
              {link.has_password ? ' People need the password too: send it separately.' : ''}
            </p>
          </div>
        ) : (
          <ErrorNote>{link.error ?? 'The link could not be made'}</ErrorNote>
        )}
      </Modal>
    )
  }

  return (
    <Modal
      open
      onClose={busy ? () => {} : onClose}
      title={`Share ${file.filename}`}
      footer={
        <>
          <Button variant="ghost" disabled={busy} onClick={onClose}>Cancel</Button>
          <Button
            variant="primary"
            loading={busy}
            disabled={!services.data || tooBig || (provider === 'pc' ? pcDown : sendDown)}
            onClick={() => void create()}
          >
            Create link
          </Button>
        </>
      }
    >
      {!services.data ? (
        services.error ? <ErrorNote>{services.error.message}</ErrorNote> : <Spinner />
      ) : (
        <div className="space-y-4">
          {canReview && (
            <div className="grid gap-2 sm:grid-cols-2" role="group" aria-label="What the link is for">
              <ProviderCard
                active={!review}
                onClick={() => setReview(false)}
                icon={<Download className="size-4 text-accent" />}
                title="To download it"
                text="People get the file itself."
              />
              <ProviderCard
                active={review}
                onClick={() => { setReview(true); setProvider('pc'); setDownloads(null) }}
                icon={<MessageSquare className="size-4 text-accent" />}
                title="To review it"
                text={`People ${kind === 'video' ? 'watch it' : kind === 'audio' ? 'listen to it' : 'look at it'} in their browser and comment. No account needed.`}
              />
            </div>
          )}

          {!review && <div className="grid gap-2 sm:grid-cols-2">
            <ProviderCard
              active={provider === 'pc'}
              disabled={pcDown}
              onClick={() => setProvider('pc')}
              icon={<Monitor className="size-4 text-accent" />}
              title="From this computer"
              text={
                pcProblem ??
                (!pcOffered
                  ? 'Update HearthDrive on this computer to share from it.'
                  : services.data.pc_public_relay
                    ? 'Nothing is uploaded. Works while this computer is on. Any size, but slow: 3 to 7 MB a minute.'
                    : 'Nothing is uploaded. Works while this computer is on. Any size, through your own relay.')
              }
            />
            <ProviderCard
              active={provider === 'send'}
              disabled={sendDown}
              onClick={() => setProvider('send')}
              icon={<ShieldCheck className="size-4 text-success" />}
              title="Upload a copy (Send)"
              text={
                sendDown
                  ? services.data.send_error ?? 'Not reachable right now'
                  : `Encrypted first. Works while this computer is off. Up to ${formatBytes(limits!.MAX_FILE_SIZE)}.`
              }
            />
          </div>}

          <div className={review ? '' : 'grid grid-cols-2 gap-3'}>
            <Field label="Link works for">
              <select value={expires} onChange={(e) => setExpires(Number(e.target.value))} className={select}>
                {expiryChoices.map(([s, label]) => <option key={s} value={s}>{label}</option>)}
              </select>
            </Field>
            {!review && <Field label="Downloads">
              <select
                value={downloads ?? 'any'}
                onChange={(e) => setDownloads(e.target.value === 'any' ? null : Number(e.target.value))}
                className={select}
              >
                {provider === 'pc' && <option value="any">No limit</option>}
                {downloadChoices.map((n) => <option key={n} value={n}>{n === 1 ? '1 download' : `${n} downloads`}</option>)}
              </select>
            </Field>}
          </div>
          {review && (
            <div className="space-y-2">
              <CheckRow checked={original} onChange={setOriginal} label="Let people download the original too" />
              <CheckRow checked={earlier} onChange={setEarlier} label="Show the comments already on this file" hint="Private comments are never shown." />
            </div>
          )}
          <Field
            label="Password (optional)"
            hint={review ? 'People need it to open the link. Only a scrambled form of it is kept.' : provider === 'pc' ? 'People need it to download. Only a scrambled form of it is kept.' : 'People need it to download. It is never stored on this device.'}
          >
            <div className="relative">
              <Lock className="pointer-events-none absolute top-1/2 left-2.5 size-4 -translate-y-1/2 text-subtle" />
              <Input type="password" autoComplete="new-password" value={password} onChange={(e) => setPassword(e.target.value)} className="pl-8" />
            </div>
          </Field>
          <p className="text-[12px] text-subtle">
            {review
              ? reviewNote(kind, original, !!services.data.ffmpeg, !!services.data.pc_public_relay)
              : provider === 'pc'
              ? `The link opens a download page that connects to this computer through an encrypted relay. The relay cannot read ${what}, and nothing is stored anywhere else. Anyone you give the link to can download it.`
              : `The key is in the link itself, after the #, so ${hostOf(services.data.send_url)} stores only data it cannot read. Anyone you give the link to can download ${what}.`}
          </p>
          {file.is_dir && (
            <p className="text-[12px] text-subtle">
              The folder is {provider === 'pc' ? 'packed into' : 'sent as'} one file, {name}{provider === 'pc' ? ', kept on this computer while the link works' : ''}.
            </p>
          )}
          {!review && provider === 'pc' && services.data.pc_public_relay && !sendDown && !file.is_dir && limits && file.size > 50e6 && file.size <= limits.MAX_FILE_SIZE && (
            <p className="rounded-md bg-warn-soft p-2.5 text-[12.5px]">
              Through the free public relay, {formatBytes(file.size)} takes {Math.ceil(file.size / 125e3 / 60)} to {Math.ceil(file.size / 48e3 / 60)} minutes
              to download. Upload a copy with Send for a faster download.
            </p>
          )}
          {tooBig && <ErrorNote>This is larger than the Send service accepts. Share it from this computer instead.</ErrorNote>}
          {error && <ErrorNote>{error}</ErrorNote>}
        </div>
      )}
    </Modal>
  )
}

/** What people get to see, and what a link that is "only for viewing" cannot stop. */
function reviewNote(kind: ReturnType<typeof previewKind>, original: boolean, ffmpeg: boolean, slow: boolean) {
  const who = 'Whoever has the link sees your name, new comments people here write on this file, and what others with the link write.'
  const video = kind !== 'video' ? ''
    : !ffmpeg ? ' ffmpeg is not installed on this computer, so the video plays as it is: large ones will stop often, and some browsers cannot play them.'
    : slow ? ' The video plays small, about 240p, because the free relay is slow.' : ' The video plays in a quality the connection can carry.'
  const keep = original ? '' : ' Without the original on offer, someone can still keep a copy of what they see.'
  return `${who}${video}${keep}`
}

function CheckRow({ checked, onChange, label, hint }: { checked: boolean; onChange: (v: boolean) => void; label: string; hint?: string }) {
  return (
    <label className="flex items-start gap-2">
      <input type="checkbox" className="mt-0.5 size-4 accent-accent" checked={checked} onChange={(e) => onChange(e.target.checked)} />
      <span>{label}{hint && <span className="block text-[12px] text-subtle">{hint}</span>}</span>
    </label>
  )
}

function ProviderCard({ active, disabled, onClick, icon, title, text }: {
  active: boolean
  disabled?: boolean
  onClick: () => void
  icon: React.ReactNode
  title: string
  text: string
}) {
  return (
    <button
      type="button"
      disabled={disabled}
      onClick={onClick}
      className={cx(
        'rounded-md border p-2.5 text-left transition-colors disabled:opacity-50',
        active ? 'border-accent bg-accent-soft' : 'border-line hover:bg-hover',
      )}
    >
      <div className="flex items-center gap-1.5 font-medium">{icon} {title}</div>
      <div className="mt-1 text-[12px] text-muted">{text}</div>
    </button>
  )
}

export function hostOf(url: string) {
  try { return new URL(url).host } catch { return url }
}
