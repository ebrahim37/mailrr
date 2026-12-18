import { lazy, Suspense, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import * as I from 'lucide-react'
import '@fontsource-variable/inter/index.css'
import {
  api,
  accountColors,
  folderColors,
  folderName,
  folderRoute,
  size as bytes,
  timeLabel,
  type Detail,
  type Draft as DraftData,
  type State,
  type Summary,
} from './api'
import s from './mail.module.css'
import type { DropdownProps, Items } from './Dropdown'
import { Action, Advanced, Preferences } from './Dialogs'
import { serverQuery } from './search'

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
const boxes = ['Inbox', 'Drafts', 'Sent', 'Archive', 'Spam', 'Trash']
const icons = [I.Inbox, I.FilePen, I.Send, I.Archive, I.ShieldAlert, I.Trash2, I.Star]
const letters = 'abcdefghijklmnopqrstuvwxyz'
const path = () => location.hash.slice(2) || 'inbox'
const narrow = () => matchMedia('(max-width:1050px)').matches
const palette = [
  ['#e6dcff', '#6941bd'],
  ['#d9edfd', '#236498'],
  ['#ffe0d0', '#984524'],
  ['#d6f3e8', '#167962'],
  ['#ebeaf1', '#545067'],
]
const states = { draft: 'Drafts', queued: 'Scheduled', sending: 'Sending', failed: 'Not sent', sent: 'Sent' }
type Page = { total: number; items: Summary[] }
type Patch = { unread?: boolean; star?: boolean; to?: string; delete?: boolean }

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
        .split(/\s+/)
        .filter(Boolean)
        .slice(0, 3)
        .map((w) => w[0])
        .join('')}
    </span>
  )
}

// Received HTML arrives sanitized and is shown in a sandbox without scripts. Same-origin access
// only lets the page size the frame to its content; links open in a new tab.
function Html({ html }: { html: string }) {
  return (
    <iframe
      className={s.html}
      title="Message"
      sandbox="allow-same-origin allow-popups allow-popups-to-escape-sandbox"
      srcDoc={
        '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; img-src * data:; style-src \'unsafe-inline\' *; font-src * data:">' +
        '<base target="_blank"><style>body{margin:0;font:14.5px/1.6 system-ui,sans-serif;color:#202027;overflow-wrap:anywhere}img{max-width:100%;height:auto}</style>' +
        html
      }
      onLoad={(e) => {
        const frame = e.currentTarget
        const doc = frame.contentDocument?.documentElement
        if (!doc) return
        const fit = () => (frame.style.height = doc.scrollHeight + 'px')
        new ResizeObserver(fit).observe(doc)
        fit()
      }}
    />
  )
}

function download(url: string, name: string) {
  const link = document.createElement('a')
  link.href = url
  link.download = name
  link.click()
}

