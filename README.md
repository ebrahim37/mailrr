# Mailrr

A self-hosted mail client for one person with several mailboxes. Gmail, iCloud and other IMAP accounts share one inbox, and mail goes out through SMTP or Resend. It's a single Rust process (Loco, Axum, SQLite) that also serves the React web app.

Accounts sync over IMAP with IDLE push, and changes made in other clients (flags, moves, deletions) show up in Mailrr. Virtual folders are saved searches over recipient and delivery headers, handy for aliases and forwarded addresses, and they never change anything on the server. Sent mail goes through an outbox, which gives you undo send, scheduled sending and retries that never send twice. New mail can be announced through [ntfy](https://ntfy.sh).

![Mailrr with a thread open, desktop](screenshots/desktop-light.png)

<p>
	<img src="screenshots/mobile-inbox.png" alt="Inbox on a phone" width="32%">
	<img src="screenshots/mobile-message.png" alt="A message on a phone" width="32%">
	<img src="screenshots/mobile-menu-dark.png" alt="Navigation on a phone, dark theme" width="32%">
</p>

<details>
<summary>More screenshots</summary>

![Dark theme with attachments](screenshots/desktop-dark.png)
![Replying in the compose window](screenshots/desktop-compose.png)
![Virtual folders and folder settings](screenshots/desktop-settings.png)

</details>

> **Mailrr has no login.** Anyone who can reach it can read and send your mail, so keep it on a private network such as Tailscale, or put your own authentication in front of it. It does refuse requests for other hostnames and cross-site requests, but that isn't access control.

## Development

Needs Rust (stable) and Node 22+.

```sh
# API and sync on http://127.0.0.1:5150 (data goes to backend/data)
cd backend && cargo run start

# web app with hot reload on http://localhost:5173 (proxies /api to 5150)
cd frontend && npm ci --ignore-scripts && npm run dev
```

From another device: `npm run dev -- --host 100.x.y.z`, with the server started as `MAILRR_BASE_URL=http://100.x.y.z:5173`. The server also serves a built `frontend/dist` on port 5150.

```sh
./build.sh --test              # clippy and tests for the server
cd frontend && npm run build   # tsc, then vite build
```

## Accounts and sending

Everything is set up under Settings.

| Provider | IMAP (receiving) | SMTP (sending) | Password |
|---|---|---|---|
| Gmail | `imap.gmail.com:993` | `smtp.gmail.com:587` | [App password](https://myaccount.google.com/apppasswords) |
| iCloud | `imap.mail.me.com:993` | `smtp.mail.me.com:587` | [App-specific password](https://account.apple.com) |
| Other | Your provider's IMAPS host, port 993 | Port 465 (TLS) or 587 (STARTTLS) | |

Only Gmail, iCloud and Resend have been tested so far, but other IMAP and SMTP servers will likely work too.

A **transport** is an SMTP server or a Resend API key. Most SMTP servers don't keep a copy of what you send, so set "Sent folder" to the account that should get a copy. Leave it off for Gmail, which saves sent mail itself. Mail sent through Resend is kept only in Mailrr.

An **identity** is a From address with a name, an optional reply-to, a signature and the transport it sends through. Replies come from the identity the original was addressed to. A Resend identity can change the part before the `@` for one message, as long as it stays on the verified domain.

**Virtual folders** match recipient addresses (`*` is a wildcard) and, optionally, a search. Each account's real folders can be reordered, hidden or renamed. Renames stay in Mailrr, and a blank name brings back the server's.

Search operators (Advanced search writes them for you):

`from:` `to:` `subject:` `filename:` `account:` (letter or address) `is:unread|starred` `has:attachment` `after:` `before:` `in:inbox|sent|…`

## Configuration

| Variable | Default | Purpose |
|---|---|---|
| `MAILRR_DATA` | `data` | Directory for `mailrr.sqlite` and `secret.key` |
| `MAILRR_BASE_URL` | `http://localhost:5173` (dev), `http://localhost:5150` (container) | The URL you open Mailrr at. Its host is allowed, and notifications link to it. |
| `MAILRR_SECRET_KEY` | (generated) | Base64 of 32 bytes. Encrypts stored passwords and API keys. Make one with `openssl rand -base64 32`. Without it, Mailrr creates `secret.key` in the data directory. |
| `PORT` | `5150` | Listening port |
| `BINDING` | `127.0.0.1` (dev), `0.0.0.0` (container) | Listening address |
| `MAILRR_FRONTEND` | `../frontend/dist` (dev), `/app/frontend` (container) | Built web app |
| `MAILRR_UNDO_SECONDS` | `10` | Undo-send delay |
| `MAILRR_BODY_DAYS` | `90` | Message bodies newer than this many days are downloaded during sync. Older ones are fetched when opened. `0` downloads all. |
| `MAILRR_BODY_MAX_MB` | `100` | Messages up to this size, attachments included, are downloaded during sync. Larger ones are fetched when opened. |
| `MAILRR_SEND_MAX_MB` | `25` | Total size of the attachments one sent message can have. Your provider's own limit may be lower (iCloud: 20). |
| `MAILRR_NTFY_TOPIC` | (empty: off) | ntfy topic. Choose an unguessable name. |
| `MAILRR_NTFY_URL` | `https://ntfy.sh` | ntfy server |
| `MAILRR_NTFY_TOKEN` | (empty) | ntfy access token |
| `MAILRR_NTFY_CONTENT` | `subject` | Content level, see below |
| `LOG_LEVEL` | `info` | `error`, `warn`, `info`, `debug` or `trace` |
| `SSL_CERT_FILE` | (system) | CA certificates to trust instead of the system's, for a mail server with a private CA |

There's no config file: everything else is compiled in from `backend/src/config.rs`, and the container's defaults are in the `Containerfile`.

`MAILRR_NTFY_CONTENT` sets how much a notification shows:

| Value | Notification shows |
|---|---|
| `full` | Sender (account name), subject and preview |
| `subject` | Sender (account name) and subject |
| `sender` | Sender and the account |
| `minimal` | "New email" and the account |

Only new, unread inbox mail is announced, never during an account's first sync, and it can be turned off per account. Notifications with `full` content can wait for the message preview; the other modes don't wait for body downloads. An account can also mark each message as read once ntfy accepts its notification. Tapping a notification opens the message.

Who can read a notification depends on the ntfy server. On the default `https://ntfy.sh`, ntfy.sh receives the plain text, and it can pass through Google's and Apple's push services on its way to a phone. On your own server with `upstream-base-url` set, only the message ID and a hash of the topic go through ntfy.sh and Apple, and the phone fetches the text from your server.

## Building

```sh
./build.sh               # static binaries for x86-64 and arm64
./build.sh --x86         # only one of them (or --arm)
./build.sh --container   # also the image localhost/mailrr for both (add --x86 or --arm for one)
./build.sh --publish     # also pushes it to ghcr.io/<owner>/mailrr:latest
```

Only podman is needed, and curl for `--publish`. Binaries end up in `backend/objects/target-{x86,arm}/<target>/release/mailrr`. `backend/objects/` also caches the toolchain, crates and build output, and is safe to delete.

`--publish` logs in with `ghcr.token` in the repository root, which git ignores: a [classic token](https://github.com/settings/tokens) with only `write:packages`. A new package is private until you change its visibility on GitHub.

To run a binary outside the container, build the web app first (`cd frontend && npm run build`):

```sh
MAILRR_FRONTEND=frontend/dist MAILRR_DATA=/path/to/data \
  MAILRR_BASE_URL=http://localhost:5150 \
  backend/objects/target-x86/x86_64-unknown-linux-musl/release/mailrr start
```

## Container

```sh
./build.sh --container
podman run -d --name mailrr -p 127.0.0.1:5150:5150 \
  -v mailrr-data:/data \
  -e MAILRR_BASE_URL=http://mailrr.your-tailnet.ts.net:5150 \
  -e MAILRR_NTFY_TOPIC=… \
  localhost/mailrr
```

Publish the port only on localhost or your Tailscale address (`-p 100.x.y.z:5150:5150`). The image is distroless, runs as an unprivileged user and keeps all state in `/data`.

### Behind a reverse proxy

- Set `MAILRR_BASE_URL` to the address you open in the browser and pass the original `Host` header through. Other hosts get a 421.
- Allow request bodies a bit over `MAILRR_SEND_MAX_MB`, for attachments.
- Don't buffer `/api/events`, which streams live updates.

## Limitations

- Drafts stay in Mailrr and don't sync to the server's Drafts folder.
- IMAP IDLE normally brings in inbox mail as soon as the server announces it. A one-minute Inbox check catches missed push events. Mailrr also checks all folders periodically (every 20 minutes with IDLE, every 5 minutes without it).
- Conversations are grouped by Gmail's thread IDs or `References`/`In-Reply-To`, never by subject.
- Bodies older than `MAILRR_BODY_DAYS` or larger than `MAILRR_BODY_MAX_MB` download when first opened, so the server has to be reachable, and only downloaded bodies are full-text searchable. The limits apply to newly synced mail, so set them before the first sync.
- Remote images load by default, so senders can tell when you opened a message.
- If an SMTP send breaks off midway, the message is marked failed rather than retried, since it may already have gone out. Check before sending it again.

## License

MIT, see [LICENSE](LICENSE).
