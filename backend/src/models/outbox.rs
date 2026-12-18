//! The durable outgoing queue. Queued messages live in SQLite (`state = 'queued'` with a UTC
//! `send_at`); one in-process task claims due messages atomically and dispatches them, so
//! undo, scheduling and cancellation are plain state changes that survive restarts.
use std::{sync::LazyLock, time::Duration};

use base64::{Engine, prelude::BASE64_STANDARD};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    message::{Attachment, Mailbox, Mailboxes, MultiPart, header::ContentType},
    transport::smtp::authentication::Credentials,
};
use loco_rs::Result;
use sea_orm::{FromQueryResult, JsonValue};
use serde_json::json;
use tokio::{sync::Notify, time::timeout};

use super::{Db, HTTP, changed, decrypt, exec, mail, now, row, rows, scalar, sync, text, token};

static WAKE: LazyLock<Notify> = LazyLock::new(Notify::new);
const ATTEMPTS: i64 = 5;

pub fn wake() {
    WAKE.notify_one();
}

#[derive(FromQueryResult)]
struct File {
    id: i64,
    name: String,
    r#type: String,
    data: Vec<u8>,
}

/// A message ready for any transport.
pub struct Outgoing {
    pub from: Mailbox,
    pub reply_to: Option<Mailbox>,
    pub to: Vec<Mailbox>,
    pub cc: Vec<Mailbox>,
    pub bcc: Vec<Mailbox>,
    pub subject: String,
    pub html: String,
    pub text: String,
    pub refs: Vec<String>,
    pub message_id: String,
    inline: Vec<(String, File)>,
    files: Vec<File>,
}

/// The sender address: the identity's own, or for Resend another local part on the
/// identity's verified domain.
pub fn sender(identity: &str, kind: &str, domain: &str, requested: &str) -> Result<String, String> {
    let requested = requested.trim().to_lowercase();
    if requested.is_empty() || requested == identity.to_lowercase() {
        return Ok(identity.to_string());
    }
    let domain = domain.trim().to_lowercase();
    match requested.rsplit_once('@') {
        _ if kind != "resend" => Err(format!("This identity can only send as {identity}.")),
        Some((local, at))
            if at == domain
                && !local.is_empty()
                && !local.starts_with('.')
                && !local.ends_with('.')
                && !local.contains("..")
                && local
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "._+-".contains(c)) =>
        {
            Ok(requested)
        }
        _ => Err(format!("The sender must be a valid address at {domain}.")),
    }
}

fn mailboxes(list: &str) -> Result<Vec<Mailbox>, String> {
    let list = list.replace(';', ",");
    if list.trim().is_empty() {
        return Ok(vec![]);
    }
    let parsed: Mailboxes = list
        .trim()
        .trim_end_matches(',')
        .parse()
        .map_err(|_| format!("Check the recipients: {list}"))?;
    Ok(parsed.into_iter().collect())
}

fn signature(sig: &str) -> String {
    if sig.trim_start().starts_with('<') {
        format!("<div>-- <br>{sig}</div>")
    } else {
        let escaped = sig
            .replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;");
        format!("<div>-- <br>{}</div>", escaped.replace('\n', "<br>"))
    }
}

/// Validates a draft and assembles it; the errors are shown to the user as is.
pub async fn prepare(db: &Db, id: i64) -> Result<(Outgoing, JsonValue), String> {
    let db_err = |e: loco_rs::Error| e.to_string();
    let m = row(db, "SELECT * FROM messages WHERE id = ?", vals![id])
        .await
        .map_err(db_err)?;
    let ident = row(
        db,
        "SELECT i.*, t.kind, t.host, t.port, t.username, t.secret, t.domain, t.copy_to \
         FROM identities i JOIN transports t ON t.id = i.transport_id WHERE i.id = ?",
        vals![m["identity_id"].as_i64()],
    )
    .await
    .map_err(|_| "Choose a sending identity.".to_string())?;
    let address = sender(
        &text(&ident, "email"),
        &text(&ident, "kind"),
        &text(&ident, "domain"),
        &text(&m, "from_email"),
    )?;
    let name = Some(text(&m, "from_name"))
        .filter(|n| !n.trim().is_empty())
        .unwrap_or_else(|| text(&ident, "name"));
    let from = Mailbox::new(
        Some(name),
        address
            .parse()
            .map_err(|_| "Check the sender address.".to_string())?,
    );
    let (to, cc, bcc) = (
        mailboxes(&text(&m, "to_addr"))?,
        mailboxes(&text(&m, "cc"))?,
        mailboxes(&text(&m, "bcc"))?,
    );
    if to.is_empty() && cc.is_empty() && bcc.is_empty() {
        return Err("Add at least one recipient.".into());
    }
    let files: Vec<File> = File::find_by_statement(super::stmt(
        "SELECT id, name, type, data FROM attachments WHERE message_id = ?",
        vals![id],
    ))
    .all(db)
    .await
    .map_err(|e| e.to_string())?;
    let mut html = text(&m, "html");
    if m["signed"].as_i64() == Some(1) && !text(&ident, "signature").trim().is_empty() {
        html.push_str(&signature(&text(&ident, "signature")));
    }
    // Images pasted into the editor point at the draft attachment URL: send them inline.
    let (mut inline, mut attached) = (vec![], vec![]);
    for file in files {
        let url = format!("api/attachments/{}", file.id);
        if html.contains(&url) {
            let cid = format!("{}.{}@mailrr", file.id, token());
            html = html.replace(&url, &format!("cid:{cid}"));
            inline.push((cid, file));
        } else {
            attached.push(file);
        }
    }
    let domain = address.rsplit_once('@').map_or("mailrr", |(_, d)| d);
    let message_id = m["message_id"]
        .as_str()
        .map_or_else(|| format!("{}@{domain}", token()), String::from);
    let out = Outgoing {
        reply_to: text(&ident, "reply_to").parse().ok(),
        from,
        to,
        cc,
        bcc,
        subject: text(&m, "subject"),
        text: mail_parser::html_to_text(&html),
        html,
        refs: text(&m, "refs")
            .split_whitespace()
            .map(String::from)
            .collect(),
        message_id,
        inline,
        files: attached,
    };
    Ok((out, ident))
}

