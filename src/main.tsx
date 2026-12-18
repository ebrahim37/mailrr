import { lazy, Suspense, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import * as I from 'lucide-react'
import '@fontsource-variable/inter/index.css'
import {
  accountColors,
  folderColors,
  messages,
  timeLabel,
  accounts,
  aliases,
  folders,
  boxes,
  type Message,
} from './messages'
import s from './mail.module.css'
import type { DropdownProps, Items } from './Dropdown'
import { Action, Advanced, Preferences } from './Dialogs'
import { matches, parseQuery } from './search'

// Storage can be disabled. Preferences then stay in memory.
function preference(key: string, value?: string) {
  try {
    if (value === undefined) return localStorage.getItem('mailrr.' + key)
    localStorage.setItem('mailrr.' + key, value)
  } catch {}
}
const savedTheme = preference('theme')
const initialTheme = savedTheme === 'dark' || savedTheme === 'light' ? savedTheme : 'system'
document.documentElement.dataset.theme = initialTheme
const pageSizes = [5, 10, 25, 50]
const savedSize = Number(preference('pageSize'))

const Compose = lazy(() => import('./Compose'))
// Base UI is a third of the bundle and only needed once a menu opens: fetch it right away, off the critical path.
const dropdown = import('./Dropdown')
const LazyDropdown = lazy(() => dropdown)
const icons = [I.Inbox, I.FilePen, I.Send, I.Archive, I.ShieldAlert, I.Trash2, I.Star]
const path = () => location.hash.slice(2) || 'inbox'
const narrow = () => matchMedia('(max-width:1050px)').matches
const palette = [
  ['#e6dcff', '#6941bd'],
  ['#d9edfd', '#236498'],
  ['#ffe0d0', '#984524'],
  ['#d6f3e8', '#167962'],
  ['#ebeaf1', '#545067'],
]

function Dropdown(props: DropdownProps) {
  return (
    <Suspense fallback={<button {...props.trigger} />}>
      <LazyDropdown {...props} />
    </Suspense>
  )
}
function Options({ label, icon: Icon, items }: { label: string; icon: I.LucideIcon; items: Items }) {
  return <Dropdown trigger={{ title: label, 'aria-label': label, children: <Icon /> }} items={items} />
}
function Avatar({ name }: { name: string }) {
  const hash = Array.from(name).reduce((value, c) => (value * 31 + c.charCodeAt(0)) >>> 0, 0)
  const [background, color] = palette[hash % palette.length]
  return (
    <span className={s.avatar} style={{ background, color }}>
      {name
        .split(' ')
        .map((w) => w[0])
        .join('')}
    </span>
  )
}
export type Draft = { mode: string; message?: Message; key: number }
function App() {
  const [mail, setMail] = useState(messages)
  const [route, setRoute] = useState(path)
  const [view, setView] = useState(path().startsWith('messages/') ? 'inbox' : path())
  const [query, search] = useState('')
  const [page, setPage] = useState(0)
  const [size, setSize] = useState(pageSizes.includes(savedSize) ? savedSize : 10)
  const [scheduled, setScheduled] = useState(false)
  const [keep, setKeep] = useState<string[]>([])
  const [modal, setModal] = useState('')
  const [pending, queue] = useState('')
  const [unread, filter] = useState(false)
  const [checked, check] = useState<string[]>([])
  const [theme, setTheme] = useState<string>(initialTheme)
  useEffect(() => {
    preference('theme', theme)
    preference('pageSize', String(size))
  }, [theme, size])
  const [collapsed, collapse] = useState(false)
  const [drawer, show] = useState(false)
  const [draft, write] = useState<Draft>()
  const [mini, minimize] = useState(false)
  const [notice, tell] = useState('')
  const [sent, hold] = useState(false)
  const fields = parseQuery(query)
  const parts = view.split('/')
  const box = parts.at(-1)!
  const account = parts[0] === 'accounts' ? parts[1].charCodeAt(0) - 97 : -1
  const virtual = parts[0] === 'folders'
  const title = query
    ? 'Search'
    : virtual
      ? folders[box as keyof typeof folders]
      : box[0].toUpperCase() + box.slice(1)
  const id = route.startsWith('messages/') ? route.slice(9) : ''
  const list = mail.filter((m) => {
    const folder = (m.box || 'Inbox').toLowerCase()

    if (unread && !m.unread) return false
    if (query) return matches(m, fields)
    if (box === 'sent' && scheduled && !m.scheduled) return false
    if (virtual) return m.folder === box && folder === 'inbox'
    if (box === 'starred') return m.star && folder !== 'trash'
    return (
      (account < 0 || m.account === account) &&
      folder === box &&
      !(m.folder && !keep.includes(m.folder) && folder === 'inbox')
    )
  })
  const selected = list.findIndex((m) => m.id === id)
  const start =
    selected >= 0
      ? Math.floor(selected / size) * size
      : Math.max(0, Math.min(page, Math.ceil(list.length / size) - 1)) * size
  const rows = list.slice(start, start + size)
  const pageIds = rows.map((m) => m.id)
  const selectedHere = pageIds.filter((key) => checked.includes(key)).length
  const range = !list.length
    ? '0 messages'
    : (rows.length === 1 ? start + 1 : start + 1 + '–' + (start + rows.length)) + ' of ' + list.length
  const current = mail.find((m) => m.id === id) || (!id ? rows[0] : undefined)
  function changePage(n: number) {
    setPage(n)
    if (id) {
      history.replaceState(null, '', '#/' + view)
      setRoute(view)
    }
  }
  function resetList() {
    setPage(0)
    navigate(view)
  }
  function toggleSelection(key: string) {
    check((ids) => (ids.includes(key) ? ids.filter((k) => k !== key) : [...ids, key]))
  }
  function applySearch(value: string) {
    setModal('')
    search(value)
    filter(false)
    setScheduled(false)
    resetList()
  }
  const index = current ? list.indexOf(current) : -1
  function update(ids: string[], patch: Partial<Message>) {
    setMail((old) => old.map((m) => (ids.includes(m.id) ? { ...m, ...patch } : m)))
  }
  function sync(url = path()) {
    setRoute(url)
    check([])
    if (!url.startsWith('messages/')) setView(url)
  }
  function navigate(url: string) {
    location.hash = '/' + url
    sync(url)
    show(false)
  }
  function mailbox(url: string) {
    search('')
    filter(false)
    setPage(0)
    setScheduled(false)
    navigate(url)
  }
  function open(m: Message) {
    setPage(Math.floor(list.indexOf(m) / size))
    navigate('messages/' + m.id)
    update([m.id], { unread: false })
  }
  useEffect(() => {
    const onHash = () => sync()
    if (id) update([id], { unread: false })
    addEventListener('hashchange', onHash)
    return () => removeEventListener('hashchange', onHash)
  }, [])
  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(() => {
      tell('')
      if (sent) {
        if (draft?.mode === 'Edit draft' && !pending)
          setMail((old) => old.filter((item) => item.id !== draft.message?.id))
        queue('')
        hold(false)
        write(undefined)
      }
    }, 5000)
    return () => clearTimeout(timer)
  }, [notice, sent, draft, pending])
  function compose(mode = 'New message', message?: Message) {
    if (!draft || sent) write({ mode, message, key: Date.now() })
    minimize(false)
    show(false)
    hold(false)
    tell('')
  }
  useEffect(() => {
    function key(e: KeyboardEvent) {
      if (e.key !== 'Escape' || modal || (draft && !mini) || e.defaultPrevented) return
      if (drawer) return show(false)
      if ((e.target as HTMLElement).closest('input,textarea,select,[contenteditable]')) return
      check([])
      if (id) navigate(view)
    }
    addEventListener('keydown', key)
    return () => removeEventListener('keydown', key)
  })
  function link(name: string, num: number, url = name.toLowerCase(), color?: string) {
    const Icon = color ? I.Folder : icons[boxes.indexOf(name)] || I.Star
    return (
      <button key={url} className={view === url && !query ? s.active : ''} onClick={() => mailbox(url)}>
        <Icon style={{ color }} />
        {name}
        <small>{num || ''}</small>
      </button>
    )
  }
  const count = (a = -1) =>
    mail.filter(
      (m) => (a < 0 || a === m.account) && !m.box && (!m.folder || keep.includes(m.folder)) && m.unread,
    ).length
  const pill = (label: string, pressed: boolean, apply: () => void) => (
    <button
      aria-pressed={pressed}
      onClick={() => {
        apply()
        resetList()
      }}
    >
      {label}
    </button>
  )
  function star(m: Message) {
    return (
      <button
        className={m.star ? s.gold : s.star}
        aria-label={m.star ? 'Unstar' : 'Star'}
        aria-pressed={!!m.star}
        onClick={() => {
          update([m.id], { star: !m.star })
          if (box === 'starred' && id === m.id) navigate(view)
        }}
      >
        <I.Star />
      </button>
    )
  }
  function actions(ids: string[]) {
    const read = mail.some((m) => ids.includes(m.id) && m.unread)
    function apply(patch: Partial<Message>) {
      update(ids, patch)
      check([])
      if (
        ids.includes(id) &&
        (patch.box || (unread && patch.unread === false) || (box === 'starred' && patch.star === false))
      )
        navigate(view)
    }
    return (
      <>
        <Action icon={I.Archive} label="Archive" onClick={() => apply({ box: 'Archive' })} />
        <Action icon={I.Trash2} label="Delete" onClick={() => apply({ box: 'Trash' })} />
        <i />
        <Action
          icon={read ? I.MailOpen : I.Mail}
          label={read ? 'Mark as read' : 'Mark as unread'}
          onClick={() => apply({ unread: !read })}
        />
        <Options
          label="Move to"
          icon={I.FolderInput}
          items={Object.fromEntries(
            ['Inbox', 'Archive', 'Spam', 'Trash'].map((b) => [b, () => apply({ box: b })]),
          )}
        />
        <Options
          label="More actions"
          icon={I.Ellipsis}
          items={{
            Star: () => apply({ star: true }),
            Unstar: () => apply({ star: false }),
            'Move to spam': () => apply({ box: 'Spam' }),
          }}
        />
      </>
    )
  }
  const m = current
  return (
    <main
      data-composing={!!draft && !mini && !sent}
      className={[s.app, collapsed ? s.collapsed : '', drawer ? s.drawer : '', id ? s.reading : ''].join(' ')}
    >
      {drawer && <button className={s.scrim} aria-label="Close navigation" onClick={() => show(false)} />}
      <aside>
        <header>
          <a href="#/inbox" aria-label="Mailrr unified inbox" onClick={() => mailbox('inbox')}>
            <img src="./favicon.svg" width="28" height="28" alt="" />
            Mailrr
          </a>
          <span />
          <Action
            icon={I.PanelLeft}
            label="Collapse sidebar"
            onClick={() => (narrow() ? show(false) : collapse(true))}
          />
        </header>
        <button className={s.primary} onClick={() => compose()}>
          <I.SquarePen />
          Compose
        </button>
        <nav>
          {link('Inbox', count())}
          {link('Starred', 0)}
          {link('Drafts', mail.filter((m) => m.box === 'Drafts').length)}
          {link('Sent', 0)}
          <h3>Accounts</h3>
          {accounts.map((email, i) => (
            <details key={email}>
              <summary>
                <b style={{ color: accountColors[i] }}>{'ABC'[i]}</b>
                {email}
                <small>{count(i) || ''}</small>
                <I.ChevronRight />
              </summary>
              {boxes.map((b) =>
                link(b, b === 'Inbox' ? count(i) : 0, 'accounts/' + 'abc'[i] + '/' + b.toLowerCase()),
              )}
            </details>
          ))}
          <h3>Virtual folders</h3>
          {Object.entries(folders).map(([key, name], i) =>
            link(
              name,
              mail.filter((m) => m.folder === key && !m.box && m.unread).length,
              'folders/' + key,
              folderColors[i],
            ),
          )}
        </nav>
        <footer>
          <button onClick={() => setModal('settings')}>
            <I.Settings />
            Settings
          </button>
          <div className={s.themes}>
            {Object.entries({ system: I.Monitor, light: I.Sun, dark: I.Moon }).map(([key, icon]) => (
              <Action
                key={key}
                icon={icon}
                label={key + ' theme'}
                className={key === theme ? s.active : ''}
                onClick={() => {
                  document.documentElement.dataset.theme = key
                  setTheme(key)
                }}
              />
            ))}
          </div>
        </footer>
      </aside>
      <section className={s.list} inert={drawer}>
        <header>
          <button
            className={s.toggle}
            aria-label="Show navigation"
            onClick={() => (narrow() ? show(true) : collapse(false))}
          >
            <I.Menu />
          </button>
          <h1>{title}</h1>
          <small>{list.length}</small>
          <span />
          <Action icon={I.SlidersHorizontal} label="Advanced search" onClick={() => setModal('search')} />
        </header>
        <label className={s.search}>
          <I.Search />
          <input
            type="search"
            aria-label="Search mail"
            placeholder="Search mail"
            value={query}
            onChange={(e) => applySearch(e.target.value)}
          />
        </label>
        <div className={s.filters}>
          <input
            type="checkbox"
            aria-label="Select page"
            ref={(el) => {
              if (el) el.indeterminate = selectedHere > 0 && selectedHere < rows.length
            }}
            checked={!!rows.length && selectedHere === rows.length}
            onChange={(e) =>
              check(
                e.target.checked
                  ? [...new Set([...checked, ...pageIds])]
                  : checked.filter((key) => !pageIds.includes(key)),
              )
            }
          />
          {checked.length ? (
            <>
              <strong role="status">{checked.length} selected</strong>
              <Action icon={I.X} label="Clear selection" onClick={() => check([])} />
            </>
          ) : (
            <>
              {pill('All', !unread && !scheduled, () => {
                filter(false)
                setScheduled(false)
              })}
              {box === 'sent' && !query
                ? pill('Scheduled', scheduled, () => setScheduled(true))
                : pill('Unread', unread, () => filter(true))}
            </>
          )}
          <span />
          <div className={s.pager}>
            <Dropdown
              align="end"
              trigger={{
                className: s.range,
                title: 'Messages per page',
                children: (
                  <>
                    {range} <I.ChevronDown />
                  </>
                ),
              }}
              title="Messages per page"
              value={size}
              options={pageSizes}
              choose={(n) => {
                setPage(Math.floor(start / n))
                setSize(n)
              }}
            />
            {list.length > size && (
              <>
                <button
                  aria-label="Previous page"
                  disabled={!start}
                  onClick={() => changePage(start / size - 1)}
                >
                  <I.ChevronLeft />
                </button>
                <button
                  aria-label="Next page"
                  disabled={start + size >= list.length}
                  onClick={() => changePage(start / size + 1)}
                >
                  <I.ChevronRight />
                </button>
              </>
            )}
          </div>
        </div>
        {checked.length > 0 && (
          <div className={s.bulk} role="toolbar" aria-label="Selected messages">
            {checked.length < list.length && (
              <button onClick={() => check(list.map((item) => item.id))}>Select all {list.length}</button>
            )}
            <span />
            {actions(checked)}
          </div>
        )}
        <div
          data-selecting={!!checked.length}
          className={s.scroll}
          key={view + query + unread + scheduled + start}
        >
          {rows.map((item) => (
            <div
              key={item.id}
              className={s.row}
              data-selected={item === m}
              data-checked={checked.includes(item.id)}
              data-unread={!!item.unread}
            >
              <button
                className={s.message}
                aria-current={item === m}
                onClick={() => (checked.length ? toggleSelection(item.id) : open(item))}
              >
                <strong>{item.name}</strong>
                {item.previous && <small>2</small>}
                <span />
                <time title={item.time.toLocaleString()}>{timeLabel(item.time)}</time>
                <div>{item.subject}</div>
                <p>{item.body.replace(/^(Hey|Hi) Ebrahim,\s*/, '')}</p>
              </button>
              <label>
                <Avatar name={item.name} />
                <input
                  type="checkbox"
                  aria-label={'Select ' + item.name}
                  checked={checked.includes(item.id)}
                  onChange={() => toggleSelection(item.id)}
                />
                {((account < 0 && !virtual) || query) && (
                  <em title={accounts[item.account]} style={{ background: accountColors[item.account] }} />
                )}
              </label>
              <div className={s.flags}>
                {item.files && <I.Paperclip />}
                {star(item)}
              </div>
            </div>
          ))}
          {!list.length && <p className={s.empty}>No messages</p>}
        </div>
        <button className={s.fab + ' ' + s.primary} aria-label="Compose" onClick={() => compose()}>
          <I.SquarePen />
        </button>
      </section>
      <section className={s.reader} inert={drawer}>
        <header>
          <button className={s.back} aria-label="Back to mailbox" onClick={() => navigate(view)}>
            <I.ArrowLeft />
          </button>
          {m && actions([m.id])}
          <span />
          {index >= 0 && (
            <>
              <small>
                {index + 1} of {list.length}
              </small>
              <button disabled={!index} aria-label="Previous message" onClick={() => open(list[index - 1])}>
                <I.ChevronUp />
              </button>
              <button
                disabled={index === list.length - 1}
                aria-label="Next message"
                onClick={() => open(list[index + 1])}
              >
                <I.ChevronDown />
              </button>
            </>
          )}
        </header>
        {m ? (
          <article key={m.id}>
            <h2>
              {m.subject}
              <small>{m.scheduled ? 'Scheduled' : m.box || 'Inbox'}</small>
              <span />
              {star(m)}
            </h2>
            {m.previous && (
              <details className={s.history}>
                <summary>
                  <Avatar name="Ebrahim" />
                  <strong>Me</strong>
                  <p>{m.previous}</p>
                  <time>9:15 AM</time>
                </summary>
                <p>{m.previous}</p>
              </details>
            )}
            <div className={s.sender}>
              <Avatar name={m.name} />
              <div>
                <strong>{m.name}</strong> <span>&lt;{m.email}&gt;</span>
                <details>
                  <summary>
                    To {m.to || (m.folder ? aliases[m.folder] : 'me')} <I.ChevronDown />
                  </summary>
                  <div>
                    From {m.email}
                    <br />
                    To {m.to || (m.folder ? aliases[m.folder] : accounts[m.account])}
                    {m.cc && <div>Cc {m.cc}</div>}
                    <br />
                    {m.to ? 'Sent as ' + m.email : 'Received by ' + accounts[m.account]}
                  </div>
                </details>
              </div>
              <time title={m.time.toLocaleString()}>{timeLabel(m.time)}</time>
              <Action icon={I.Reply} label="Quick reply" onClick={() => compose('Reply', m)} />
            </div>
            {m.scheduled && (
              <div className={s.banner}>
                Scheduled for {m.scheduled.toLocaleString()}
                <button
                  onClick={() => {
                    update([m.id], { scheduled: undefined, box: 'Drafts', time: new Date() })
                    tell('Returned to Drafts')
                    mailbox('drafts')
                  }}
                >
                  Cancel send
                </button>
              </div>
            )}
            <div className={s.body}>{m.body}</div>
            {m.files && (
              <>
                <h4>
                  <I.Paperclip />
                  {m.files.length} attachment{m.files.length > 1 ? 's' : ''}
                </h4>
                <div className={s.files}>
                  {m.files.map((file, i) => (
                    <button key={file} onClick={() => tell('Attachment preview only')}>
                      <img src={i ? './logo.svg' : './guide.svg'} width="240" height="112" alt="" />
                      <div>
                        {i ? <I.FileArchive color="#9564e8" /> : <I.FileText color="#e55954" />}
                        <div>
                          {file}
                          <small>{i ? '1.8' : '4.2'} MB</small>
                        </div>
                        <I.Download />
                      </div>
                    </button>
                  ))}
                </div>
              </>
            )}
            <footer>
              {m.to && m.box === 'Drafts' ? (
                <button onClick={() => compose('Edit draft', m)}>
                  <I.FilePen />
                  Edit draft
                </button>
              ) : (
                Object.entries({ Reply: I.Reply, 'Reply all': I.ReplyAll, Forward: I.Forward }).map(
                  ([mode, Icon]) => (
                    <button key={mode} onClick={() => compose(mode, m)}>
                      <Icon />
                      {mode}
                    </button>
                  ),
                )
              )}
            </footer>
          </article>
        ) : (
          <p className={s.empty}>{id ? 'Message unavailable' : 'No message selected'}</p>
        )}
      </section>
      {modal === 'search' && <Advanced query={query} apply={applySearch} close={() => setModal('')} />}
      {modal === 'settings' && (
        <Preferences
          close={() => setModal('')}
          keep={keep}
          toggle={(key) => {
            setKeep(keep.includes(key) ? keep.filter((k) => k !== key) : [...keep, key])
            check([])
          }}
        />
      )}
      {draft && (
        <Suspense>
          <div key={draft.key} hidden={sent} style={{ position: 'fixed' }}>
            <Compose
              draft={draft}
              mini={mini}
              minimize={() => minimize(!mini)}
              close={() => write(undefined)}
              send={(scheduled) => {
                if (scheduled) {
                  setMail((old) => [scheduled, ...old.filter((item) => item.id !== scheduled.id)])
                  queue(scheduled.id)
                } else queue('')
                tell(scheduled ? 'Message scheduled' : 'Message sent')
                hold(true)
              }}
            />
          </div>
        </Suspense>
      )}
      {notice && (
        <div role="status" className={s.toast}>
          {notice}
          {sent && (
            <button
              onClick={() => {
                if (pending) {
                  setMail((old) => old.filter((m) => m.id !== pending))
                  if (id === pending) navigate(view)
                }
                queue('')
                hold(false)
                tell('')
              }}
            >
              Undo
            </button>
          )}
        </div>
      )}
    </main>
  )
}
createRoot(document.getElementById('root')!).render(<App />)
