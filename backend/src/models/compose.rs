//! Drafts written in Mailrr: stored locally (never in the remote Drafts folder), shared by
//! every browser, and turned into queued outgoing mail on send.
use loco_rs::{Error, Result};
use mail_parser::MessageParser;
use sea_orm::JsonValue;
use serde::Deserialize;

use super::{Db, addresses, changed, exec, mail, now, outbox, row, rows, settings, text};

#[derive(Debug, Deserialize)]
pub struct NewDraft {
    pub source_id: Option<i64>,
    /// reply, reply all or forward.
    pub mode: Option<String>,
    /// The browser's `Date.getTimezoneOffset()`, for the quote header.
    pub tz: Option<i64>,
}

#[derive(Debug, Deserialize)]
pub struct DraftUpdate {
    pub identity_id: Option<i64>,
    pub from_name: Option<String>,
    pub from_email: Option<String>,
    pub to: Option<String>,
    pub cc: Option<String>,
    pub bcc: Option<String>,
    pub subject: Option<String>,
    pub html: Option<String>,
    pub signed: Option<bool>,
}

const DRAFT: &str = "SELECT id, identity_id, from_name, from_email, to_addr AS \"to\", cc, bcc, subject, html, signed, \
    state, send_at, error, source_id FROM messages WHERE id = ? AND state IS NOT NULL";

