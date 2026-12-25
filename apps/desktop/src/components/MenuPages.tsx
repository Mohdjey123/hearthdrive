import type { Page } from '../hooks/useRoute'
import { GROUPS, NAV, pageAvailable, resetMenu, setInMenu, useMenu } from '../stores/menu'
import { Button, Modal, cx } from './ui'

/** Where people choose the pages in their menu. A choice counts at once. */
export function MenuPages({ onClose }: { onClose: () => void }) {
  const inMenu = useMenu()
  return (
    <Modal
      open
      onClose={onClose}
      title="Pages in your menu"
      footer={
        <>
          <Button variant="ghost" onClick={resetMenu}>Reset</Button>
          <Button variant="primary" onClick={onClose}>Done</Button>
        </>
      }
    >
      <p className="mb-3 text-[12.5px] text-muted">
        Pick what you use. Files and Settings are always there. Taking a page out changes nothing else: its syncs, backups and links carry on.
      </p>
      <div className="space-y-4">
        {GROUPS.filter((g) => g.pages.some(pageAvailable)).map(({ title, pages }) => (
          <section key={title} aria-label={title}>
            <h4 className="mb-1 text-[12px] font-semibold text-subtle">{title}</h4>
            <ul>
              {pages.filter(pageAvailable).map((p) => <Choice key={p} page={p} on={inMenu(p)} />)}
            </ul>
          </section>
        ))}
      </div>
    </Modal>
  )
}

function Choice({ page, on }: { page: Page; on: boolean }) {
  const { label, about, icon: Icon } = NAV.find((n) => n.page === page)!
  return (
    <li>
      <label className="-mx-2 flex min-h-11 cursor-pointer items-center gap-3 rounded-md px-2 py-1.5 hover:bg-hover">
        <Icon className={cx('size-4 shrink-0', on ? 'text-accent' : 'text-subtle')} />
        <span className="min-w-0 flex-1">
          <span className="block text-[13px] font-medium">{label}</span>
          <span className="block text-[12px] text-subtle">{about}</span>
        </span>
        <input type="checkbox" className="size-4 shrink-0 accent-[var(--nx-accent)]" checked={on} onChange={(e) => setInMenu(page, e.target.checked)} />
      </label>
    </li>
  )
}
