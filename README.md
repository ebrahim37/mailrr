# Mailrr

Mailrr is a self-hosted email client for one person with several mailboxes. It shows Gmail, iCloud and other IMAP accounts in one unified inbox. It sends through Gmail, iCloud or any SMTP server, or through Resend. It runs as a single process: a Rust server (Loco, Axum, SQLite) that serves the React web app and its JSON API from the same origin.

- **Sync:** Accounts sync over IMAP. New mail arrives through IMAP IDLE push, not polling. The local copy tracks flags, moves and deletions made in other clients.
- **Virtual folders:** These are saved searches over recipient and delivery headers. They can keep their mail out of the inbox, and they make no remote changes.
- **Sending:** Every message goes through a durable outbox. You get undo send, scheduled sending, and retries that are safe.
- **Notifications:** New mail can be announced through [ntfy](https://ntfy.sh).

> **Security: Mailrr has no login of its own.** Anyone who can reach it can read and send your mail. Never expose it to the public internet. Run it on a private network such as Tailscale, or put your own authentication in front of it. It refuses requests whose `Host` is not localhost or the host of `MAILRR_BASE_URL`. It also refuses cross-site requests. Neither replaces access control.

## Development

You need Rust (stable) and Node 22 or later.

```sh
# API and sync on http://127.0.0.1:5150 (data goes to backend/data)
cd backend && cargo run start

# web app with hot reload on http://localhost:5173 (proxies /api to 5150)
cd frontend && npm ci --ignore-scripts && npm run dev
```

To open the web app from another device, start it with `npm run dev -- --host 100.x.y.z` and start the server with `MAILRR_BASE_URL=http://100.x.y.z:5173`.

`cargo run start` also serves `frontend/dist` after `npm run build`, so http://127.0.0.1:5150 works without Vite.

### Checks

```sh
./build.sh --test           # server: lints and tests
cd frontend && npm run build   # runs tsc, then vite build
```

Compiled code goes to `backend/objects/`, which is safe to delete.

### Testing against throwaway servers

Never test against real accounts. Use local test servers instead:

- [Dovecot](https://hub.docker.com/r/dovecot/dovecot) for IMAP.
- [Mailpit](https://mailpit.axllent.org) for SMTP, which keeps every message it receives.

Give them a certificate signed by a throwaway CA, and point Mailrr at that CA with `SSL_CERT_FILE=/path/to/ca.pem`. Certificate verification always stays on.

## Accounts and sending

Add everything under **Settings**:

| Provider | IMAP (receiving) | SMTP (sending) | Password |
|---|---|---|---|
| Gmail | `imap.gmail.com:993` | `smtp.gmail.com:587` | [App password](https://myaccount.google.com/apppasswords) |
| iCloud | `imap.mail.me.com:993` | `smtp.mail.me.com:587` | [App-specific password](https://account.apple.com) |
| Other | Your provider's IMAPS host, port 993 | Port 465 (TLS) or 587 (STARTTLS) | |

- **Transports** send mail. A transport is either SMTP or Resend.
  - **SMTP:** Set **Sent copy** to an account, and Mailrr appends sent mail to that account's Sent folder. Leave it empty for Gmail, which files sent mail itself.
  - **Resend:** Mail sent through Resend is stored only in Mailrr.
- **Identities** are the From addresses you can pick in Compose. Each has a name, a reply-to address, a transport and a signature.
  - **Choosing an identity:** Replies use the identity the original message was addressed to.
  - **Resend identities:** You can change the part before the `@` for a single message, but only on the verified domain.
- **Virtual folders** match recipient addresses (`*` is a wildcard) and an optional search.
- **Folders:** Each account's folders can be reordered, hidden or renamed. Renames are local, and a blank name restores the server's name.

Search accepts these operators, and Advanced search writes them for you:

`from:` `to:` `subject:` `filename:` `account:` (letter or address) `is:unread|starred` `has:attachment` `after:` `before:` `in:inbox|sent|…`

## Configuration

Everything is set through environment variables.

| Variable | Default | Purpose |
|---|---|---|
| `MAILRR_DATA` | `data` | Directory for `mailrr.sqlite` and `secret.key` |
| `MAILRR_BASE_URL` | `http://localhost:5173` (dev), `http://localhost:5150` (container) | The URL you open Mailrr at. Its host is allowed, and notifications link to it. |
| `MAILRR_SECRET_KEY` | (generated) | Base64 of 32 bytes. Encrypts stored passwords and API keys. Make one with `openssl rand -base64 32`. Without it, Mailrr creates `secret.key` in the data directory. |
| `PORT` / `BINDING` | `5150` / `127.0.0.1` (dev), `0.0.0.0` (container) | Listening address |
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

The defaults and the settings without a variable are compiled in, from `backend/src/config.rs`. There is no configuration file. The container's own defaults are set in the `Containerfile`.

`MAILRR_NTFY_CONTENT` controls how much of the message a notification shows:

| Value | Notification shows |
|---|---|
| `full` | Sender, subject and preview |
| `subject` | Sender and subject |
| `sender` | Sender only |
| `minimal` | "New email" and the account |

Notifications go out only for new unread inbox mail. They are skipped during an account's first sync, and each can be turned off per account. A tap opens the message.

## Building

```sh
./build.sh               # static binaries for x86-64 and arm64
./build.sh --x86         # only one of them (or --arm)
./build.sh --container   # also the image localhost/mailrr for both (add --x86 or --arm for one)
```

This needs only podman. Binaries go to `backend/objects/target-x86/x86_64-unknown-linux-musl/release/mailrr` and `backend/objects/target-arm/aarch64-unknown-linux-musl/release/mailrr`. `backend/objects/` also caches the toolchain, crates and compiled code, so later builds only recompile what changed.

The image is a manifest list: one name that gives each machine its own architecture. To upload it:

```sh
podman login ghcr.io
podman manifest push --all localhost/mailrr docker://ghcr.io/YOU/mailrr:latest
```

Docker Hub works the same way with `docker.io`.

### Running the binary directly

The binary only needs the built web app (`cd frontend && npm run build`):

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

Publish the port only where it is needed: on localhost, or on your Tailscale address (`-p 100.x.y.z:5150:5150`). The image is distroless (no shell or package manager), runs as an unprivileged user and keeps all state in `/data`.

For systemd, save this as `~/.config/containers/systemd/mailrr.container` and run `systemctl --user daemon-reload && systemctl --user start mailrr`:

```ini
[Container]
Image=localhost/mailrr:latest
PublishPort=127.0.0.1:5150:5150
Volume=mailrr-data:/data
Environment=MAILRR_BASE_URL=http://mailrr.your-tailnet.ts.net:5150

[Service]
Restart=always

[Install]
WantedBy=default.target
```

### Behind a reverse proxy

- Set `MAILRR_BASE_URL` to the address you open in the browser, and pass the original `Host` header on. Mailrr answers other hosts with 421.
- Allow request bodies a little over `MAILRR_SEND_MAX_MB`, for attachments.
- Do not buffer `/api/events`, which pushes live updates to the page.
- Compression and cache headers are already handled for the web app's files.

### Updating

Build or pull the new image and recreate the container with the same volume. The database is migrated on startup, so take a backup first.

## Backup

All state lives in the data directory: `mailrr.sqlite` and `secret.key`.

- **Restoring:** Stored credentials can only be decrypted with the same key: keep `secret.key` (or `MAILRR_SECRET_KEY`) with the backup.
- **Taking a copy while Mailrr runs:** Use SQLite's online backup:

  ```sh
  sqlite3 /path/to/data/mailrr.sqlite ".backup mailrr-backup.sqlite"
  ```

- **Size:** Messages are stored compressed, attachments included. `MAILRR_BODY_DAYS` and `MAILRR_BODY_MAX_MB` decide how much is kept.
- **Mail itself:** Received mail stays on your IMAP servers and syncs back if the database is lost. Drafts, scheduled mail, Resend-sent mail and local settings exist only in Mailrr.

## Limitations

- **Single user:** There is no authentication (see the security note above).
- **Drafts:** Drafts stay in Mailrr and do not sync to the server's Drafts folder.
- **Push:** It needs IMAP IDLE. Servers without IDLE are checked every 5 minutes.
- **Conversations:** They use provider thread IDs (Gmail) or `References`/`In-Reply-To`, never subjects.
- **Message bodies:** Messages older than `MAILRR_BODY_DAYS`, or larger than `MAILRR_BODY_MAX_MB`, download when first opened, which needs the server to be reachable. Only downloaded bodies are full-text searchable. The limits apply to newly synced mail, so set them before the first sync.
- **Remote images:** They load by default, so senders can tell when a message was opened.
- **Uncertain SMTP outcomes:** When a server accepts the connection but the outcome of a send is unclear, the message is marked failed instead of being retried, so it is never sent twice. Check the recipient's copy before sending it again.
- **Resend:** Not yet tested against the live Resend API in development. Resend sending uses idempotency keys.

## License

MIT, see [LICENSE](LICENSE).
