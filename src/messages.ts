export const accountColors = ['#885ff7', '#4096ea', '#20b88b']
export const folderColors = ['#8962ed', '#ea9060', '#339d98']
export const accounts = ['accountA@gmail.com', 'accountB@gmail.com', 'accountC@icloud.com']
export const folders = { sayhi: 'Say hello', hireme: 'Work inquiries', university: 'University' }
export const aliases = { sayhi: 'sayhi@ebra.dev', hireme: 'hireme@ebra.dev', university: 'x@queensu.ca' }
export const identities = [...accounts, aliases.sayhi, aliases.hireme]
export const boxes = ['Inbox', 'Drafts', 'Sent', 'Archive', 'Spam', 'Trash']
export type Message = {
  id: string
  name: string
  email: string
  identity?: string
  time: Date
  subject: string
  body: string
  account: number
  unread?: boolean
  star?: boolean
  files?: string[]
  previous?: string
  cc?: string
  to?: string
  scheduled?: Date
  folder?: keyof typeof folders
  box?: string
}
function at(daysAgo: number, hour: number, minute = 0) {
  const date = new Date()
  date.setDate(date.getDate() - daysAgo)
  date.setHours(hour, minute, 0, 0)
  return date
}

export function timeLabel(date: Date) {
  if (date.toDateString() === new Date().toDateString())
    return date.toLocaleTimeString('en-US', { hour: 'numeric', minute: '2-digit' })
  if (date.toDateString() === at(1, 0).toDateString()) return 'Yesterday'
  return date.toLocaleDateString('en-US', { month: 'short', day: 'numeric' })
}

export const messages: Message[] = [
  {
    id: 'forma',
    name: 'Maya Chen',
    email: 'maya@formastudio.co',
    time: at(0, 10, 42),
    subject: 'Forma — Brand guidelines',
    account: 0,
    star: true,
    previous:
      'Hey Maya, could you send over the final guidelines and a copy of the logo for the launch page? Thanks!',
    cc: 'leo@formastudio.co',
    files: ['Forma Guidelines.pdf', 'Logo Collection.zip'],
    body: `Hey Ebrahim,

Just wrapped up the final brand guidelines for Forma. I’ve attached the full deck along with the logo files in SVG and PNG formats.

We went with the deeper violet for the primary color and tightened up the spacing on the wordmark. I think it really comes together now.

Let me know what you think! Happy to jump on a quick call if it’s easier.

Best,
Maya`,
  },
  {
    id: 'build',
    name: 'GitHub',
    email: 'notifications@github.com',
    time: at(0, 10, 18),
    subject: '[mailrr] Improve keyboard navigation',
    account: 1,
    unread: true,
    body: 'Alex Rivera requested your review on pull request #48.\n\nThis adds keyboard shortcuts for jumping between messages and fixes focus behavior in the compose window.',
  },
  {
    id: 'lunch',
    name: 'James Wilson',
    email: 'james@wilson.design',
    time: at(0, 9, 54),
    subject: 'Lunch on Friday?',
    account: 2,
    unread: true,
    body: 'Hey! Are you still around this Friday? I was thinking we could try that new spot on King around noon.\n\nJames',
  },
  {
    id: 'payout',
    name: 'Stripe',
    email: 'support@stripe.com',
    time: at(0, 9, 30),
    subject: 'Your payout is on its way',
    account: 0,
    body: 'A payout of $2,480.00 CAD is on its way to your bank account. You should see it in your account within two business days.',
  },
  {
    id: 'roadmap',
    name: 'Olivia Bennett',
    email: 'olivia@north.so',
    time: at(0, 8, 45),
    subject: 'Q1 planning notes',
    account: 1,
    star: true,
    files: ['Roadmap.pdf'],
    previous: 'I can take the first pass at the engineering milestones.',
    body: 'Sharing the notes from yesterday’s session. I added a few milestones for the beta launch.\n\nCould you check the timeline before Thursday?',
  },
  {
    id: 'figma',
    name: 'Figma',
    email: 'updates@figma.com',
    time: at(1, 17, 25),
    subject: 'Daniel left a comment in Mailrr',
    account: 1,
    unread: true,
    body: 'Daniel Park commented on “Inbox exploration”.\n\nLove this direction. Can we try the denser version on mobile?',
  },
  {
    id: 'trip',
    name: 'Noah Patel',
    email: 'noah@patel.ca',
    time: at(1, 13, 15),
    subject: 'Weekend in Montréal',
    account: 2,
    body: 'Found a great place near Mile End for the weekend. It’s a short walk from the station and there’s a bakery downstairs.',
  },
  {
    id: 'deploy',
    name: 'Vercel',
    email: 'notifications@vercel.com',
    time: at(1, 10, 40),
    subject: 'Production deployment successful',
    account: 0,
    unread: true,
    body: 'Your project ebra.dev has been deployed to production.\n\nBuild completed in 24 seconds.',
  },
  ...[
    ['Sofia Reyes', 'New portfolio', 'Would love your feedback on the new case studies.'],
    ['Ben Lee', 'Coffee next week', 'I’m in Toronto next Tuesday. Are you free?'],
    ['Emma Davis', 'Book club', 'Our next meeting is at the library on Sunday.'],
    [
      'Nina Shah',
      'A quick introduction',
      'Alex suggested I reach out about your work on email clients.',
      'sayhi',
    ],
    [
      'Sam Taylor',
      'Design engineering contract',
      'Are you available for a six-week project starting in January?',
      'hireme',
    ],
    ['Registrar', 'Winter term dates', 'The winter term calendar is now available.', 'university'],
    ['Me', 'Release checklist', 'Before we ship, we should review keyboard navigation.', '', 'Drafts'],
    ['Me', 'Studio visit', 'Thanks for the tour yesterday!', '', 'Sent'],
    ['Ian Park', 'Meeting recap', 'Here are the key decisions from the project kickoff.', '', 'Archive'],
  ].map(([name, subject, body, folder, box], i) => ({
    name,
    subject,
    body,
    folder: (folder || undefined) as Message['folder'],
    box,
    id: 'note' + i,
    account: folder ? 0 : i % 3,
    email: name === 'Me' ? accounts[i % 3] : name.split(' ')[0].toLowerCase() + '@example.ca',
    time: at(4, 17 - i),
    unread: i < 6,
  })),
]
