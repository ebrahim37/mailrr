// Same-origin JSON API under ./api/, served by the Mailrr backend.
export const accountColors = ['#885ff7', '#4096ea', '#20b88b']
export const folderColors = ['#8962ed', '#ea9060', '#339d98', '#e0679b', '#4096ea', '#d6a21e']

export type Summary = {
  id: number
  name: string
  email: string
  subject: string
  snippet: string
  time: number
  account: number | null
  unread: number
  star: number
  files: number
  thread: number
  state: 'draft' | 'queued' | 'sending' | 'failed' | 'sent' | null
  scheduled: number | null
  error: string | null
}
export type Attachment = { id: number; name: string; type: string; size: number; url: string }
export type Detail = Summary & {
  to: string
  cc: string
  bcc: string
  box: string | null
  received_by: string | null
  html: string | null
  text?: string
  attachments: Attachment[]
  history: Summary[]
}
export type Account = {
  id: number
  name: string
  email: string
  username: string
  host: string
  port: number
  notify: number
  status: string
  error: string | null
}
export type Folder = {
  id: number
  account_id: number
  path: string
  role: string | null
  name: string | null
  hidden: number
  position: number
}
export type Transport = {
  id: number
  name: string
  kind: 'smtp' | 'resend'
  host: string
  port: number
  username: string
  domain: string
  copy_to: number | null
}
export type Identity = {
  id: number
  name: string
  email: string
  reply_to: string
  transport_id: number
  signature: string
  kind: 'smtp' | 'resend'
  domain: string
  transport: string
}
export type VFolder = {
  id: number
  name: string
  color: string
  account_id: number | null
  recipients: string
  query: string
  keep: number
}
export type State = {
  accounts: Account[]
  folders: Folder[]
  transports: Transport[]
  identities: Identity[]
  vfolders: VFolder[]
  unread: { inbox: number; accounts: Record<string, number>; vfolders: Record<string, number> }
  drafts: number
  undo_seconds: number
}
export type Draft = {
  id: number
  identity_id: number | null
  from_name: string
  from_email: string
  to: string
  cc: string
  bcc: string
  subject: string
  html: string
  signed: number
  attachments: Attachment[]
}

export async function api<T = unknown>(path: string, method = 'GET', body?: unknown): Promise<T> {
  const init: RequestInit = { method }
  if (body instanceof FormData) init.body = body
  else if (body !== undefined) {
    init.body = JSON.stringify(body)
    init.headers = { 'Content-Type': 'application/json' }
  }
  const response = await fetch('api/' + path, init)
  const data = await response.json().catch(() => ({}))
  if (!response.ok) throw new Error(data.description || data.error || 'Mailrr could not complete that request.')
  return data
}

const day = (offset: number) => new Date(Date.now() - offset * 864e5).toDateString()
export function timeLabel(ms: number) {
  const date = new Date(ms)
  if (date.toDateString() === day(0)) return date.toLocaleTimeString('en-US', { hour: 'numeric', minute: '2-digit' })
  if (date.toDateString() === day(1)) return 'Yesterday'
  return date.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })
}

export function size(bytes: number) {
  return bytes < 1e6 ? Math.max(1, Math.round(bytes / 1e3)) + ' KB' : (bytes / 1e6).toFixed(1) + ' MB'
}

export const roleLabels: Record<string, string> = {
  inbox: 'Inbox',
  drafts: 'Drafts',
  sent: 'Sent',
  archive: 'Archive',
  all: 'Archive',
  junk: 'Spam',
  trash: 'Trash',
}
// The route segment of a folder within an account: a standard box, or f<id> for other folders.
export const folderRoute = (f: Folder) =>
  f.role === 'all' ? 'archive' : f.role === 'junk' ? 'spam' : f.role || 'f' + f.id
export const folderName = (f: Folder) => f.name || (f.role ? roleLabels[f.role] : f.path)