pub async fn get(db: &Db, id: i64) -> Result<JsonValue> {
    let mut draft = row(db, DRAFT, vals![id]).await?;
    draft["attachments"] = rows(
        db,
        "SELECT id, name, type, length(data) AS size, 'api/attachments/' || id AS url FROM attachments WHERE message_id = ?",
        vals![id],
    )
    .await?
    .into();
    Ok(draft)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Plain text as editor paragraphs.
fn paragraphs(text: &str) -> String {
    text.trim()
        .split("\n\n")
        .map(|p| {
            format!(
                "<p>{}</p>",
                escape(p.trim_end())
                    .replace("\r\n", "<br>")
                    .replace('\n', "<br>")
            )
        })
        .collect()
}

/// The identity a reply should come from: one whose address the message was sent to (To, Cc,
/// then delivery headers of forwarded mail), else the receiving account's, else the first.
pub fn reply_identity(
    identities: &[JsonValue],
    to_cc: &str,
    rcpt: &str,
    account_email: &str,
) -> Option<i64> {
    let email = |i: &JsonValue| text(i, "email").to_lowercase();
    let own = account_email.to_lowercase();
    let delivered = addresses(rcpt).into_iter().filter(|a| *a != own);
    let candidates: Vec<String> = addresses(to_cc).into_iter().chain(delivered).collect();
    candidates
        .iter()
        .find_map(|c| identities.iter().find(|i| email(i) == *c))
        .or_else(|| identities.iter().find(|i| email(i) == own))
        .or(identities.first())
        .and_then(|i| i["id"].as_i64())
}

/// Creates a draft: empty, or a reply / reply all / forward of a stored message.
pub async fn create(db: &Db, new: NewDraft) -> Result<JsonValue> {
    let identities = rows(
        db,
        "SELECT id, name, email FROM identities ORDER BY position, id",
        vec![],
    )
    .await?;
    let mut d = serde_json::json!({ "identity_id": identities.first().map(|i| i["id"].clone()), "to": "", "cc": "",
                                    "subject": "", "html": "", "refs": "", "thread": "" });
    let mode = new.mode.unwrap_or_default().to_lowercase();
    let mut forwarded = vec![];
    if let Some(source) = new.source_id {
        let s = row(
            db,
            "SELECT m.*, a.email AS account_email FROM messages m LEFT JOIN accounts a ON a.id = m.account_id WHERE m.id = ?",
            vals![source],
        )
        .await?;
        let identity = reply_identity(
            &identities,
            &format!("{}, {}", text(&s, "to_addr"), text(&s, "cc")),
            &text(&s, "rcpt"),
            &text(&s, "account_email"),
        );
        let own: Vec<String> = identities
            .iter()
            .map(|i| text(i, "email").to_lowercase())
            .chain([text(&s, "account_email")])
            .collect();
        let from = text(&s, "from_email");
        let sender = match (text(&s, "reply_to"), text(&s, "from_name")) {
            (reply_to, _) if !reply_to.is_empty() => reply_to,
            _ if own.contains(&from) => text(&s, "to_addr"),
            (_, name) if !name.is_empty() => format!("{name} <{from}>"),
            _ => from.clone(),
        };
        let raw = if s["state"].is_null() {
            mail::raw(db, source).await.unwrap_or_default()
        } else {
            vec![]
        };
        let parsed = MessageParser::new().parse(&raw);
        let body = match &parsed {
            Some(msg) => msg.body_text(0).unwrap_or_default().into_owned(),
            None => mail_parser::html_to_text(&text(&s, "html")),
        };
        let offset = chrono::FixedOffset::west_opt(new.tz.unwrap_or(0) as i32 * 60)
            .unwrap_or(chrono::FixedOffset::east_opt(0).expect("utc"));
        let date = chrono::DateTime::from_timestamp_millis(s["date"].as_i64().unwrap_or_default())
            .unwrap_or_default()
            .with_timezone(&offset)
            .format("%a, %b %-d, %Y at %-I:%M %p");
        let who = escape(&if text(&s, "from_name").is_empty() {
            from.clone()
        } else {
            format!("{} <{from}>", text(&s, "from_name"))
        });
        let subject = text(&s, "subject");
        let prefixed = |prefix: &str| {
            let has = subject.to_lowercase().starts_with(&prefix.to_lowercase());
            if has {
                subject.clone()
            } else {
                format!("{prefix} {subject}")
            }
        };
        d["identity_id"] = identity.into();
        d["thread"] = s["thread"].clone();
        if mode == "forward" {
            d["subject"] = prefixed("Fwd:").into();
            d["html"] = format!(
                "<p></p><p>---------- Forwarded message ---------<br>From: {who}<br>Date: {date}<br>Subject: {}<br>To: {}</p>{}",
                escape(&subject), escape(&text(&s, "to_addr")), paragraphs(&body)
            )
            .into();
            if let Some(msg) = &parsed {
                forwarded = mail::files(msg)
                    .map(|p| {
                        (
                            p.attachment_name().unwrap_or("attachment").to_string(),
                            mail::mime(&p),
                            p.decoded().into_owned(),
                        )
                    })
                    .collect();
            }
        } else {
            let mut cc = vec![];
            if mode == "reply all" {
                let taken: Vec<String> = addresses(&sender).into_iter().chain(own).collect();
                for part in format!("{}, {}", text(&s, "to_addr"), text(&s, "cc")).split(',') {
                    if addresses(part).first().is_some_and(|a| !taken.contains(a)) {
                        cc.push(part.trim().to_string());
                    }
                }
            }
            d["to"] = sender.into();
            d["cc"] = cc.join(", ").into();
            d["subject"] = prefixed("Re:").into();
            d["refs"] = format!("{} {}", text(&s, "refs"), text(&s, "message_id"))
                .trim()
                .into();
            d["html"] = format!(
                "<p></p><p>On {date}, {who} wrote:</p><blockquote>{}</blockquote>",
                paragraphs(&body)
            )
            .into();
        }
    }
    let identity = match d["identity_id"].as_i64() {
        Some(id) => {
            row(
                db,
                "SELECT name, email FROM identities WHERE id = ?",
                vals![id],
            )
            .await?
        }
        None => serde_json::json!({}),
    };
    let res = exec(
        db,
        "INSERT INTO messages (state, thread, identity_id, from_name, from_email, to_addr, cc, subject, html, refs, source_id, date) \
         VALUES ('draft', ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        vals![
            text(&d, "thread"), d["identity_id"].as_i64(), text(&identity, "name"), text(&identity, "email"), text(&d, "to"),
            text(&d, "cc"), text(&d, "subject"), text(&d, "html"), text(&d, "refs"), new.source_id, now()
        ],
    )
    .await?;
    let id = res.last_insert_id() as i64;
    exec(
        db,
        "UPDATE messages SET thread = 'l:' || id WHERE id = ? AND thread = ''",
        vals![id],
    )
    .await?;
    for (name, kind, data) in forwarded {
        exec(
            db,
            "INSERT INTO attachments (message_id, name, type, data) VALUES (?, ?, ?, ?)",
            vals![id, name, kind, data],
        )
        .await?;
    }
    refresh(db, id).await?;
    get(db, id).await
}

/// Recomputes the list preview and attachment names of a draft.
async fn refresh(db: &Db, id: i64) -> Result<()> {
    exec(
        db,
        "UPDATE messages SET files = COALESCE((SELECT group_concat(name, char(10)) FROM attachments WHERE message_id = ?), ''), \
         snippet = ? WHERE id = ?",
        vals![id, mail::snippet(&mail_parser::html_to_text(&text(&row(db, "SELECT html FROM messages WHERE id = ?", vals![id]).await?, "html"))), id],
    )
    .await?;
    changed();
    Ok(())
}

