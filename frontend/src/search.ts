export function parseQuery(query: string) {
  const fields: Record<string, string> = {}
  const words = query.replace(
    /(?:^|\s)(from|to|subject|filename|account|is|has|after|before|in):(?:"([^"]*)"|(\S+))/gi,
    (_, key, phrase, value) => {
      fields[key.toLowerCase()] = phrase ?? value
      return ' '
    },
  )
  return { ...fields, words: words.trim() } as Record<string, string>
}

// The server reads after:/before: as instants: local times are sent as epoch milliseconds.
export function serverQuery(query: string) {
  return query.replace(/\b(after|before):(?:"([^"]*)"|(\S+))/gi, (term, key, phrase, value) => {
    const text: string = phrase ?? value
    const time = new Date(/^\d{4}-\d\d-\d\d$/.test(text) ? text + 'T00:00' : text).getTime()
    return isNaN(time) ? term : key + ':' + time
  })
}