/// The MIME message: multipart/alternative text and HTML, related inline images, mixed files.
/// Bcc goes to the envelope only; lettre leaves it out of the headers.
pub fn mime(o: &Outgoing) -> Result<Message, String> {
    let mut b = Message::builder()
        .from(o.from.clone())
        .subject(&o.subject)
        .message_id(Some(format!("<{}>", o.message_id)))
        .date_now();
    if let Some(reply_to) = &o.reply_to {
        b = b.reply_to(reply_to.clone());
    }
    for m in &o.to {
        b = b.to(m.clone());
    }
    for m in &o.cc {
        b = b.cc(m.clone());
    }
    for m in &o.bcc {
        b = b.bcc(m.clone());
    }
    if let Some(parent) = o.refs.last() {
        b = b.in_reply_to(format!("<{parent}>")).references(
            o.refs
                .iter()
                .map(|r| format!("<{r}>"))
                .collect::<Vec<_>>()
                .join(" "),
        );
    }
    let kind = |f: &File| {
        ContentType::parse(&f.r#type)
            .unwrap_or(ContentType::parse("application/octet-stream").expect("valid"))
    };
    let mut body = MultiPart::alternative_plain_html(o.text.clone(), o.html.clone());
    if !o.inline.is_empty() {
        let mut related = MultiPart::related().multipart(body);
        for (cid, f) in &o.inline {
            related = related
                .singlepart(Attachment::new_inline(cid.clone()).body(f.data.clone(), kind(f)));
        }
        body = related;
    }
    if !o.files.is_empty() {
        let mut mixed = MultiPart::mixed().multipart(body);
        for f in &o.files {
            mixed = mixed.singlepart(Attachment::new(f.name.clone()).body(f.data.clone(), kind(f)));
        }
        body = mixed;
    }
    b.multipart(body).map_err(|e| e.to_string())
}

/// What a failed attempt means for the queue.
enum Failure {
    /// Nothing was handed over (or the provider deduplicates): try again later.
    Retry(String),
    /// Rejected, or delivery cannot be confirmed: stop and tell the user.
    Stop(String),
}

async fn smtp(ident: &JsonValue, message: &Message) -> Result<(), Failure> {
    let host = text(ident, "host");
    let port = ident["port"].as_u64().unwrap_or(465) as u16;
    let secret = decrypt(&text(ident, "secret")).map_err(|e| Failure::Stop(e.to_string()))?;
    // Port 465 uses implicit TLS, every other port requires STARTTLS: never plain text.
    let builder = if port == 465 {
        AsyncSmtpTransport::<Tokio1Executor>::relay(&host)
    } else {
        AsyncSmtpTransport::<Tokio1Executor>::starttls_relay(&host)
    };
    let mailer = builder
        .map_err(|e| Failure::Stop(e.to_string()))?
        .port(port)
        .credentials(Credentials::new(text(ident, "username"), secret))
        .timeout(Some(Duration::from_secs(60)))
        .build();
    // Connection and sign-in problems are found before the message is handed over.
    match mailer.test_connection().await {
        Ok(true) => {}
        Err(e) if e.is_permanent() => {
            return Err(Failure::Stop(format!("{host} refused the sign-in: {e}")));
        }
        Ok(false) | Err(_) => return Err(Failure::Retry(format!("Could not connect to {host}."))),
    }
    match mailer.send(message.clone()).await {
        Ok(_) => Ok(()),
        Err(e) if e.is_transient() => {
            Err(Failure::Retry(format!("{host} deferred the message: {e}")))
        }
        Err(e) if e.is_permanent() => {
            Err(Failure::Stop(format!("{host} rejected the message: {e}")))
        }
        // The connection broke while the message was being handed over: it may have been sent.
        Err(e) => Err(Failure::Stop(format!(
            "Delivery could not be confirmed ({e}). Check whether it arrived before sending it again."
        ))),
    }
}

async fn resend(ident: &JsonValue, o: &Outgoing, key: &str) -> Result<(), Failure> {
    let list = |v: &[Mailbox]| v.iter().map(ToString::to_string).collect::<Vec<_>>();
    let mut attachments: Vec<JsonValue> = o
        .files
        .iter()
        .map(|f| json!({ "filename": f.name, "content": BASE64_STANDARD.encode(&f.data), "content_type": f.r#type }))
        .collect();
    attachments.extend(o.inline.iter().map(|(cid, f)| {
        json!({ "filename": f.name, "content": BASE64_STANDARD.encode(&f.data), "content_type": f.r#type, "content_id": cid })
    }));
    let mut body = json!({
        "from": o.from.to_string(), "to": list(&o.to), "cc": list(&o.cc), "bcc": list(&o.bcc),
        "subject": o.subject, "html": o.html, "text": o.text, "attachments": attachments,
    });
    if let Some(reply_to) = &o.reply_to {
        body["reply_to"] = reply_to.to_string().into();
    }
    if let Some(parent) = o.refs.last() {
        let refs = o
            .refs
            .iter()
            .map(|r| format!("<{r}>"))
            .collect::<Vec<_>>()
            .join(" ");
        body["headers"] = json!({ "In-Reply-To": format!("<{parent}>"), "References": refs });
    }
    let secret = decrypt(&text(ident, "secret")).map_err(|e| Failure::Stop(e.to_string()))?;
    // The idempotency key makes retries after a lost response safe: Resend sends at most once.
    let response = HTTP
        .post("https://api.resend.com/emails")
        .bearer_auth(secret)
        .header("Idempotency-Key", key)
        .json(&body)
        .timeout(Duration::from_secs(60))
        .send()
        .await
        .map_err(|e| Failure::Retry(format!("Could not reach Resend: {e}")))?;
    let status = response.status();
    let detail = response.text().await.unwrap_or_default();
    let detail = serde_json::from_str::<JsonValue>(&detail).map_or(detail, |j| text(&j, "message"));
    match status.as_u16() {
        200..=299 => Ok(()),
        409 | 429 | 500..=599 => Err(Failure::Retry(format!(
            "Resend is unavailable ({status}): {detail}"
        ))),
        _ => Err(Failure::Stop(format!(
            "Resend rejected the message ({status}): {detail}"
        ))),
    }
}

/// Dispatches one claimed message and returns its raw MIME form.
async fn deliver(db: &Db, id: i64) -> Result<Vec<u8>, Failure> {
    let (out, ident) = prepare(db, id).await.map_err(Failure::Stop)?;
    let message = mime(&out).map_err(Failure::Stop)?;
    let raw = message.formatted();
    // Recorded before dispatch so a synchronized Sent copy is recognised as this message.
    let _ = exec(
        db,
        "UPDATE messages SET message_id = ? WHERE id = ?",
        vals![out.message_id.as_str(), id],
    )
    .await;
    if text(&ident, "kind") == "resend" {
        resend(&ident, &out, &format!("mailrr-{id}-{}", out.message_id)).await?;
    } else {
        smtp(&ident, &message).await?;
        // Gmail keeps sent copies itself; providers without that get one appended.
        if let Some(account) = ident["copy_to"].as_i64()
            && let Err(e) = sync::append_sent(db, account, &raw).await
        {
            tracing::warn!("message {id} was sent but saving the Sent copy failed: {e}");
        }
        let sql = "SELECT id FROM accounts WHERE lower(email) = lower(?)";
        for a in rows(db, sql, vals![out.from.email.to_string()])
            .await
            .unwrap_or_default()
        {
            sync::wake(a["id"].as_i64().unwrap_or_default());
        }
    }
    for m in out.to.iter().chain(&out.cc).chain(&out.bcc) {
        let _ = mail::remember(db, m.name.as_deref().unwrap_or_default(), m.email.as_ref()).await;
    }
    Ok(raw)
}

async fn process(db: &Db, id: i64) -> Result<()> {
    let claim = "UPDATE messages SET state = 'sending', attempts = attempts + 1 WHERE id = ? AND state = 'queued'";
    if exec(db, claim, vals![id]).await?.rows_affected() == 0 {
        return Ok(()); // Cancelled meanwhile.
    }
    changed();
    let result = deliver(db, id).await;
    let attempts = scalar(db, "SELECT attempts FROM messages WHERE id = ?", vals![id]).await?;
    match result {
        Ok(raw) => {
            exec(
                db,
                "INSERT OR REPLACE INTO bodies (message_id, raw) VALUES (?, ?)",
                vals![id, raw],
            )
            .await?;
            exec(db, "UPDATE messages SET state = 'sent', send_at = NULL, error = NULL, date = ? WHERE id = ?", vals![now(), id]).await?;
        }
        Err(Failure::Retry(e)) if attempts < ATTEMPTS => {
            let at = now() + 30_000 * 2_i64.pow(attempts as u32);
            exec(
                db,
                "UPDATE messages SET state = 'queued', send_at = ?, error = ? WHERE id = ?",
                vals![at, e, id],
            )
            .await?;
        }
        Err(Failure::Retry(e) | Failure::Stop(e)) => {
            tracing::warn!("message {id} not sent: {e}");
            exec(
                db,
                "UPDATE messages SET state = 'failed', error = ? WHERE id = ?",
                vals![e, id],
            )
            .await?;
        }
    }
    changed();
    Ok(())
}

/// Recovers from a stop mid-send, then dispatches due messages one at a time.
pub async fn run(db: Db) {
    let recover = [
        // Resend calls are idempotent, so an interrupted one is simply repeated.
        "UPDATE messages SET state = 'queued' WHERE state = 'sending' AND identity_id IN \
         (SELECT i.id FROM identities i JOIN transports t ON t.id = i.transport_id WHERE t.kind = 'resend')",
        "UPDATE messages SET state = 'failed', error = 'Mailrr stopped while sending, so delivery could not be confirmed. \
         Check whether it arrived before sending it again.' WHERE state = 'sending'",
    ];
    for sql in recover {
        if let Err(e) = exec(&db, sql, vec![]).await {
            tracing::error!("outbox recovery failed: {e}");
        }
    }
    loop {
        let due = rows(&db, "SELECT id FROM messages WHERE state = 'queued' AND send_at <= ? ORDER BY send_at LIMIT 1", vals![now()]).await;
        if let Some(id) = due
            .ok()
            .and_then(|d| d.first().and_then(|r| r["id"].as_i64()))
        {
            if let Err(e) = process(&db, id).await {
                tracing::error!("outbox: {e}");
                tokio::time::sleep(Duration::from_secs(5)).await;
            }
            continue;
        }
        let next = scalar(
            &db,
            "SELECT MIN(send_at) FROM messages WHERE state = 'queued'",
            vec![],
        )
        .await
        .unwrap_or(0);
        let wait = if next > 0 {
            (next - now()).clamp(0, 60_000)
        } else {
            60_000
        };
        let _ = timeout(Duration::from_millis(wait as u64), WAKE.notified()).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resend_senders_stay_on_the_verified_domain() {
        assert_eq!(
            sender("hireme@ebra.dev", "resend", "ebra.dev", "Hello@Ebra.dev"),
            Ok("hello@ebra.dev".into())
        );
        assert_eq!(
            sender("hireme@ebra.dev", "resend", "ebra.dev", ""),
            Ok("hireme@ebra.dev".into())
        );
        assert!(sender("hireme@ebra.dev", "resend", "ebra.dev", "x@evil.com").is_err());
        assert!(sender("hireme@ebra.dev", "resend", "ebra.dev", "a b@ebra.dev").is_err());
        assert!(sender("hireme@ebra.dev", "resend", "ebra.dev", ".x@ebra.dev").is_err());
        assert!(sender("me@gmail.com", "smtp", "", "other@gmail.com").is_err());
    }

    #[test]
    fn bcc_stays_out_of_the_headers() {
        let o = Outgoing {
            from: "Ebrahim <me@ebra.dev>".parse().unwrap(),
            reply_to: None,
            to: vec!["a@x.com".parse().unwrap()],
            cc: vec![],
            bcc: vec!["secret@x.com".parse().unwrap()],
            subject: "Hi".into(),
            html: "<p>Hi</p>".into(),
            text: "Hi".into(),
            refs: vec!["root@x".into(), "parent@x".into()],
            message_id: "id@ebra.dev".into(),
            inline: vec![],
            files: vec![],
        };
        let m = mime(&o).unwrap();
        let raw = String::from_utf8(m.formatted()).unwrap();
        assert!(!raw.to_lowercase().contains("secret@x.com"));
        assert!(
            m.envelope()
                .to()
                .iter()
                .any(|a| a.to_string() == "secret@x.com")
        );
        assert!(
            raw.contains("In-Reply-To: <parent@x>")
                && raw.contains("References: <root@x> <parent@x>")
        );
        assert!(raw.contains("multipart/alternative"));
    }
}
