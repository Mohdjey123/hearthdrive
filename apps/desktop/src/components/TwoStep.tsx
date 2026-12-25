// Setting up two-step sign-in: shown in Settings, and on the way in where it
// is required.

import { useEffect, useState } from 'react'
import QRCode from 'qrcode'
import { Copy, Download } from 'lucide-react'
import { toast, toastError } from './Toasts'
import { Button, Field, Input, Modal, Spinner } from './ui'

/** Recovery codes, shown once, with ways to keep them. */
export function RecoveryCodes({ codes, onDone }: { codes: string[]; onDone: () => void }) {
  const text = `HearthDrive recovery codes (each works once)\n\n${codes.join('\n')}\n`
  const copy = async () => {
    try {
      await navigator.clipboard.writeText(text)
      toast('Copied the recovery codes')
    } catch (e) {
      toastError(e)
    }
  }
  const download = () => {
    const url = URL.createObjectURL(new Blob([text], { type: 'text/plain' }))
    const a = document.createElement('a')
    a.href = url
    a.download = 'hearthdrive-recovery-codes.txt'
    a.click()
    URL.revokeObjectURL(url)
  }
  return (
    <Modal
      open
      onClose={onDone}
      title="Your recovery codes"
      footer={<Button variant="primary" onClick={onDone}>I have kept them</Button>}
    >
      <div className="space-y-3">
        <p className="text-muted">
          If your phone is lost or reset, sign in with one of these instead of a code. Each works once. They are shown only now: keep them
          somewhere other than this computer, such as a password manager or on paper.
        </p>
        <ul className="grid grid-cols-2 gap-x-6 gap-y-1 rounded-md border border-line bg-bg p-3 font-mono text-[14px] tracking-wide select-all">
          {codes.map((c) => <li key={c}>{c}</li>)}
        </ul>
        <div className="flex gap-2">
          <Button size="sm" icon={<Copy className="size-3.5" />} onClick={() => void copy()}>Copy</Button>
          <Button size="sm" icon={<Download className="size-3.5" />} onClick={download}>Save as a file</Button>
        </div>
      </div>
    </Modal>
  )
}

/** The QR code to scan, and the first code the app shows. */
export function ScanAndCode({ setup, code, onCode }: { setup: { secret: string; uri: string }; code: string; onCode: (v: string) => void }) {
  const [qr, setQr] = useState('')
  useEffect(() => {
    void QRCode.toDataURL(setup.uri, { margin: 2, width: 440, errorCorrectionLevel: 'M', color: { dark: '#000000', light: '#ffffff' } }).then(setQr)
  }, [setup.uri])
  return (
    <>
      <p className="text-muted">Scan this with your authenticator app, then enter the code it shows.</p>
      <div className="flex justify-center">
        {qr ? <img src={qr} alt="QR code for your authenticator app" className="size-48 rounded-md" /> : <Spinner />}
      </div>
      <p className="text-center text-[12px] text-subtle">
        Can't scan? Enter this key in the app: <span className="font-mono text-fg select-all">{setup.secret.replace(/(.{4})/g, '$1 ').trim()}</span>
      </p>
      <Field label="Code from the app">
        <Input autoFocus inputMode="numeric" autoComplete="one-time-code" className="font-mono tracking-widest" value={code} onChange={(e) => onCode(e.target.value)} />
      </Field>
    </>
  )
}
