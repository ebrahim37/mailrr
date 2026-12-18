import { useRef, useEffect, useState, type ComponentProps, type ReactNode } from 'react'
import * as I from 'lucide-react'
import { accountColors, folderColors, accounts, aliases, folders, identities } from './messages'
import { parseQuery } from './search'
import s from './dialogs.module.css'
import ui from './mail.module.css'

const short = { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' } as const

export function Action({
  icon: Icon,
  label,
  ...props
}: { icon: I.LucideIcon; label: string } & ComponentProps<'button'>) {
  return (
    <button title={label} aria-label={label} {...props}>
      <Icon />
    </button>
  )
}
function Modal({ title, close, children }: { title: string; close: () => void; children: ReactNode }) {
  const dialog = useRef<HTMLDialogElement>(null)
  useEffect(() => {
    dialog.current?.showModal()
  }, [])
  return (
    <dialog
      ref={dialog}
      aria-label={title}
      onCancel={close}
      className={s.modal}
      onClick={(e) => {
        if (e.target === e.currentTarget) close()
      }}
    >
      <div className={s.surface}>
        <header tabIndex={-1} autoFocus>
          {title}
          <span />
          <button aria-label="Close" onClick={close}>
            <I.X />
          </button>
        </header>
        {children}
      </div>
    </dialog>
  )
}

export function Advanced({
  query,
  apply,
  close,
}: {
  query: string
  apply: (q: string) => void
  close: () => void
}) {
  const fields = parseQuery(query)
  const [after, setAfter] = useState(fields.after || '')
  return (
    <Modal title="Advanced search" close={close}>
      <form
        onSubmit={(e) => {
          e.preventDefault()
          const terms = Array.from(new FormData(e.currentTarget), ([k, v]) => {
            const value = String(v).trim()
            if (!value || k === 'words') return value
            return k + ':' + (/\s/.test(value) ? '"' + value + '"' : value)
          })
          apply(terms.filter(Boolean).join(' '))
        }}
      >
        <label className={s.keywords}>
          <I.Search />
          <input
            aria-label="Keywords"
            name="words"
            defaultValue={fields.words}
            placeholder='Words or "exact phrase"'
          />
        </label>
        <div className={s.criteria}>
          {Object.entries({ from: 'From', to: 'To', subject: 'Subject', filename: 'Filename' }).map(
            ([key, label]) => (
              <label key={key}>
                {label}
                <input name={key} defaultValue={fields[key]} />
              </label>
            ),
          )}
        </div>
        <div className={s.scope}>
          <label>
            Account
            <span className={ui.select}>
              <select name="account" defaultValue={fields.account}>
                <option value="">All accounts</option>
                {accounts.map((a, i) => (
                  <option key={a} value={'ABC'[i]}>
                    {a}
                  </option>
                ))}
              </select>
              <I.ChevronDown />
            </span>
          </label>
          <label>
            Status
            <span className={ui.select}>
              <select name="is" defaultValue={fields.is}>
                <option value="">Any status</option>
                <option value="unread">Unread</option>
                <option value="starred">Starred</option>
              </select>
              <I.ChevronDown />
            </span>
          </label>
        </div>
        <details className={s.range} open={!!(fields.after || fields.before)}>
          <summary>
            <I.CalendarDays />
            Date range
            <I.ChevronDown />
          </summary>
          <label>
            Time from
            <input
              type="datetime-local"
              name="after"
              value={after}
              onChange={(e) => setAfter(e.target.value)}
            />
          </label>
          <label>
            Time until
            <input
              type="datetime-local"
              name="before"
              defaultValue={fields.before}
              min={after || undefined}
            />
          </label>
        </details>
        <label className={s.check}>
          <input type="checkbox" name="has" value="attachment" defaultChecked={!!fields.has} />
          Has attachments
        </label>
        <footer>
          <button type="button" onClick={() => apply('')}>
            Clear search
          </button>
          <button className={ui.primary}>
            <I.Search />
            Search
          </button>
        </footer>
      </form>
    </Modal>
  )
}

export function Preferences({
  close,
  keep,
  toggle,
}: {
  close: () => void
  keep: string[]
  toggle: (key: string) => void
}) {
  const [tab, select] = useState('Accounts')
  return (
    <Modal title="Settings" close={close}>
      <div className={s.tabs}>
        {Object.entries({ Accounts: I.Inbox, Identities: I.Send, Folders: I.Folder }).map(([key, Icon]) => (
          <button key={key} aria-pressed={key === tab} onClick={() => select(key)}>
            <Icon />
            {key}
          </button>
        ))}
      </div>
      <div className={s.content}>
        {tab === 'Accounts' && (
          <>
            <div className={s.columns}>
              Receiving account<small>Provider</small>
            </div>
            {accounts.map((email, i) => (
              <div key={email}>
                <b className={ui.accountBadge} style={{ color: accountColors[i] }}>
                  {'ABC'[i]}
                </b>
                <span>{email}</span>
                <small>{i === 2 ? 'iCloud' : 'Gmail'} · IMAP</small>
              </div>
            ))}
          </>
        )}
        {tab === 'Identities' && (
          <>
            <div className={s.columns}>
              Sending identity<small>Send via</small>
            </div>
            {identities.map((email, i) => (
              <div key={email}>
                <span>
                  Ebrahim<small>{email}</small>
                </span>
                <small>{i > 2 ? 'Resend API' : i === 2 ? 'iCloud SMTP' : 'Gmail SMTP'}</small>
              </div>
            ))}
          </>
        )}
        {tab === 'Folders' && (
          <>
            <div className={s.columns}>
              Virtual folder<small>Keep in inbox</small>
            </div>
            {Object.entries(folders).map(([key, name], i) => (
              <label key={key}>
                <I.Folder style={{ color: folderColors[i] }} />
                <span>
                  {name}
                  <small>{aliases[key as keyof typeof aliases]}</small>
                </span>
                <input
                  aria-label={'Keep ' + name + ' in inbox'}
                  type="checkbox"
                  checked={keep.includes(key)}
                  onChange={() => toggle(key)}
                />
              </label>
            ))}
          </>
        )}
      </div>
      <footer>
        <small>{tab === 'Folders' ? 'Inbox toggles reset on reload' : ''}</small>
        <button className={ui.primary} onClick={close}>
          Done
        </button>
      </footer>
    </Modal>
  )
}

export function Schedule({ close, choose }: { close: () => void; choose: (date: Date) => void }) {
  const [error, warn] = useState(false)
  const now = new Date()
  const local = new Date(now.getTime() - now.getTimezoneOffset() * 60000).toISOString().slice(0, 16)
  return (
    <Modal title="Schedule send" close={close}>
      {['Tomorrow morning', 'Tomorrow afternoon', 'Monday morning'].map((label, i) => {
        const Icon = [I.Sunrise, I.Sun, I.CalendarDays][i]
        const date = new Date(now)
        date.setDate(now.getDate() + (i === 2 ? (8 - now.getDay()) % 7 || 7 : 1))
        date.setHours([9, 14, 8][i], 0, 0, 0)
        return (
          <button key={label} className={s.preset} onClick={() => choose(date)}>
            <Icon />
            {label}
            <small>{date.toLocaleString('en-US', short)}</small>
          </button>
        )
      })}
      <form
        onSubmit={(e) => {
          e.preventDefault()
          const date = new Date(String(new FormData(e.currentTarget).get('when')))
          if (!(date.getTime() > Date.now())) return warn(true)
          choose(date)
        }}
      >
        <label className={s.custom}>
          Custom time
          <input type="datetime-local" name="when" required min={local} />
        </label>
        {error && <small role="alert">Choose a future time.</small>}
        <footer>
          <small>{Intl.DateTimeFormat().resolvedOptions().timeZone}</small>
          <button className={ui.primary}>
            <I.CalendarClock />
            Schedule
          </button>
        </footer>
      </form>
    </Modal>
  )
}
