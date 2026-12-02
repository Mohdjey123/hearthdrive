import { useState } from 'react'
import { errorCatalog, findError, splitErrorCodes, type ErrorEntry } from '../lib/errors'
import { Input } from './ui'

/** An error's text, where its code (HD-2001) opens what it means and what to do. */
export function ErrorText({ text }: { text: string }) {
  const [open, setOpen] = useState<string | null>(null)
  const parts = splitErrorCodes(text)
  if (parts.length === 1) return <>{text}</>
  const entry = open ? findError(open) : undefined
  return (
    <>
      {parts.map((part, i) =>
        i % 2 === 0 ? part : (
          <button
            key={i}
            type="button"
            aria-expanded={open === part}
            title="What this means"
            onClick={(e) => {
              e.stopPropagation()
              setOpen(open === part ? null : part)
            }}
            className="ml-1.5 rounded border border-current/30 px-1 font-mono text-[10.5px] whitespace-nowrap opacity-80 hover:opacity-100"
          >
            {part}
          </button>
        ),
      )}
      {open && (
        <span className="mt-1.5 block border-t border-current/20 pt-1.5 text-left text-fg">
          {entry ? <Explanation entry={entry} /> : 'This code is from a newer version of HearthDrive. Update this device to see what it means.'}
        </span>
      )}
    </>
  )
}

const Explanation = ({ entry }: { entry: ErrorEntry }) => (
  <>
    <span className="block text-muted">{entry.meaning}</span>
    <span className="mt-1 block">{entry.fix}</span>
  </>
)

/** Every error code, to look one up. */
export function ErrorCodes() {
  const [query, setQuery] = useState('')
  const words = query.toLowerCase().split(/\s+/).filter(Boolean)
  const found = errorCatalog.filter((e) => {
    const text = `${e.code} ${e.message} ${e.meaning} ${e.fix}`.toLowerCase()
    return words.every((w) => text.includes(w))
  })
  return (
    <div className="space-y-3">
      <Input type="search" aria-label="Search error codes" placeholder="Code or words, such as HD-2001 or offline" value={query} onChange={(e) => setQuery(e.target.value)} />
      <ul className="max-h-[55vh] divide-y divide-line overflow-auto">
        {found.map((e) => (
          <li key={e.code} className="py-2.5 text-[12.5px]">
            <div className="flex items-baseline gap-2">
              <span className="shrink-0 font-mono text-[11.5px] text-accent">{e.code}</span>
              <span className="min-w-0 font-medium break-words">{e.message.replace(/\{\w+\}/g, '…')}</span>
            </div>
            <div className="mt-1 break-words"><Explanation entry={e} /></div>
          </li>
        ))}
      </ul>
      {found.length === 0 && <p className="text-muted">No error code matches.</p>}
    </div>
  )
}
