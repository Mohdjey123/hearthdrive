import { useEffect, useState, type RefObject } from 'react'
import { Lock, MessageSquare, Monitor, Trash2, User, UserPlus, Users, X } from 'lucide-react'
import {
  api, type CommentAudience, type Device, type FileApi, type FileComment, type FileEntry, type FolderAccess, type PeopleGroup, type Person, type SharedFolder,
} from '../services/api'
import { subscribe } from '../services/events'
import { markUsed } from '../stores/menu'
import { formatRelative } from '../lib/format'
import { toast, toastError } from './Toasts'
import { Badge, Button, ErrorNote, Field, IconButton, Input, Modal, Spinner } from './ui'

export const ACCESS: Record<FolderAccess, { label: string; hint: string }> = {
  view: { label: 'Can view', hint: 'Open and download' },
  edit: { label: 'Can edit', hint: 'Add, change and delete' },
  add: { label: 'Add files only', hint: 'A drop folder: what is inside stays hidden' },
}

export function AccessBadge({ access }: { access: FolderAccess }) {
  return <Badge tone={access === 'edit' ? 'accent' : 'neutral'}>{ACCESS[access].label}</Badge>
}

const selectClass = 'h-8 rounded-md border border-line bg-bg px-2 text-[12.5px] text-fg outline-none focus:border-accent'

function AccessSelect({ value, onChange, label }: { value: FolderAccess; onChange: (a: FolderAccess) => void; label: string }) {
  return (
    <select aria-label={label} value={value} onChange={(e) => onChange(e.target.value as FolderAccess)} className={selectClass}>
      {(Object.keys(ACCESS) as FolderAccess[]).map((a) => <option key={a} value={a}>{ACCESS[a].label}</option>)}
    </select>
  )
}

interface Candidate {
  member: string
  name: string
  kind: 'person' | 'device' | 'group'
}

interface Row extends Candidate {
  access: FolderAccess
  note?: string | null
}

/** The folder being shared: a new one, or one shared already. */
export interface ShareTarget {
  root_id: string
  path: string
  name: string
}

const samePlace = (f: SharedFolder, t: ShareTarget) => f.root.id === t.root_id && f.path.toLowerCase() === t.path.toLowerCase()

/**
 * Chooses who a folder is shared with and what they may do. People who see
 * the whole storage location already (owners, administrators, anyone not
 * limited) gain nothing, so the list offers the others first.
 */