pub async fn update(db: &Db, id: i64, u: DraftUpdate) -> Result<JsonValue> {
    let res = exec(
        db,
        "UPDATE messages SET identity_id = COALESCE(?, identity_id), from_name = COALESCE(?, from_name), \
         from_email = COALESCE(?, from_email), to_addr = COALESCE(?, to_addr), cc = COALESCE(?, cc), \
         bcc = COALESCE(?, bcc), subject = COALESCE(?, subject), html = COALESCE(?, html), \
         signed = COALESCE(?, signed), date = ? WHERE id = ? AND state = 'draft'",
        vals![u.identity_id, u.from_name, u.from_email, u.to, u.cc, u.bcc, u.subject, u.html, u.signed, now(), id],
    )
    .await?;
    if res.rows_affected() == 0 {
        return Err(Error::BadRequest(
            "This draft is no longer editable.".into(),
        ));
    }
    refresh(db, id).await?;
    get(db, id).await
}

pub async fn delete(db: &Db, id: i64) -> Result<()> {
    exec(
        db,
        "DELETE FROM messages WHERE id = ? AND state IN ('draft', 'failed')",
        vals![id],
    )
    .await?;
    changed();
    Ok(())
}

pub async fn attach(db: &Db, id: i64, name: &str, kind: &str, data: Vec<u8>) -> Result<JsonValue> {
    row(
        db,
        "SELECT id FROM messages WHERE id = ? AND state = 'draft'",
        vals![id],
    )
    .await?;
    let name: String = name
        .chars()
        .filter(|c| !c.is_control() && !"/\\".contains(*c))
        .take(200)
        .collect();
    let res = exec(
        db,
        "INSERT INTO attachments (message_id, name, type, data) VALUES (?, ?, ?, ?)",
        vals![id, name, kind, data],
    )
    .await?;
    refresh(db, id).await?;
    let sql = "SELECT id, name, type, length(data) AS size, 'api/attachments/' || id AS url FROM attachments WHERE id = ?";
    row(db, sql, vals![res.last_insert_id() as i64]).await
}

pub async fn detach(db: &Db, id: i64) -> Result<()> {
    let sql = "DELETE FROM attachments WHERE id = ? AND message_id IN (SELECT id FROM messages WHERE state = 'draft') RETURNING message_id";
    if let Some(r) = rows(db, sql, vals![id]).await?.first() {
        refresh(db, r["message_id"].as_i64().unwrap_or_default()).await?;
    }
    Ok(())
}

/// Queues a draft: after the undo window, or at a scheduled time (UTC milliseconds).
pub async fn send(db: &Db, id: i64, at: Option<i64>) -> Result<JsonValue> {
    let (out, _) = outbox::prepare(db, id).await.map_err(Error::BadRequest)?;
    outbox::mime(&out).map_err(Error::BadRequest)?;
    let send_at = at
        .filter(|at| *at > now())
        .unwrap_or_else(|| now() + settings().undo_seconds * 1000);
    let res = exec(
        db,
        "UPDATE messages SET state = 'queued', send_at = ?, date = ?, attempts = 0, error = NULL WHERE id = ? AND state = 'draft'",
        vals![send_at, send_at, id],
    )
    .await?;
    if res.rows_affected() == 0 {
        return Err(Error::BadRequest("This draft was already sent.".into()));
    }
    outbox::wake();
    changed();
    Ok(serde_json::json!({ "send_at": send_at }))
}

/// Undo send, cancel a scheduled message or recover a failed one: it returns to Drafts.
pub async fn cancel(db: &Db, id: i64) -> Result<()> {
    let res = exec(
        db,
        "UPDATE messages SET state = 'draft', send_at = NULL, error = NULL, date = ? WHERE id = ? AND state IN ('queued', 'failed')",
        vals![now(), id],
    )
    .await?;
    if res.rows_affected() == 0 {
        return Err(Error::BadRequest(
            "Too late: this message is already being sent.".into(),
        ));
    }
    changed();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_come_from_the_address_mail_was_sent_to() {
        let ids = vec![
            serde_json::json!({"id": 1, "email": "accountA@gmail.com"}),
            serde_json::json!({"id": 4, "email": "hireme@ebra.dev"}),
        ];
        // Forwarded alias mail: matched through the delivery headers.
        assert_eq!(
            reply_identity(
                &ids,
                "Sam <sam@x.com>",
                " accounta@gmail.com hireme@ebra.dev ",
                "accounta@gmail.com"
            ),
            Some(4)
        );
        assert_eq!(
            reply_identity(&ids, "hireme@ebra.dev", " ", "accounta@gmail.com"),
            Some(4)
        );
        // No identity for x@queensu.ca: fall back to the receiving account.
        assert_eq!(
            reply_identity(&ids, "x@queensu.ca", " x@queensu.ca ", "accountA@gmail.com"),
            Some(1)
        );
        assert_eq!(paragraphs("a <b>\n\nc"), "<p>a &lt;b&gt;</p><p>c</p>");
    }
}
