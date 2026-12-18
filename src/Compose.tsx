import { useState, useEffect, useRef } from 'react'
import { EditorContent, useEditor } from '@tiptap/react'
import StarterKit from '@tiptap/starter-kit'
import * as I from 'lucide-react'
import { messages, accounts, aliases, identities } from './messages'
import { Action, Schedule } from './Dialogs'
import type { Message } from './messages'
import type { Draft } from './main'
import s from './compose.module.css'
import ui from './mail.module.css'

const contacts = messages.filter((m) => m.name !== 'Me')
type Props = {
  draft: Draft
  mini: boolean
  minimize: () => void
  close: () => void
  send: (scheduled?: Message) => void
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
  const matches = contacts
    .filter((c) => last && c.email !== last && (c.name + ' ' + c.email).toLowerCase().includes(last))
    .slice(0, 4)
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
              key={m.id}
              id={label + i}
              aria-selected={i === active}
              onMouseDown={(e) => e.preventDefault()}
              onClick={() => choose(m.email)}
            >
              {m.name}
              <small>{m.email}</small>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
export default function Compose({ draft: { mode, message: m }, mini, minimize, close, send }: Props) {
  const forward = mode === 'Forward'
  const editing = mode === 'Edit draft'
  const initial =
    editing && m
      ? m.account < 0
        ? m.identity || aliases.sayhi
        : m.email
      : m?.folder && m.folder !== 'university'
        ? aliases[m.folder]
        : accounts[m?.account || 0]
  const [identity, setIdentity] = useState(initial)
  const [local, setLocal] = useState((editing && m ? m.email : initial).split('@')[0])
  const custom = identity.endsWith('@ebra.dev')
  const email = custom ? local + '@ebra.dev' : identity
  const [name, rename] = useState(editing && m ? m.name : 'Ebrahim')
  const [to, setTo] = useState(editing ? m?.to || '' : m && !forward ? m.email : '')
  const [cc, setCc] = useState(mode === 'Reply all' || editing ? m?.cc || '' : '')
  const [bcc, setBcc] = useState('')
  const [copy, show] = useState(!!cc)
  const [subject, title] = useState(
    editing && m ? m.subject : m ? (forward ? 'Fwd: ' : 'Re: ') + m.subject : '',
  )
  const [files, attach] = useState<string[]>(forward || editing ? m?.files || [] : [])
  const [signature, sign] = useState(false)
  const [large, expand] = useState(false)
  const [tab, switchTab] = useState('Write')
  const [source, edit] = useState('')
  const [saving, save] = useState(0)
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
  const dirty = () => save(Date.now())
  const editor = useEditor({
    extensions: [StarterKit.configure({ link: false })],
    editorProps: { attributes: { 'aria-label': 'Message body', role: 'textbox' } },
    onUpdate: dirty,
    onCreate: ({ editor }) => {
      if (editing && m)
        editor.commands.insertContent({
          type: 'paragraph',
          content: m.body ? [{ type: 'text', text: m.body }] : [],
        })
      if (forward && m)
        editor.commands.insertContent({
          type: 'blockquote',
          content: [{ type: 'paragraph', content: [{ type: 'text', text: m.name + ' wrote: ' + m.body }] }],
        })
    },
  })
  useEffect(() => {
    if (saving) {
      const t = setTimeout(() => save(0), 800)
      return () => clearTimeout(t)
    }
  }, [saving])
  function changeTab(next: string) {
    if (tab === 'Write') edit(editor?.getHTML() || '')
    if (next === 'Write') editor?.commands.setContent(source)
    switchTab(next)
  }
  function deliver(later = false) {
    const addresses = (to + ',' + cc + ',' + bcc)
      .split(/[,;]/)
      .map((v) => v.trim())
      .filter(Boolean)
    if (!to.trim() || !addresses.length || addresses.some((a) => !/^\S+@[^@\s]+\.\S+$/.test(a)))
      return warn('Enter valid recipients separated by commas.')
    if (custom && !/^[\w.+-]+$/.test(local)) return warn('Check the sender address.')
    warn('')
    if (later) pick(true)
    else send()
  }
  const sig = signature ? '—\n' + name + '\n' + email : ''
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
      onChangeCapture={dirty}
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
        <button aria-label="Close compose" onClick={close}>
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
              defaultValue={identity}
              onChange={(e) => {
                setIdentity(e.target.value)
                setLocal(e.target.value.split('@')[0])
                rename('Ebrahim')
                sign(false)
              }}
            >
              {identities.map((a) => (
                <option key={a}>{a}</option>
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
                aria-label="Address before @ebra.dev"
                value={local}
                onChange={(e) => setLocal(e.target.value)}
              />
              @ebra.dev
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
            <textarea aria-label="HTML source" value={source} onChange={(e) => edit(e.target.value)} />
          ) : (
            <iframe
              sandbox=""
              title="Preview"
              srcDoc={
                '<meta http-equiv="Content-Security-Policy" content="default-src \'none\'; style-src \'unsafe-inline\'; img-src data:"><style>body{font:15px/1.5 sans-serif}</style>' +
                source
              }
            />
          )}
          {sig && <div className={s.sig}>{sig}</div>}
        </div>
        {files.map((f, i) => (
          <button key={i} onClick={() => attach(files.filter((_, k) => i !== k))}>
            {f}
            <I.X />
          </button>
        ))}
      </div>
      {error && <div role="alert">{error}</div>}
      <footer>
        <button className={ui.primary} onClick={() => deliver()}>
          <I.Send />
          Send
        </button>
        <Action
          className={ui.primary}
          icon={I.ChevronDown}
          label="Schedule send"
          onClick={() => deliver(true)}
        />
        <input
          hidden
          multiple
          ref={file}
          type="file"
          onChange={(e) => {
            attach([...files, ...Array.from(e.target.files || [], (f) => f.name)])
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
        <Action icon={I.Trash2} label="Discard draft" onClick={close} />
      </footer>
      {schedule && (
        <Schedule
          close={() => pick(false)}
          choose={(date) => {
            pick(false)
            if (tab !== 'Write') editor?.commands.setContent(source)
            const body = editor?.getText()
            send({
              id: editing && m ? m.id : 'scheduled-' + Date.now(),
              name: name || 'Me',
              email,
              identity,
              to,
              cc,
              subject: subject || '(No subject)',
              body: (body || '') + '\n' + sig,
              scheduled: date,
              account: accounts.indexOf(identity),
              box: 'Sent',
              time: date,
              files: files.length ? files : undefined,
            })
          }}
        />
      )}
    </div>
  )
}