export type Draft = { data: DraftData; mode: string; key: number }
function App() {
  const [state, setState] = useState<State>()
  const [page, setPage] = useState(0)
  const [list, setList] = useState<Page>()
  const [failed, fail] = useState('')
  const [detail, setDetail] = useState<Detail | null>()
  const [online, setOnline] = useState(true)
  const [tick, refresh] = useState(0)
  const [route, setRoute] = useState(path)
  const [view, setView] = useState(path().startsWith('messages/') ? 'inbox' : path())
  const [query, search] = useState('')
  const [size, setSize] = useState(pageSizes.includes(savedSize) ? savedSize : 10)
  const [scheduled, setScheduled] = useState(false)
  const [modal, setModal] = useState('')
  const [unread, filter] = useState(false)
  const [checked, check] = useState<number[]>([])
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
  const parts = view.split('/')
  const box = parts.at(-1)!
  const accounts = state?.accounts || []
  const account = parts[0] === 'accounts' ? accounts[letters.indexOf(parts[1])] : undefined
  const position = Object.fromEntries(accounts.map((a, i) => [a.id, i]))
  const folders = (a: number) =>
    (state?.folders || []).filter(
      (f, i, all) =>
        f.account_id === a && !f.hidden && all.findIndex((g) => g.account_id === a && folderRoute(g) === folderRoute(f)) === i,
    )
  const folder = account && folders(account.id).find((f) => folderRoute(f) === box)
  const vfolder = parts[0] === 'folders' ? state?.vfolders.find((v) => String(v.id) === box) : undefined
  const virtual = parts[0] === 'folders'
  const title = query
    ? 'Search'
    : virtual
      ? vfolder?.name || ''
      : folder
        ? folderName(folder)
        : box[0].toUpperCase() + box.slice(1)
  const params = new URLSearchParams()
  if (query) params.set('q', serverQuery(query))
  else if (virtual) params.set('vfolder', box)
  else if (folder && !folder.role) params.set('folder', String(folder.id))
  else params.set('view', box)
  if (account && !query) params.set('account', String(account.id))
  if (unread) params.set('unread', 'true')
  if (scheduled) params.set('scheduled', 'true')
  const id = route.startsWith('messages/') ? Number(route.slice(9)) : 0
  const start = page * size
  const rows = list?.items || []
  const total = list?.total || 0
  const pageIds = rows.map((m) => m.id)
  const selectedHere = pageIds.filter((key) => checked.includes(key)).length
  const range = !total
    ? '0 messages'
    : (rows.length === 1 ? start + 1 : start + 1 + '–' + (start + rows.length)) + ' of ' + total
  const shown = id || rows[0]?.id
  const m = detail && detail.id === shown ? detail : undefined
  const index = shown && pageIds.includes(shown) ? start + pageIds.indexOf(shown) : -1
  const ready = !!state && (!parts[0].startsWith('accounts') || !!account)

  useEffect(() => {
    api<State>('state').then(setState, () => setOnline(false))
  }, [tick])
  useEffect(() => {
    if (!ready) return
    let live = true
    api<Page>('messages?' + params + '&offset=' + start + '&limit=' + size).then(
      (p) => {
        if (!live) return
        if (!p.items.length && start) return setPage(Math.max(0, Math.ceil(p.total / size) - 1))
        setList(p)
        fail('')
      },
      (e: Error) => live && fail(e.message),
    )
    return () => {
      live = false
    }
  }, [String(params), start, size, tick, ready])
  useEffect(() => {
    if (!shown) return setDetail(undefined)
    let live = true
    api<Detail>('messages/' + shown).then(
      (d) => {
        if (!live) return
        setDetail(d)
        if (d.unread && d.id === id) act([d.id], { unread: false })
      },
      () => live && setDetail(null),
    )
    return () => {
      live = false
    }
  }, [shown, tick])
  // Live updates: the server announces every change; reconnects are automatic.
  useEffect(() => {
    const events = new EventSource('api/events')
    let timer = 0
    const reload = () => refresh((t) => t + 1)
    events.onmessage = () => {
      clearTimeout(timer)
      timer = setTimeout(reload, 250)
    }
    events.onerror = () => setOnline(false)
    events.onopen = () => {
      setOnline(true)
      reload()
    }
    const visible = () => document.visibilityState === 'visible' && reload()
    document.addEventListener('visibilitychange', visible)
    return () => {
      events.close()
      document.removeEventListener('visibilitychange', visible)
    }
  }, [])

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
  function toggleSelection(key: number) {
    check((ids) => (ids.includes(key) ? ids.filter((k) => k !== key) : [...ids, key]))
  }
  function applySearch(value: string) {
    setModal('')
    search(value)
    filter(false)
    setScheduled(false)
    resetList()
  }
  // Applies an action at once and reconciles with the server, which also rolls back failures.
  async function act(ids: number[], patch: Patch) {
    const local: Partial<Summary> = {}
    if (patch.unread !== undefined) local.unread = +patch.unread
    if (patch.star !== undefined) local.star = +patch.star
    const gone = !!(patch.to || patch.delete)
    setList(
      (l) =>
        l && {
          total: l.total - (gone ? l.items.filter((m) => ids.includes(m.id)).length : 0),
          items: gone ? l.items.filter((m) => !ids.includes(m.id)) : l.items.map((m) => (ids.includes(m.id) ? { ...m, ...local } : m)),
        },
    )
    setDetail((d) => (d && ids.includes(d.id) ? { ...d, ...local } : d))
    await api('messages', 'PATCH', { ids, ...patch }).catch((e: Error) => tell(e.message))
    refresh((t) => t + 1)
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
  function open(item: Summary) {
    navigate('messages/' + item.id)
  }
  // The neighbor of the open message, loading it from the next or previous page when needed.
  async function step(by: number) {
    const at = index + by
    const near = rows[at - start]
    if (near) return open(near)
    const next = await api<Page>('messages?' + params + '&offset=' + at + '&limit=1').catch(() => undefined)
    if (!next?.items[0]) return
    setPage(Math.floor(at / size))
    open(next.items[0])
  }
  useEffect(() => {
    const onHash = () => sync()
    addEventListener('hashchange', onHash)
    return () => removeEventListener('hashchange', onHash)
  }, [])
  useEffect(() => {
    if (!notice) return
    const timer = setTimeout(
      () => {
        tell('')
        if (sent) {
          hold(false)
          write(undefined)
        }
      },
      sent ? (state?.undo_seconds || 10) * 1000 : 5000,
    )
    return () => clearTimeout(timer)
  }, [notice, sent])
  async function compose(mode = 'New message', message?: Detail) {
    if (draft && !sent) {
      minimize(false)
      return show(false)
    }
    try {
      if (message?.state === 'failed') await api('drafts/' + message.id + '/cancel', 'POST')
      const data = await (mode === 'Edit draft' && message
        ? api<DraftData>('drafts/' + message.id)
        : api<DraftData>('drafts', 'POST', {
            source_id: message?.id,
            mode: mode.toLowerCase(),
            tz: new Date().getTimezoneOffset(),
          }))
      write({ mode, data, key: Date.now() })
      minimize(false)
      show(false)
      hold(false)
      tell('')
    } catch (e) {
      tell((e as Error).message)
    }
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
  function link(name: string, num: number, url = name.toLowerCase(), color?: string, icon?: I.LucideIcon) {
    const Icon = icon || (color ? I.Folder : icons[boxes.indexOf(name)] || I.Star)
    return (
      <button key={url} className={view === url && !query ? s.active : ''} onClick={() => mailbox(url)}>
        <Icon style={{ color }} />
        {name}
        <small>{num || ''}</small>
      </button>
    )
  }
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
  function star(item: Summary) {
    return (
      <button
        className={item.star ? s.gold : s.star}
        aria-label={item.star ? 'Unstar' : 'Star'}
        aria-pressed={!!item.star}
        onClick={() => {
          act([item.id], { star: !item.star })
          if (box === 'starred' && id === item.id) navigate(view)
        }}
      >
        <I.Star />
      </button>
    )
  }
  function actions(ids: number[]) {
    const items = [...rows, ...(m ? [m] : [])].filter((item) => ids.includes(item.id))
    const read = items.some((item) => item.unread)
    const owners = new Set(items.map((item) => item.account))
    const owner = owners.size === 1 ? [...owners][0] : null
    const trash = ['trash', 'spam'].includes(box) || (ids.length === 1 && m && ['Trash', 'Spam'].includes(m.box || ''))
    function apply(patch: Patch) {
      if (patch.delete && !confirm(`Delete ${ids.length > 1 ? ids.length + ' messages' : 'this message'} forever?`)) return
      act(ids, patch)
      check([])
      if (
        ids.includes(id) &&
        (patch.to || patch.delete || (unread && patch.unread === false) || (box === 'starred' && patch.star === false))
      )
        navigate(view)
    }
    const custom = owner ? folders(owner).filter((f) => !f.role) : []
    return (
      <>
        <Action icon={I.Archive} label="Archive" onClick={() => apply({ to: 'archive' })} />
        <Action icon={I.Trash2} label="Delete" onClick={() => apply(trash ? { delete: true } : { to: 'trash' })} />
        <i />
        <Action
          icon={read ? I.MailOpen : I.Mail}
          label={read ? 'Mark as read' : 'Mark as unread'}
          onClick={() => apply({ unread: !read })}
        />
        <Options
          label="Move to"
          icon={I.FolderInput}
          items={Object.fromEntries([
            ...['Inbox', 'Archive', 'Spam', 'Trash'].map((b) => [b, () => apply({ to: b.toLowerCase() })]),
            ...custom.map((f) => [folderName(f), () => apply({ to: String(f.id) })]),
          ])}
        />
        <Options
          label="More actions"
          icon={I.Ellipsis}
          items={{
            Star: () => apply({ star: true }),
            Unstar: () => apply({ star: false }),
            'Move to spam': () => apply({ to: 'spam' }),
          }}
        />
      </>
    )
  }
  const empty = !state
    ? 'Loading…'
    : !accounts.length && !query
      ? 'Add an account in Settings to see your mail'
      : failed || (list ? 'No messages' : 'Loading…')
  const label = m && (m.state ? states[m.state] : m.box || 'Inbox')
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
          {link('Inbox', state?.unread.inbox || 0)}
          {link('Starred', 0)}
          {link('Drafts', state?.drafts || 0)}
          {link('Sent', 0)}
          {!!accounts.length && <h3>Accounts</h3>}
          {accounts.map((a, i) => (
            <details key={a.id}>
              <summary title={a.error || a.email}>
                <b style={{ color: accountColors[i % accountColors.length] }}>{letters[i].toUpperCase()}</b>
                {a.name || a.email}
                <small>
                  {a.status === 'error' ? <I.CircleAlert aria-label={a.error || 'Error'} /> : state?.unread.accounts[a.id] || ''}
                </small>
                <I.ChevronRight />
              </summary>
              {folders(a.id).map((f) =>
                link(
                  folderName(f),
                  f.role === 'inbox' ? state?.unread.accounts[a.id] || 0 : 0,
                  'accounts/' + letters[i] + '/' + folderRoute(f),
                  undefined,
                  f.role ? undefined : I.Folder,
                ),
              )}
            </details>
          ))}
          {!!state?.vfolders.length && <h3>Virtual folders</h3>}
          {state?.vfolders.map((v, i) =>
            link(v.name, state.unread.vfolders[v.id] || 0, 'folders/' + v.id, v.color || folderColors[i % folderColors.length]),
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
          <small>{list ? total : ''}</small>
          <span />
          <Action icon={I.SlidersHorizontal} label="Advanced search" onClick={() => setModal('search')} />
        </header>
        {!online && (
          <div role="status" className={s.banner}>
            Can’t reach Mailrr. Reconnecting…
          </div>
        )}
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
            {total > size && (
              <>
                <button aria-label="Previous page" disabled={!start} onClick={() => changePage(page - 1)}>
                  <I.ChevronLeft />
                </button>
                <button
                  aria-label="Next page"
                  disabled={start + size >= total}
                  onClick={() => changePage(page + 1)}
                >
                  <I.ChevronRight />
                </button>
              </>
            )}
          </div>
        </div>
        {checked.length > 0 && (
          <div className={s.bulk} role="toolbar" aria-label="Selected messages">
            {checked.length < total && (
              <button onClick={() => api<number[]>('messages?' + params + '&ids=true').then(check, (e: Error) => tell(e.message))}>
                Select all {total}
              </button>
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
              data-selected={item.id === shown}
              data-checked={checked.includes(item.id)}
              data-unread={!!item.unread}
            >
              <button
                className={s.message}
                aria-current={item.id === shown}
                onClick={() => (checked.length ? toggleSelection(item.id) : open(item))}
              >
                <strong>{item.name || item.email || '(No sender)'}</strong>
                {item.thread > 1 && <small>{item.thread}</small>}
                <span />
                <time title={new Date(item.time).toLocaleString()}>{timeLabel(item.time)}</time>
                <div>{item.subject || '(No subject)'}</div>
                <p>{item.state && item.state !== 'sent' ? states[item.state] + ' · ' + item.snippet : item.snippet}</p>
              </button>
              <label>
                <Avatar name={item.name || item.email || '?'} />
                <input
                  type="checkbox"
                  aria-label={'Select ' + (item.name || item.email)}
                  checked={checked.includes(item.id)}
                  onChange={() => toggleSelection(item.id)}
                />
                {((!account && !virtual) || query) && item.account !== null && item.account in position && (
                  <em
                    title={accounts[position[item.account]].email}
                    style={{ background: accountColors[position[item.account] % accountColors.length] }}
                  />
                )}
              </label>
              <div className={s.flags}>
                {!!item.files && <I.Paperclip />}
                {star(item)}
              </div>
            </div>
          ))}
          {!rows.length && (
            <p className={s.empty}>
              {empty}
              {failed && <button onClick={() => refresh((t) => t + 1)}>Try again</button>}
            </p>
          )}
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
                {index + 1} of {total}
              </small>
              <button disabled={!index} aria-label="Previous message" onClick={() => step(-1)}>
                <I.ChevronUp />
              </button>
              <button disabled={index === total - 1} aria-label="Next message" onClick={() => step(1)}>
                <I.ChevronDown />
              </button>
            </>
          )}
        </header>
        {m ? (
          <article key={m.id}>
            <h2>
              {m.subject || '(No subject)'}
              <small>{label}</small>
              <span />
              {star(m)}
            </h2>
            {m.history.map((h) => (
              <details key={h.id} className={s.history}>
                <summary>
                  <Avatar name={h.name || h.email} />
                  <strong>{h.name || h.email}</strong>
                  <p>{h.snippet}</p>
                  <time title={new Date(h.time).toLocaleString()}>{timeLabel(h.time)}</time>
                </summary>
                <p>
                  {h.snippet} <a href={'#/messages/' + h.id}>Open</a>
                </p>
              </details>
            ))}
            <div className={s.sender}>
              <Avatar name={m.name || m.email} />
              <div>
                <strong>{m.name || m.email}</strong> <span>&lt;{m.email}&gt;</span>
                <details>
                  <summary>
                    To {m.to || 'me'} <I.ChevronDown />
                  </summary>
                  <div>
                    From {m.email}
                    <br />
                    To {m.to || m.received_by}
                    {m.cc && <div>Cc {m.cc}</div>}
                    {m.bcc && <div>Bcc {m.bcc}</div>}
                    <br />
                    {m.state ? 'Sent as ' + m.email : 'Received by ' + m.received_by}
                  </div>
                </details>
              </div>
              <time title={new Date(m.time).toLocaleString()}>{timeLabel(m.time)}</time>
              <Action icon={I.Reply} label="Quick reply" onClick={() => compose('Reply', m)} />
            </div>
            {(m.state === 'queued' || m.state === 'sending' || m.state === 'failed') && (
              <div className={s.banner}>
                {m.state === 'failed'
                  ? 'Not sent: ' + m.error
                  : m.state === 'sending'
                    ? 'Sending…'
                    : m.error
                      ? 'Retrying: ' + m.error
                      : 'Scheduled for ' + new Date(m.scheduled!).toLocaleString()}
                {m.state === 'queued' && (
                  <button
                    onClick={() =>
                      api('drafts/' + m.id + '/cancel', 'POST').then(
                        () => {
                          tell('Returned to Drafts')
                          mailbox('drafts')
                        },
                        (e: Error) => tell(e.message),
                      )
                    }
                  >
                    Cancel send
                  </button>
                )}
              </div>
            )}
            {m.text != null ? <div className={s.body}>{m.text}</div> : <Html html={m.html || ''} />}
            {m.attachments.length > 0 && (
              <>
                <h4>
                  <I.Paperclip />
                  {m.attachments.length} attachment{m.attachments.length > 1 ? 's' : ''}
                </h4>
                <div className={s.files}>
                  {m.attachments.map((file) => {
                    const image = /^image\/(png|jpeg|gif|webp)$/.test(file.type)
                    const Icon = image ? I.FileImage : /zip|compressed|tar/.test(file.type) ? I.FileArchive : I.FileText
                    return (
                      <button key={file.id} onClick={() => download(file.url, file.name)}>
                        {image && <img src={file.url} width="240" height="112" alt="" />}
                        <div>
                          <Icon color={Icon === I.FileArchive ? '#9564e8' : '#e55954'} />
                          <div>
                            {file.name}
                            <small>{bytes(file.size)}</small>
                          </div>
                          <I.Download />
                        </div>
                      </button>
                    )
                  })}
                </div>
              </>
            )}
            <footer>
              {m.state === 'draft' || m.state === 'failed' ? (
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
          <p className={s.empty}>
            {id ? (detail === null ? 'Message unavailable' : 'Loading…') : rows.length ? '' : 'No message selected'}
          </p>
        )}
      </section>
      {modal === 'search' && (
        <Advanced query={query} accounts={accounts} apply={applySearch} close={() => setModal('')} />
      )}
      {modal === 'settings' && state && (
        <Preferences state={state} changed={() => refresh((t) => t + 1)} close={() => setModal('')} />
      )}
      {draft && (
        <Suspense>
          <div key={draft.key} hidden={sent} style={{ position: 'fixed' }}>
            <Compose
              draft={draft}
              identities={state?.identities || []}
              mini={mini}
              minimize={() => minimize(!mini)}
              close={() => {
                write(undefined)
                refresh((t) => t + 1)
              }}
              send={(later) => {
                tell(later ? 'Message scheduled' : 'Message sent')
                hold(true)
                refresh((t) => t + 1)
              }}
            />
          </div>
        </Suspense>
      )}
      {notice && (
        <div role="status" className={s.toast}>
          {notice}
          {sent && draft && (
            <button
              onClick={() =>
                api('drafts/' + draft.data.id + '/cancel', 'POST').then(
                  () => {
                    hold(false)
                    tell('')
                    refresh((t) => t + 1)
                  },
                  (e: Error) => {
                    hold(false)
                    write(undefined)
                    tell(e.message)
                  },
                )
              }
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
