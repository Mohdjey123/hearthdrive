import { useEffect, useState } from 'react'
import { Gauge } from 'lucide-react'
import { type FileApi, type FileEntry, type OptimizeState } from '../services/api'
import { formatBytes } from '../lib/format'
import { toast, toastError } from './Toasts'
import { Button, ErrorNote, Modal, Spinner, cx } from './ui'

const SIZES = [
  { height: 1080, label: '1080p', hint: 'For editing and big screens' },
  { height: 720, label: '720p', hint: 'For most connections' },
  { height: 540, label: '540p', hint: 'For slow connections' },
]

/** Small copies of a folder's videos: on or off, their size, and progress. */
export function OptimizeDialog({ folder, fapi, onClose }: { folder: FileEntry; fapi: FileApi; onClose: () => void }) {
  const [state, setState] = useState<OptimizeState | null>(null)
  const [height, setHeight] = useState(1080)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let live = true
    let first = true
    const load = () =>
      fapi.optimize(folder.id)
        .then((s) => {
          if (!live) return
          setState(s)
          if (first) setHeight(s.height)
          first = false
        })
        .catch((e) => live && first && setError(e instanceof Error ? e.message : String(e)))
    void load()
    const t = setInterval(load, 2000)
    return () => {
      live = false
      clearInterval(t)
    }
  }, [folder.id])

  const turnOn = async () => {
    setBusy(true)
    setError(null)
    try {
      setState(await fapi.setOptimize(folder.id, height))
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setBusy(false)
    }
  }
  const turnOff = async () => {
    setBusy(true)
    try {
      await fapi.stopOptimize(folder.id)
      toast('No more small copies are made. The ones in "Optimized" stay.')
      onClose()
    } catch (e) {
      toastError(e)
    } finally {
      setBusy(false)
    }
  }

  const finished = state ? state.done + state.small + state.failed : 0
  const usable = !!state && state.available && state.inside == null
  return (
    <Modal open title={`Optimize videos: ${folder.filename}`} onClose={onClose}
      footer={state && (
        <>
          <Button variant="ghost" onClick={onClose}>Close</Button>
          {state.on && <Button loading={busy} onClick={() => void turnOff()}>Turn off</Button>}
          {usable && (!state.on || height !== state.height || state.failed > 0) && (
            <Button variant="primary" icon={<Gauge className="size-3.5" />} loading={busy} onClick={() => void turnOn()}>
              {!state.on ? 'Optimize' : height !== state.height ? 'Change size' : 'Try again'}
            </Button>
          )}
        </>
      )}>
      {!state ? (error ? <ErrorNote>{error}</ErrorNote> : <Spinner />) : (
        <div className="space-y-4 text-[13px]">
          <p>
            HearthDrive makes a small copy of every video in this folder, and of new ones as they arrive. Copies go into a folder named
            “Optimized” here. They play sooner over the internet, and you can edit with them and switch to the originals to export:
            names, sound tracks and timecode match.
          </p>
          {error && <ErrorNote>{error}</ErrorNote>}
          {!state.available && <ErrorNote>This needs ffmpeg, a free program, on the computer that holds the videos. Install it there and restart HearthDrive.</ErrorNote>}
          {state.inside != null && <p className="text-muted">{state.inside ? `The folder “${state.inside}”` : 'A folder above this one'} makes copies of these videos already.</p>}
          {usable && (
            <div role="radiogroup" aria-label="Size of the copies" className="grid grid-cols-3 gap-2">
              {SIZES.map((s) => (
                <button key={s.height} role="radio" aria-checked={height === s.height} onClick={() => setHeight(s.height)}
                  className={cx('rounded-md border px-3 py-2 text-left', height === s.height ? 'border-accent bg-accent-soft' : 'border-line hover:border-line-strong')}>
                  <div className="font-medium">{s.label}</div>
                  <div className="text-[12px] text-muted">{s.hint}</div>
                </button>
              ))}
            </div>
          )}
          {state.on && state.videos > 0 && (
            <div className="space-y-1.5">
              <div className="flex justify-between text-[12.5px]">
                <span>{finished === state.videos ? `All ${state.videos} videos are done` : `${finished} of ${state.videos} videos done`}</span>
                {state.copy_bytes > 0 && <span className="text-muted">{formatBytes(state.video_bytes)} → {formatBytes(state.copy_bytes)}</span>}
              </div>
              <div className="h-1.5 overflow-hidden rounded bg-line">
                <div className="h-full bg-accent transition-[width]" style={{ width: `${((finished + (state.working?.progress ?? 0)) / state.videos) * 100}%` }} />
              </div>
              <div className="truncate text-[12px] text-subtle">
                {[
                  state.working && `Now: ${state.working.name} (${Math.round(state.working.progress * 100)}%)`,
                  state.small > 0 && `${state.small} small already`,
                  state.failed > 0 && `${state.failed} could not be read`,
                ].filter(Boolean).join(' · ')}
              </div>
            </div>
          )}
          {state.on && state.videos === 0 && <p className="text-muted">There are no videos here yet.</p>}
          {!state.on && usable && state.videos > 0 && <p className="text-muted">{state.videos} video{state.videos === 1 ? '' : 's'} in this folder.</p>}
        </div>
      )}
    </Modal>
  )
}
