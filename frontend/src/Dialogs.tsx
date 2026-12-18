import { useRef, useEffect, useState, type ComponentProps, type ReactNode } from 'react'
import * as I from 'lucide-react'
import { api, accountColors, folderColors, folderName, type Account, type State } from './api'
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
  accounts,
  apply,
  close,
}: {
  query: string
  accounts: Account[]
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
                  <option key={a.id} value={String.fromCharCode(65 + i)}>
                    {a.email}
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

type Values = Record<string, string | number | null | undefined>
type Field = {
  key: string
  label: string
  type?: 'password' | 'number' | 'check' | 'color' | 'area'
  options?: [string | number, string][]
  hint?: string
  when?: (v: Values) => boolean
}
type Edit = { table: string; title: string; values: Values; remove?: string }

// IMAP servers for the common providers, filled in from the address.
const providers: Record<string, string> = {
  'gmail.com': 'imap.gmail.com',
  'googlemail.com': 'imap.gmail.com',
  'icloud.com': 'imap.mail.me.com',
  'me.com': 'imap.mail.me.com',
  'mac.com': 'imap.mail.me.com',
}
const provider = (host: string) => (host.includes('gmail') ? 'Gmail' : host.includes('mail.me.com') ? 'iCloud' : host)
const smtp = (v: Values) => v.kind !== 'resend'

function fields(table: string, state: State): Field[] {
  const accounts = state.accounts.map((a): [number, string] => [a.id, a.email])
  return {
    accounts: [
      { key: 'email', label: 'Email' },
      { key: 'name', label: 'Name', hint: 'Optional display name' },
      { key: 'host', label: 'Server', hint: 'imap.example.com' },
      { key: 'port', label: 'Port', type: 'number' },
      { key: 'username', label: 'Username', hint: 'Same as email' },
      { key: 'password', label: 'Password', type: 'password', hint: 'Unchanged' },
      { key: 'notify', label: 'Notify about new mail', type: 'check' },
    ],
    transports: [
      { key: 'name', label: 'Name' },
      { key: 'kind', label: 'Type', options: [['smtp', 'SMTP'], ['resend', 'Resend API']] },
      { key: 'host', label: 'Server', hint: 'smtp.gmail.com', when: smtp },
      { key: 'port', label: 'Port', type: 'number', when: smtp },
      { key: 'username', label: 'Username', when: smtp },
      { key: 'secret', label: 'Password', type: 'password', hint: 'Unchanged', when: smtp },
      { key: 'secret', label: 'API key', type: 'password', hint: 'Unchanged', when: (v: Values) => !smtp(v) },
      { key: 'domain', label: 'Domain', hint: 'Verified sending domain', when: (v: Values) => !smtp(v) },
      { key: 'copy_to', label: 'Sent copy', options: [['', 'Don’t save'], ...accounts], when: smtp },
    ],
    identities: [
      { key: 'name', label: 'Name' },
      { key: 'email', label: 'Address' },
      { key: 'reply_to', label: 'Reply-to', hint: 'Optional' },
      { key: 'transport_id', label: 'Send via', options: state.transports.map((t): [number, string] => [t.id, t.name]) },
      { key: 'signature', label: 'Signature', type: 'area', hint: 'Optional' },
    ],
    vfolders: [
      { key: 'name', label: 'Name' },
      { key: 'recipients', label: 'Addresses', hint: 'alias@example.com, *@school.edu' },
      { key: 'account_id', label: 'Account', options: [['', 'All accounts'], ...accounts] },
      { key: 'query', label: 'Search', hint: 'Optional, e.g. from:github' },
      { key: 'color', label: 'Color', type: 'color' },
      { key: 'keep', label: 'Keep in inbox', type: 'check' },
    ],
    folders: [
      { key: 'name', label: 'Name' },
      { key: 'hidden', label: 'Hide from sidebar', type: 'check' },
    ],
  }[table] as Field[]
}

function Editor({ edit, state, done }: { edit: Edit; state: State; done: () => void }) {
  const [v, set] = useState(edit.values)
  const [error, warn] = useState('')
  const shown = fields(edit.table, state).filter((f) => !f.when || f.when(v))
  const url = 'settings/' + edit.table + (v.id ? '/' + v.id : '')
  const run = (action: Promise<unknown>) => action.then(done, (e: Error) => warn(e.message))
  function change(f: Field, raw: string | number) {
    const next = { ...v, [f.key]: f.type === 'number' ? Number(raw) || null : f.options && /^\d+$/.test(String(raw)) ? Number(raw) : raw }
    const host = providers[String(next.email).split('@')[1]?.toLowerCase()]
    if (edit.table === 'accounts' && f.key === 'email' && !v.id && host) next.host = host
    set(next)
  }
  const control = (f: Field) => {
    const common = { 'aria-label': f.label, value: v[f.key] ?? '', onChange: (e: { target: { value: string } }) => change(f, e.target.value) }
    if (f.options)
      return (
        <select {...common}>
          {f.options.map(([value, label]) => (
            <option key={value} value={value}>
              {label}
            </option>
          ))}
        </select>
      )
    if (f.type === 'area') return <textarea {...common} placeholder={f.hint} />
    const hint = f.key === 'name' && edit.table === 'folders' ? String(v.path) : f.hint
    return <input {...common} type={f.type || 'text'} placeholder={hint === 'Unchanged' && !v.id ? '' : hint} />
  }
  return (
    <form
      className={s.edit}
      onSubmit={(e) => {
        e.preventDefault()
        const body = Object.fromEntries(shown.map((f) => [f.key, v[f.key] ?? '']))
        run(api(url, v.id ? 'PUT' : 'POST', body))
      }}
    >
      <strong>{edit.title}</strong>
      <div className={s.criteria}>
        {shown
          .filter((f) => f.type !== 'check')
          .map((f) => (
            <label key={f.key + f.label}>
              {f.label}
              {control(f)}
            </label>
          ))}
      </div>
      {shown
        .filter((f) => f.type === 'check')
        .map((f) => (
          <label key={f.key} className={s.check}>
            <input type="checkbox" checked={!!v[f.key]} onChange={(e) => change(f, +e.target.checked)} />
            {f.label}
          </label>
        ))}
      {error && <small role="alert">{error}</small>}
      <footer>
        {edit.remove && (
          <button
            type="button"
            onClick={() =>
              edit.table === 'folders'
                ? run(api(url, 'PUT', { name: '' }))
                : confirm(edit.remove + '?') && run(api(url, 'DELETE'))
            }
          >
            {edit.remove}
          </button>
        )}
        <span />
        <button type="button" onClick={done}>
          Cancel
        </button>
        <button className={ui.primary}>Save</button>
      </footer>
    </form>
  )
}

export function Preferences({ state, changed, close }: { state: State; changed: () => void; close: () => void }) {
  const [tab, select] = useState('Accounts')
  const [edit, setEdit] = useState<Edit>()
  const save = (table: string, id: number, values: Values) => api(`settings/${table}/${id}`, 'PUT', values).then(changed)
  // Edit and move-up controls for one row of an ordered list.
  function controls(table: string, ids: number[], i: number, edit: Edit) {
    const up = () => {
      const next = [...ids]
      ;[next[i - 1], next[i]] = [next[i], next[i - 1]]
      api(`settings/${table}/order`, 'POST', next).then(changed)
    }
    return (
      <>
        {table !== 'transports' && <Action icon={I.ArrowUp} label="Move up" disabled={!i} onClick={up} />}
        <Action icon={I.Pencil} label={'Edit ' + edit.title} onClick={() => setEdit(edit)} />
      </>
    )
  }
  const add = (table: string, title: string, values: Values) => (
    <Action icon={I.Plus} label={title} onClick={() => setEdit({ table, title, values })} />
  )
  const ids = <T extends { id: number }>(list: T[]) => list.map((r) => r.id)
  return (
    <Modal title="Settings" close={close}>
      {edit ? (
        <Editor
          edit={edit}
          state={state}
          done={() => {
            setEdit(undefined)
            changed()
          }}
        />
      ) : (
        <>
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
                  {add('accounts', 'Add account', { port: 993, notify: 1 })}
                </div>
                {state.accounts.map((a, i) => (
                  <div key={a.id}>
                    <b className={ui.accountBadge} style={{ color: accountColors[i % accountColors.length] }}>
                      {String.fromCharCode(65 + i)}
                    </b>
                    <span>
                      {a.email}
                      <small>{a.status === 'error' ? a.error : a.name}</small>
                    </span>
                    <small>{a.status === 'error' ? 'Error' : a.status === 'syncing' ? 'Syncing…' : provider(a.host) + ' · IMAP'}</small>
                    {controls('accounts', ids(state.accounts), i, {
                      table: 'accounts',
                      title: a.email,
                      values: { ...a },
                      remove: 'Remove account',
                    })}
                  </div>
                ))}
              </>
            )}
            {tab === 'Identities' && (
              <>
                <div className={s.columns}>
                  Sending identity<small>Send via</small>
                  {add('identities', 'Add identity', { transport_id: state.transports[0]?.id })}
                </div>
                {state.identities.map((d, i) => (
                  <div key={d.id}>
                    <span>
                      {d.name}
                      <small>{d.email}</small>
                    </span>
                    <small>{d.transport}</small>
                    {controls('identities', ids(state.identities), i, {
                      table: 'identities',
                      title: d.email,
                      values: { ...d },
                      remove: 'Remove identity',
                    })}
                  </div>
                ))}
                <div className={s.columns}>
                  Transport<small>Type</small>
                  {add('transports', 'Add transport', { kind: 'smtp', port: 587 })}
                </div>
                {state.transports.map((t, i) => (
                  <div key={t.id}>
                    <span>
                      {t.name}
                      <small>{t.kind === 'resend' ? t.domain : t.host}</small>
                    </span>
                    <small>{t.kind === 'resend' ? 'Resend API' : 'SMTP'}</small>
                    {controls('transports', ids(state.transports), i, {
                      table: 'transports',
                      title: t.name,
                      values: { ...t },
                      remove: 'Remove transport',
                    })}
                  </div>
                ))}
              </>
            )}
            {tab === 'Folders' && (
              <>
                <div className={s.columns}>
                  Virtual folder<small>Keep in inbox</small>
                  {add('vfolders', 'Add virtual folder', {
                    color: folderColors[state.vfolders.length % folderColors.length],
                    keep: 0,
                  })}
                </div>
                {state.vfolders.map((f, i) => (
                  <label key={f.id}>
                    <I.Folder style={{ color: f.color || folderColors[i % folderColors.length] }} />
                    <span>
                      {f.name}
                      <small>{f.recipients || f.query}</small>
                    </span>
                    <input
                      aria-label={'Keep ' + f.name + ' in inbox'}
                      type="checkbox"
                      checked={!!f.keep}
                      onChange={() => save('vfolders', f.id, { keep: f.keep ? 0 : 1 })}
                    />
                    {controls('vfolders', ids(state.vfolders), i, {
                      table: 'vfolders',
                      title: f.name,
                      values: { ...f },
                      remove: 'Remove virtual folder',
                    })}
                  </label>
                ))}
                {state.accounts.map((a) => {
                  const own = state.folders.filter((f) => f.account_id === a.id)
                  return [
                    <div key={a.id} className={s.columns}>
                      {a.email}
                      <small>Shown</small>
                    </div>,
                    ...own.map((f, i) => (
                      <label key={'f' + f.id}>
                        <I.Folder />
                        <span>
                          {folderName(f)}
                          <small>{f.name ? f.path : ''}</small>
                        </span>
                        <input
                          aria-label={'Show ' + folderName(f)}
                          type="checkbox"
                          checked={!f.hidden}
                          onChange={() => save('folders', f.id, { hidden: f.hidden ? 0 : 1 })}
                        />
                        {controls('folders', ids(own), i, {
                          table: 'folders',
                          title: f.path,
                          values: { ...f },
                          remove: f.name ? 'Restore name' : undefined,
                        })}
                      </label>
                    )),
                  ]
                })}
              </>
            )}
          </div>
          <footer>
            <small>{tab === 'Accounts' ? 'Passwords are encrypted and never shown again' : ''}</small>
            <button className={ui.primary} onClick={close}>
              Done
            </button>
          </footer>
        </>
      )}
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