export function ShareFolderDialog({ target, onClose, onSaved }: {
  target: ShareTarget
  onClose: () => void
  onSaved?: () => void
}) {
  const [existing, setExisting] = useState<SharedFolder | null | undefined>(undefined)
  const [candidates, setCandidates] = useState<Candidate[]>([])
  const [rows, setRows] = useState<Row[]>([])
  const [name, setName] = useState(target.name)
  const [adding, setAdding] = useState('')
  const [addAccess, setAddAccess] = useState<FolderAccess>('view')
  const [busy, setBusy] = useState<'save' | 'stop' | null>(null)
  const [error, setError] = useState('')

  useEffect(() => {
    let live = true
    Promise.all([api.sharedFolders(), api.users(), api.devices(), api.groups().catch(() => [] as PeopleGroup[])])
      .then(([folders, people, devices, groups]: [SharedFolder[], Person[], Device[], PeopleGroup[]]) => {
        if (!live) return
        const found = folders.find((f) => samePlace(f, target)) ?? null
        setExisting(found)
        if (found) {
          setName(found.name)
          setRows(found.members.map((m) => ({ member: m.member, name: m.name, kind: m.kind, access: m.access, note: m.note })))
        }
        const sorted = [
          ...groups.map((g): Candidate => ({ member: `group:${g.id}`, name: g.name, kind: 'group' })),
          ...people
            .filter((p) => p.role !== 'owner' && p.role !== 'administrator')
            .map((p): Candidate => ({ member: `user:${p.id}`, name: p.username, kind: 'person' })),
          ...devices.filter((d) => !d.is_local).map((d): Candidate => ({ member: `device:${d.id}`, name: d.name, kind: 'device' })),
        ]
        setCandidates(sorted)
      })
      .catch((e) => live && setError((e as Error).message))
    return () => { live = false }
  }, [target.root_id, target.path])

  const free = candidates.filter((c) => !rows.some((r) => r.member === c.member))
  useEffect(() => {
    if (!free.some((c) => c.member === adding)) setAdding(free[0]?.member ?? '')
  }, [free.map((c) => c.member).join(), adding])

  const add = () => {
    const c = free.find((x) => x.member === adding)
    if (c) setRows((r) => [...r, { ...c, access: addAccess }])
  }

  const save = async () => {
    setBusy('save')
    setError('')
    const members = rows.map((r) => ({ member: r.member, access: r.access }))
    try {
      if (existing) await api.updateSharedFolder(existing.id, { name, members })
      else await api.shareFolder({ root_id: target.root_id, path: target.path, name, members })
      markUsed('shares')
      toast(rows.length ? `Shared ${name} with ${rows.length} ${rows.length === 1 ? 'member' : 'members'}` : `Saved ${name}`)
      onSaved?.()
      onClose()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(null)
    }
  }

  const stop = async () => {
    if (!existing) return
    setBusy('stop')
    try {
      await api.unshareFolder(existing.id)
      toast(`Stopped sharing ${existing.name}`)
      onSaved?.()
      onClose()
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(null)
    }
  }

  return (
    <Modal
      open
      onClose={onClose}
      title={`Share ${target.name} with people`}
      footer={
        <>
          {existing && (
            <Button variant="ghost" className="mr-auto hover:text-danger" loading={busy === 'stop'} onClick={() => void stop()}>
              Stop sharing
            </Button>
          )}
          <Button variant="ghost" onClick={onClose}>Cancel</Button>
          <Button variant="primary" loading={busy === 'save'} disabled={existing === undefined} onClick={() => void save()}>
            {existing ? 'Save' : 'Share'}
          </Button>
        </>
      }
    >
      {existing === undefined && !error ? (
        <Spinner />
      ) : (
        <div className="space-y-4">
          <Field label="Name" hint="What the people it is shared with see.">
            <Input value={name} onChange={(e) => setName(e.target.value)} />
          </Field>
          <div>
            <div className="mb-1.5 text-[12.5px] font-medium">Shared with</div>
            {rows.length === 0 ? (
              <p className="text-[12.5px] text-subtle">No one yet.</p>
            ) : (
              <ul className="divide-y divide-line rounded-md border border-line">
                {rows.map((r) => (
                  <li key={r.member} className="flex flex-wrap items-center gap-2 px-3 py-2">
                    {r.kind === 'device' ? <Monitor className="size-4 shrink-0 text-subtle" />
                      : r.kind === 'group' ? <Users className="size-4 shrink-0 text-subtle" />
                      : <User className="size-4 shrink-0 text-subtle" />}
                    <div className="min-w-0 flex-1">
                      <div className="truncate">{r.name}</div>
                      {r.note && <div className={r.kind === 'group' ? 'text-[11.5px] text-subtle' : 'text-[11.5px] text-warn'}>{r.note}</div>}
                    </div>
                    <AccessSelect
                      label={`What ${r.name} may do`}
                      value={r.access}
                      onChange={(access) => setRows((all) => all.map((x) => (x.member === r.member ? { ...x, access, note: undefined } : x)))}
                    />
                    <IconButton label={`Remove ${r.name}`} onClick={() => setRows((all) => all.filter((x) => x.member !== r.member))}>
                      <X className="size-4" />
                    </IconButton>
                  </li>
                ))}
              </ul>
            )}
          </div>
          {free.length > 0 ? (
            <div className="flex flex-wrap items-center gap-2">
              <select aria-label="Person, group or device" value={adding} onChange={(e) => setAdding(e.target.value)} className={`${selectClass} min-w-0 flex-1`}>
                {free.map((c) => (
                  <option key={c.member} value={c.member}>
                    {c.kind === 'device' ? `${c.name} (device)` : c.kind === 'group' ? `${c.name} (group)` : c.name}
                  </option>
                ))}
              </select>
              <AccessSelect label="What they may do" value={addAccess} onChange={setAddAccess} />
              <Button size="sm" icon={<UserPlus className="size-3.5" />} onClick={add}>Add</Button>
            </div>
          ) : (
            candidates.length === 0 && (
              <p className="text-[12.5px] text-subtle">
                Add people in Settings → People (limited to some storage), make a group on Sharing, or pair devices to share folders with them.
              </p>
            )
          )}
          <p className="text-[12px] text-subtle">
            {ACCESS[addAccess].label}: {ACCESS[addAccess].hint.toLowerCase()}. Sharing never goes beyond someone’s role: a viewer
            given “Can edit” still only views. Owners and administrators see everything already.
          </p>
          {error && <ErrorNote>{error}</ErrorNote>}
        </div>
      )}
    </Modal>
  )
}

