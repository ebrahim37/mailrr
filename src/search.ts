import { accounts, aliases, type Message } from './messages'

export function parseQuery(query: string) {
  const fields: Record<string, string> = {}
  const words = query.replace(
    /(?:^|\s)(from|to|subject|filename|account|is|has|after|before):(?:"([^"]*)"|(\S+))/gi,
    (_, key, phrase, value) => {
      fields[key.toLowerCase()] = phrase ?? value
      return ' '
    },
  )
  return { ...fields, words: words.trim() } as Record<string, string>
}

export function matches(m: Message, fields: Record<string, string>) {
  const from = m.name + ' ' + m.email
  const to = [m.to || accounts[m.account], m.folder && aliases[m.folder], m.cc].join(' ')
  const filename = m.files?.join(' ') || ''
  const text = [from, to, m.subject, m.body, m.previous, filename].join(' ').toLowerCase()
  const includes = (value: string, key: string) =>
    value.toLowerCase().includes(fields[key]?.toLowerCase() || '')
  const account = fields.account?.toLowerCase()
  return (
    (!fields.after || m.time >= new Date(fields.after)) &&
    (!fields.before || m.time < new Date(fields.before)) &&
    (!account || account === 'abc'[m.account] || accounts[m.account].toLowerCase() === account) &&
    (!fields.has || (fields.has === 'attachment' && !!filename)) &&
    (!fields.is || (fields.is === 'unread' && m.unread) || (fields.is === 'starred' && m.star)) &&
    includes(from, 'from') &&
    includes(to, 'to') &&
    includes(m.subject, 'subject') &&
    includes(filename, 'filename') &&
    (fields.words.match(/"[^"]*"|\S+/g) || []).every((word) =>
      text.includes(word.replaceAll('"', '').toLowerCase()),
    )
  )
}
