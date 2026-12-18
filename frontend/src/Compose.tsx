import { useState, useEffect, useRef } from 'react'
import { EditorContent, useEditor } from '@tiptap/react'
import StarterKit from '@tiptap/starter-kit'
import Image from '@tiptap/extension-image'
import * as I from 'lucide-react'
import { api, type Attachment, type Identity } from './api'
import { Action, Schedule } from './Dialogs'
import type { Draft } from './main'
import s from './compose.module.css'
import ui from './mail.module.css'

type Contact = { name: string; email: string }
type Props = {
  draft: Draft
  identities: Identity[]
  mini: boolean
  minimize: () => void
  close: () => void
  send: (later: boolean) => void
}
function Recipient({
  label,
  value,
  change,
}: {
  label: string
  value: string
  change: (value: string) => void
}) {
  const [focus, setFocus] = useState(false)
  const [active, highlight] = useState(0)
  const last = value.split(/[,;]/).at(-1)!.trim().toLowerCase()
  const [matches, suggest] = useState<Contact[]>([])
  useEffect(() => {
    if (!last) return suggest([])
    const timer = setTimeout(
      () =>
        api<Contact[]>('contacts?q=' + encodeURIComponent(last)).then(
          (found) => suggest(found.filter((c) => c.email !== last)),
          () => suggest([]),
        ),
      150,
    )
    return () => clearTimeout(timer)
  }, [last])
  function choose(email: string) {
    change(
      value.slice(0, Math.max(value.lastIndexOf(','), value.lastIndexOf(';')) + 1).trim() +
        (value.includes(',') || value.includes(';') ? ' ' : '') +
        email +
        ', ',
    )
    highlight(0)
  }
  return (
    <div className={s.address}>
      <input
        role="combobox"
        aria-label={label}
        aria-expanded={focus && !!matches.length}
        aria-controls={label}
        aria-activedescendant={matches[active] ? label + active : undefined}
        autoFocus={label === 'To' && !value}
        value={value}
        onFocus={() => setFocus(true)}
        onBlur={() => {
          setFocus(false)
          change(value.replace(/[,;]\s*$/, ''))
        }}
        onChange={(e) => {
          setFocus(true)
          change(e.target.value)
          highlight(0)
        }}
        onKeyDown={(e) => {
          if (matches.length && focus) {
            if (e.key === 'Escape') {
              e.stopPropagation()
              setFocus(false)
            }
            if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
              e.preventDefault()
              highlight((active + (e.key === 'ArrowDown' ? 1 : -1) + matches.length) % matches.length)
            }
            if (e.key === 'Enter') {
              e.preventDefault()
              choose(matches[active].email)
            }
          }
        }}
      />
      {focus && !!matches.length && (
        <div role="listbox" id={label} className={s.suggest}>
          {matches.map((m, i) => (
            <button
              role="option"
              key={m.email}
              id={label + i}
              aria-selected={i === active}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(m.email)}
            >
              {m.name || m.email}
              <small>{m.email}</small>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
export default function Compose({ draft: { mode, data }, identities, mini, minimize, close, send }: Props) {
  const [identity, setIdentity] = useState<number | undefined>(data.identity_id ?? identities[0]?.id)
  const sender = identities.find((i) => i.id === identity)
  const custom = sender?.kind === 'resend'
  const [local, setLocal] = useState((data.from_email || sender?.email || '').split('@')[0])
  const email = custom ? local + '@' + sender.domain : sender?.email || ''
  const [name, rename] = useState(data.from_name || sender?.name || '')
  const [to, setTo] = useState(data.to)
  const [cc, setCc] = useState(data.cc)
  const [bcc, setBcc] = useState(data.bcc)
  const [copy, show] = useState(!!(cc || bcc))
  const [subject, title] = useState(data.subject)
  const [html, setHtml] = useState(data.html)
  const [files, attach] = useState<Attachment[]>(data.attachments)
  const [signature, sign] = useState(!!data.signed)
  const [large, expand] = useState(false)
  const [tab, switchTab] = useState('Write')
  const [error, warn] = useState('')
  const panel = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const viewport = window.visualViewport
    function fit() {
      if (!viewport || !panel.current) return
      panel.current.style.setProperty('--available', viewport.height + 'px')
      panel.current.style.setProperty('--viewport-top', viewport.offsetTop + 'px')
    }
    fit()
    for (const type of ['resize', 'scroll']) viewport?.addEventListener(type, fit)
    return () => {
      for (const type of ['resize', 'scroll']) viewport?.removeEventListener(type, fit)
    }
  }, [])
  const [schedule, pick] = useState(false)
  const file = useRef<HTMLInputElement>(null)
  // Uploads files to the draft; pasted or dropped images are placed inline in the text.
  async function upload(list: File[], inline = false) {
    const form = new FormData()
    for (const f of list) form.append('file', f)
    try {
      const added = await api<Attachment[]>('drafts/' + data.id + '/attachments', 'POST', form)
      attach((old) => [...old, ...added])
      if (inline) for (const a of added) editor?.chain().focus().setImage({ src: a.url, alt: a.name }).run()
    } catch (e) {
      warn((e as Error).message)
    }
  }
  const images = (list?: FileList | null) => Array.from(list || []).filter((f) => f.type.startsWith('image/'))
  const editor = useEditor({
    extensions: [StarterKit.configure({ link: false }), Image],
    content: data.html,
    autofocus: data.to ? 'start' : false,
    editorProps: {
      attributes: { 'aria-label': 'Message body', role: 'textbox' },
      handlePaste: (_, e) => !!images(e.clipboardData?.files).length && (upload(images(e.clipboardData?.files), true), true),
      handleDrop: (_, e) => !!images(e.dataTransfer?.files).length && (upload(images(e.dataTransfer?.files), true), true),
    },
    onUpdate: ({ editor }) => setHtml(editor.getHTML()),
  })
  // Saved shortly after each change. Raw HTML is stored exactly as typed.
  const fields = { identity_id: identity, from_name: name, from_email: email, to, cc, bcc, subject, html, signed: signature }
  const json = JSON.stringify(fields)
  const saved = useRef(json)
  const [saving, save] = useState(false)
  async function flush() {
    if (json !== saved.current) await api('drafts/' + data.id, 'PUT', fields)
    saved.current = json
    save(false)
  }
  useEffect(() => {
    if (json === saved.current) return
    save(true)
    const t = setTimeout(() => flush().catch((e: Error) => warn(e.message)), 800)
    return () => clearTimeout(t)
  }, [json])
  function changeTab(next: string) {
    if (next === 'Write') editor?.commands.setContent(html, { emitUpdate: false })
    switchTab(next)
  }
  async function deliver(at?: number) {
    try {
      await flush()
      await api('drafts/' + data.id + '/send', 'POST', at ? { at } : {})
      send(!!at)
    } catch (e) {
      warn((e as Error).message)
    }
  }
  function check(later = false) {
    const addresses = (to + ',' + cc + ',' + bcc)
      .split(/[,;]/)
      .map((v) => v.trim())
      .filter(Boolean)
    if (!sender) return warn('Add a sending identity in Settings.')
    if (!to.trim() || !addresses.length || addresses.some((a) => !/^(.*<)?\S+@[^@\s]+\.[^\s>]+>?$/.test(a)))
      return warn('Enter valid recipients separated by commas.')
    if (custom && !/^[\w.+-]+$/.test(local)) return warn('Check the sender address.')
    warn('')
    if (later) pick(true)
    else deliver()
  }
  const sig = signature && sender?.signature ? '-- \n' + sender.signature.replace(/<[^>]+>/g, '') : ''
  const empty = !to && !cc && !bcc && !subject && !files.length && !editor?.getText().trim()
  const discard = () => api('drafts/' + data.id, 'DELETE').then(close, (e: Error) => warn(e.message))
  const formats = [
    [I.Bold, 'Bold', 'toggleBold'],
    [I.Italic, 'Italic', 'toggleItalic'],
    [I.Strikethrough, 'Strike', 'toggleStrike'],
    [I.List, 'Bullets', 'toggleBulletList'],
    [I.ListOrdered, 'Numbered list', 'toggleOrderedList'],
    [I.Quote, 'Quote', 'toggleBlockquote'],
  ] as const
  return (
    <div
      ref={panel}
      className={s.panel}
      data-large={large}
      data-mini={mini}
      role="dialog"
      aria-label={mode}
      onKeyDown={(e) => {
        if (e.key === 'Escape' && !schedule) minimize()
      }}
    >
      <header>
        <button onClick={minimize}>{(mini && subject) || mode}</button>
        <span />
        <button aria-label={mini ? 'Restore' : 'Minimize'} onClick={minimize}>
          <I.Minus />
        </button>
        <button
          aria-label="Expand"
          onClick={() => {
            if (mini) minimize()
            expand(!large)
          }}
        >
          {large ? <I.Minimize2 /> : <I.Maximize2 />}
        </button>
        <button aria-label="Close compose" onClick={() => (empty ? discard() : flush().then(close, close))}>
          <I.X />
        </button>
      </header>
      <div className={s.form}>
        <div className={s.line}>
          From
          <input aria-label="Sender name" value={name} onChange={(e) => rename(e.target.value)} />
          <span className={ui.select}>
            <select
              aria-label="Sending identity"
              value={identity ?? ''}
              onChange={(e) => {
                const next = identities.find((i) => i.id === Number(e.target.value))
                setIdentity(next?.id)
                setLocal(next?.email.split('@')[0] || '')
                rename(next?.name || '')
                sign(false)
              }}
            >
              {!identities.length && <option value="">No sending identity</option>}
              {identities.map((a) => (
                <option key={a.id} value={a.id}>
                  {a.email}
                </option>
              ))}
            </select>
            <I.ChevronDown />
          </span>
        </div>
        {custom && (
          <div className={s.line}>
            Address
            <div className={s.local}>
              <input
                style={{ flex: 'none', width: Math.max(6, Math.min(20, local.length + 1)) + 'ch' }}
                aria-label={'Address before @' + sender.domain}
                value={local}
                onChange={(e) => setLocal(e.target.value)}
              />
              @{sender.domain}
            </div>
          </div>
        )}
        <div className={s.line}>
          To
          <Recipient label="To" value={to} change={setTo} />
          <button aria-expanded={copy} onClick={() => show(!copy)}>
            Cc / Bcc
          </button>
        </div>
        {copy && (
          <>
            <div className={s.line}>
              Cc
              <Recipient label="Cc" value={cc} change={setCc} />
            </div>
            <div className={s.line}>
              Bcc
              <Recipient label="Bcc" value={bcc} change={setBcc} />
            </div>
          </>
        )}
        <label className={s.line}>
          Subject
          <input value={subject} onChange={(e) => title(e.target.value)} />
        </label>
        <div className={s.tools}>
          {tab === 'Write' &&
            formats.map(([icon, label, command]) => (
              <Action
                key={label}
                icon={icon}
                label={label}
                onClick={() => editor?.chain().focus()[command]().run()}
              />
            ))}
          <span />
          {Object.entries({ Write: I.PenLine, HTML: I.CodeXml, Preview: I.Eye }).map(([key, icon]) => (
            <Action
              key={key}
              icon={icon}
              label={key}
              aria-pressed={tab === key}
              onClick={() => changeTab(key)}
            />
          ))}
        </div>
        <div
          className={s.editor}
          onClick={(e) => {
            if (tab === 'Write' && !editor?.view.dom.contains(e.target as Node)) editor?.commands.focus('end')
          }}
        >
          {tab === 'Write' ? (
            <EditorContent className={s.writing} editor={editor} />
          ) : tab === 'HTML' ? (
            <textarea aria-label="HTML source" value={html} onChange={(e) => setHtml(e.target.value)} />
          ) : (
            <iframe
              sandbox=""
              title="Preview"
              srcDoc={
                '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; img-src * data:"><style>body{font:15px/1.5 sans-serif}img{max-width:100%}</style>' +
                html
              }
            />
          )}
          {sig && <div className={s.sig}>{sig}</div>}
        </div>
        {files
          .filter((f) => !html.includes('"' + f.url + '"'))
          .map((f) => (
            <button
              key={f.id}
              aria-label={'Remove ' + f.name}
              onClick={() =>
                api('attachments/' + f.id, 'DELETE').then(
                  () => attach(files.filter((k) => k.id !== f.id)),
                  (e: Error) => warn(e.message),
                )
              }
            >
              {f.name}
              <I.X />
            </button>
          ))}
      </div>
      {error && <div role="alert">{error}</div>}
      <footer>
        <button className={ui.primary} onClick={() => check()}>
          <I.Send />
          Send
        </button>
        <Action
          className={ui.primary}
          icon={I.ChevronDown}
          label="Schedule send"
          onClick={() => check(true)}
        />
        <input
          hidden
          multiple
          ref={file}
          type="file"
          onChange={(e) => {
            upload(Array.from(e.target.files || []))
            e.target.value = ''
          }}
        />
        <Action icon={I.Paperclip} label="Attach files" onClick={() => file.current?.click()} />
        <Action
          icon={I.Signature}
          label="Signature"
          aria-pressed={signature}
          onClick={() => sign(!signature)}
        />
        <span />
        <small role="status">{saving ? 'Saving…' : 'Draft saved'}</small>
        <Action icon={I.Trash2} label="Discard draft" onClick={discard} />
      </footer>
      {schedule && (
        <Schedule
          close={() => pick(false)}
          choose={(date) => {
            pick(false)
            deliver(date.getTime())
          }}
        />
      )}
    </div>
  )
}