/** `1:02:03` for a moment in a video. */
function clock(ms: number) {
  const s = Math.floor(ms / 1000)
  const two = (n: number) => String(n).padStart(2, '0')
  return s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor((s % 3600) / 60))}:${two(s % 60)}` : `${Math.floor(s / 60)}:${two(s % 60)}`
}

/** Comments on a file, for everyone who may open it or only for some. */
export function Comments({ file, fapi, video }: {
  file: FileEntry
  fapi: FileApi
  /** The player next to them: comments can be about a moment of the video. */
  video?: RefObject<HTMLVideoElement | null>
}) {
  const [moment, setMoment] = useState<number | null>(null)
  const [comments, setComments] = useState<FileComment[] | null>(null)
  const [error, setError] = useState('')
  const [text, setText] = useState('')
  const [busy, setBusy] = useState(false)
  /** Who could see a private comment; unknown on older devices. */
  const [audience, setAudience] = useState<CommentAudience | null>(null)
  /** `null`: everyone who may open the file. */
  const [chosen, setChosen] = useState<string[] | null>(null)

  useEffect(() => {
    let live = true
    setComments(null)
    setError('')
    setMoment(null)
    setAudience(null)
    setChosen(null)
    const load = () =>
      fapi
        .comments(file.id)
        .then((c) => live && setComments(c))
        .catch((e) => live && setError((e as Error).message))
    void load()
    fapi.commentAudience(file.id).then((a) => live && setAudience(a)).catch(() => {})
    const stop = subscribe((e) => {
      if (e.type === 'comment.added' && e.file_id === file.id) void load()
    })
    return () => { live = false; stop() }
  }, [file.id, fapi])

  const post = async () => {
    const body = text.trim()
    if (!body) return
    setBusy(true)
    try {
      const c = await fapi.addComment(file.id, body, moment ?? undefined, chosen ?? undefined)
      setComments((all) => [...(all ?? []).filter((x) => x.id !== c.id), c])
      setText('')
      setMoment(null)
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(false)
    }
  }

  const remove = async (c: FileComment) => {
    try {
      await fapi.deleteComment(file.id, c.id)
      setComments((all) => (all ?? []).filter((x) => x.id !== c.id))
    } catch (e) {
      toastError(e)
    }
  }

  return (
    <section className="mt-6">
      <h3 className="mb-2 flex items-center gap-1.5 text-[12px] font-semibold tracking-wide text-muted uppercase">
        <MessageSquare className="size-3.5" /> Comments
      </h3>
      {error ? (
        <p className="text-[12px] text-subtle">{error}</p>
      ) : !comments ? (
        <Spinner />
      ) : (
        <>
          {comments.length > 0 && (
            <ul className="mb-3 space-y-3">
              {comments.map((c) => (
                <li key={c.id} className="group">
                  <div className="flex items-center gap-1.5 text-[11.5px] text-subtle">
                    {c.at_ms != null && (
                      <button
                        className="rounded bg-accent-soft px-1.5 py-0.5 font-medium text-accent tabular disabled:cursor-default"
                        disabled={!video}
                        title={video ? 'Go to this moment' : undefined}
                        onClick={() => {
                          if (!video?.current) return
                          video.current.currentTime = c.at_ms! / 1000
                          video.current.pause()
                        }}
                      >
                        {clock(c.at_ms)}
                      </button>
                    )}
                    <span className="font-medium text-fg">{c.author}</span>
                    {c.guest && <Badge>Guest</Badge>}
                    {c.visible_to && (
                      <span className="flex min-w-0 items-center gap-1" title={c.visible_to.length ? `Only ${[c.author, ...c.visible_to].join(', ')} can see this` : 'Only its author can see this'}>
                        <Lock className="size-3 shrink-0" />
                        <span className="truncate">{c.visible_to.length ? [c.author, ...c.visible_to].join(', ') : 'Only you'}</span>
                      </span>
                    )}
                    <span>{formatRelative(c.created_at)}</span>
                    {c.can_delete && (
                      <button
                        className="ml-auto opacity-0 group-hover:opacity-100 focus:opacity-100 hover:text-danger"
                        aria-label="Delete comment"
                        onClick={() => void remove(c)}
                      >
                        <Trash2 className="size-3.5" />
                      </button>
                    )}
                  </div>
                  <p className="mt-0.5 break-words whitespace-pre-wrap">{c.body}</p>
                </li>
              ))}
            </ul>
          )}
          <textarea
            value={text}
            onChange={(e) => {
              // The moment they began to write about.
              if (video?.current && !text && e.target.value) setMoment(Math.round(video.current.currentTime * 1000))
              setText(e.target.value)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) void post()
            }}
            maxLength={4000}
            rows={2}
            placeholder="Add a comment"
            className="w-full resize-y rounded-md border border-line bg-bg px-2.5 py-1.5 text-[13px] text-fg outline-none placeholder:text-subtle focus:border-accent"
          />
          {audience && text && (
            <div className="mt-1.5 space-y-2 text-[12px]">
              <label className="flex items-center gap-2 text-muted">
                Who sees it
                <select
                  className={selectClass}
                  value={chosen ? 'some' : 'all'}
                  onChange={(e) => setChosen(e.target.value === 'some' ? [] : null)}
                >
                  <option value="all">Everyone who can open the file</option>
                  <option value="some">Only people I choose</option>
                </select>
              </label>
              {chosen && (
                <fieldset className="rounded-md border border-line p-2">
                  <legend className="sr-only">People who see this comment</legend>
                  {audience.readers.length === 0 && <p className="text-subtle">Nobody else can open this file.</p>}
                  <div className="max-h-36 space-y-1 overflow-auto">
                    {audience.readers.map((r) => (
                      <label key={r.member} className="flex items-center gap-2">
                        <input
                          type="checkbox"
                          className="size-3.5 accent-accent"
                          checked={chosen.includes(r.member)}
                          onChange={(e) => setChosen(e.target.checked ? [...chosen, r.member] : chosen.filter((m) => m !== r.member))}
                        />
                        <span className="truncate">{r.name}</span>
                        {r.kind !== 'person' && <span className="text-subtle">{r.kind === 'group' ? 'group' : 'paired device'}</span>}
                      </label>
                    ))}
                  </div>
                  <p className="mt-1.5 text-subtle">
                    {chosen.length ? 'You and the people you chose see it. Nobody else is told, not even owners.' : 'Until you choose someone, only you see it.'}
                  </p>
                </fieldset>
              )}
              {!chosen && audience.review_links > 0 && (
                <p className="text-warn">This file has a review link: people without an account who open it see this comment too.</p>
              )}
            </div>
          )}
          <div className="mt-1.5 flex items-center justify-end gap-3">
            {video && moment !== null && text && (
              <span className="flex items-center gap-1.5 text-[12px] text-muted">
                At {clock(moment)}
                <button className="underline hover:text-fg" onClick={() => setMoment(null)}>Whole video</button>
              </span>
            )}
            <Button size="sm" loading={busy} disabled={!text.trim()} onClick={() => void post()}>Comment</Button>
          </div>
        </>
      )}
    </section>
  )
}
