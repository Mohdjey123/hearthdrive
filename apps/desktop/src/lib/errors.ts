// What the error codes (HD-2001) mean. The service uses the same file, so a
// code can be explained even when the service is the thing that failed.
import entries from '../../../../crates/nexus-common/errors.json'

export interface ErrorEntry {
  code: string
  name: string
  /** The kind of error the service reports, such as `not_found`. */
  kind: string
  message: string
  meaning: string
  fix: string
  /** For every error of its kind without a code of its own. */
  general?: boolean
}

export const errorCatalog: ErrorEntry[] = entries

export const findError = (code: string) => errorCatalog.find((e) => e.code === code)

const IN_TEXT = /\((HD-\d{4})\)/

/** The text of an error, with its code at the end if it has none in it yet. */
export function withErrorCode(message: string, kind: string, id?: string | null): string {
  if (IN_TEXT.test(message)) return message
  const code = id ?? errorCatalog.find((e) => e.general && e.kind === kind)?.code
  return code && IN_TEXT.test(`(${code})`) ? `${message} (${code})` : message
}

/** Splits a text into plain parts (even places) and codes (odd places). */
export const splitErrorCodes = (text: string) => text.split(/\s*\((HD-\d{4})\)/)
