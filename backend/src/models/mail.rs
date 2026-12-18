//! Received mail: parsing, storage, threading, safe rendering and mailbox actions.
use std::collections::HashMap;

use loco_rs::{Error, Result};
use mail_parser::{AddressList, MessageParser, MessagePart};
use sea_orm::{ConnectionTrait, JsonValue};
use serde::Deserialize;
use serde_json::json;

use super::{Db, addresses, changed, exec, now, row, rows, scalar, search::SUMMARY, sync, text};

/// Headers that can reveal the address a forwarded message was originally sent to.
const DELIVERY_HEADERS: [&str; 8] = [
    "Delivered-To",
    "X-Original-To",
    "X-Forwarded-To",
    "X-Forwarded-For",
    "Envelope-To",
    "X-Envelope-To",
    "Original-Recipient",
    "Resent-To",
];

#[derive(Debug, Default)]
pub struct Parsed {
    pub subject: String,
    pub from_name: String,
    pub from_email: String,
    pub to: String,
    pub cc: String,
    pub reply_to: String,
    pub rcpt: String,
    pub message_id: Option<String>,
    pub refs: Vec<String>,
    pub date: Option<i64>,
    pub files: String,
    pub snippet: String,
    pub body: String,
}

fn display(list: Option<AddressList<'_>>) -> String {
    let format = |m: mail_parser::Mailbox<'_>| {
        let address = m.address().unwrap_or_default();
        match m.name() {
            Some(name) if !name.is_empty() => format!("{name} <{address}>"),
            _ => address.to_string(),
        }
    };
    list.map(|l| l.mailboxes().map(format).collect::<Vec<_>>().join(", "))
        .unwrap_or_default()
}

/// Attachment parts shown as files: everything outside the bodies except inline images.
pub fn files<'m>(msg: &'m mail_parser::Message<'m>) -> impl Iterator<Item = MessagePart<'m>> {
    msg.root().attachments().filter(|p| {
        p.content_id().is_none() || p.content_disposition().is_some_and(|d| d.is_attachment())
    })
}

pub fn parse(raw: &[u8]) -> Parsed {
    let Some(msg) = MessageParser::new().parse(raw) else {
        return Parsed::default();
    };
    let from = msg.from().and_then(|f| f.first());
    let mut rcpt: Vec<String> = [msg.to(), msg.cc(), msg.bcc()]
        .into_iter()
        .flatten()
        .flat_map(|l| {
            l.mailboxes()
                .filter_map(|m| m.address().map(str::to_lowercase))
                .collect::<Vec<_>>()
        })
        .collect();
    for name in DELIVERY_HEADERS {
        for header in msg.headers().all(name) {
            rcpt.extend(addresses(&String::from_utf8_lossy(header.raw_value())));
        }
    }
    rcpt.extend(
        msg.all_received()
            .filter_map(|r| r.for_())
            .flat_map(addresses),
    );
    rcpt.sort();
    rcpt.dedup();
    let ids = |l: Option<mail_parser::TextList<'_>>| {
        l.map(|l| l.iter().map(String::from).collect::<Vec<_>>())
            .unwrap_or_default()
    };
    let mut refs = ids(msg.references());
    for id in ids(msg.in_reply_to()) {
        if !refs.contains(&id) {
            refs.push(id);
        }
    }
    let body = msg.body_text(0).unwrap_or_default();
    Parsed {
        subject: msg.subject().unwrap_or_default().to_string(),
        from_name: from.and_then(|f| f.name()).unwrap_or_default().to_string(),
        from_email: from
            .and_then(|f| f.address())
            .unwrap_or_default()
            .to_lowercase(),
        to: display(msg.to()),
        cc: display(msg.cc()),
        reply_to: display(msg.reply_to()),
        rcpt: format!(" {} ", rcpt.join(" ")),
        message_id: msg.message_id().map(String::from),
        refs,
        date: msg.date().map(|d| d.to_timestamp() * 1000),
        files: files(&msg)
            .filter_map(|p| p.attachment_name().map(String::from))
            .collect::<Vec<_>>()
            .join("\n"),
        snippet: snippet(&body),
        body: body.chars().take(200_000).collect(),
    }
}

pub fn snippet(text: &str) -> String {
    let lines = text.lines().filter(|l| !l.trim_start().starts_with('>'));
    lines
        .flat_map(str::split_whitespace)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
}

/// A message seen in a remote folder.
pub struct Incoming<'a> {
    pub account: i64,
    pub folder: i64,
    pub uid: u32,
    /// Provider message identity (Gmail X-GM-MSGID, RFC 8474 EMAILID), if any.
    pub remote_id: Option<String>,
    pub remote_thread: Option<String>,
    pub unread: bool,
    pub starred: bool,
    pub internal_date: i64,
    pub size: i64,
    /// The message header; bodies are stored separately by `store_body`.
    pub data: &'a [u8],
}

/// Identity of a message within an account, independent of folder and UID, so that copies
/// in several folders (Gmail labels) and moves map to one stable Mailrr message.
pub fn dedupe_key(remote_id: Option<&str>, p: &Parsed, fallback: &str) -> String {
    match (remote_id, &p.message_id) {
        (Some(id), _) => format!("r:{id}"),
        (None, Some(mid)) => format!("h:{mid}|{}|{}", p.date.unwrap_or_default(), p.from_email),
        (None, None) => format!("u:{fallback}"),
    }
}

/// The conversation of a new message: provider thread, else the thread of a referenced message.
pub async fn thread_of(
    db: &impl ConnectionTrait,
    remote: Option<&str>,
    p: &Parsed,
    key: &str,
) -> Result<String> {
    if let Some(thread) = remote {
        return Ok(format!("r:{thread}"));
    }
    for id in p.refs.iter().rev() {
        let found = rows(
            db,
            "SELECT thread FROM messages WHERE message_id = ? LIMIT 1",
            vals![id.as_str()],
        )
        .await?;
        if let Some(r) = found.first() {
            return Ok(text(r, "thread"));
        }
    }
    // Keyed by the conversation's root (first reference), so a root that arrives after its
    // replies still joins them.
    Ok(match (p.refs.first(), &p.message_id) {
        (Some(root), _) | (None, Some(root)) => format!("m:{root}"),
        (None, None) => format!("k:{key}"),
    })
}

/// Stores a fetched message, or links a new location to the existing message.
/// Returns the message id and whether it is new.
pub async fn ingest(
    db: &impl ConnectionTrait,
    m: Incoming<'_>,
    fallback: &str,
) -> Result<(i64, bool)> {
    let p = parse(m.data);
    let key = dedupe_key(m.remote_id.as_deref(), &p, fallback);
    let existing = rows(
        db,
        "SELECT id FROM messages WHERE account_id = ? AND key = ?",
        vals![m.account, key.as_str()],
    )
    .await?;
    let (id, new) = if let Some(r) = existing.first() {
        let id = r["id"].as_i64().unwrap_or_default();
        exec(
            db,
            "UPDATE messages SET unread = ?, starred = ? WHERE id = ?",
            vals![m.unread, m.starred, id],
        )
        .await?;
        (id, false)
    } else {
        let thread = thread_of(db, m.remote_thread.as_deref(), &p, &key).await?;
        let res = exec(
            db,
            "INSERT INTO messages (account_id, key, thread, message_id, refs, subject, from_name, from_email, \
             to_addr, cc, reply_to, rcpt, date, unread, starred, files, snippet, body, size) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            vals![
                m.account, key, thread, p.message_id.clone(), p.refs.join(" "), p.subject, p.from_name.clone(),
                p.from_email.clone(), p.to.clone(), p.cc.clone(), p.reply_to, p.rcpt, p.date.unwrap_or(m.internal_date),
                m.unread, m.starred, p.files, p.snippet, p.body, m.size
            ],
        )
        .await?;
        let id = res.last_insert_id() as i64;
        remember(db, &p.from_name, &p.from_email).await?;
        // A copy of a message Mailrr sent itself arrived in a Sent folder: keep only the synced copy.
        if let Some(mid) = &p.message_id {
            exec(
                db,
                "DELETE FROM messages WHERE state = 'sent' AND message_id = ?",
                vals![mid.as_str()],
            )
            .await?;
        }
        (id, true)
    };
    exec(
        db,
        "INSERT OR REPLACE INTO locations (folder_id, uid, message_id) VALUES (?, ?, ?)",
        vals![m.folder, m.uid, id],
    )
    .await?;
    Ok((id, new))
}

/// Stores a body fetched after the header and refreshes the fields derived from it.
pub async fn store_body(db: &impl ConnectionTrait, id: i64, raw: &[u8]) -> Result<()> {
    let p = parse(raw);
    exec(
        db,
        "INSERT OR REPLACE INTO bodies (message_id, raw) VALUES (?, ?)",
        vals![id, raw.to_vec()],
    )
    .await?;
    exec(
        db,
        "UPDATE messages SET snippet = ?, body = ?, files = ? WHERE id = ?",
        vals![p.snippet, p.body, p.files, id],
    )
    .await?;
    Ok(())
}

/// Contact autocomplete learns from correspondence.
pub async fn remember(db: &impl ConnectionTrait, name: &str, email: &str) -> Result<()> {
    if email.contains('@') && !email.contains("noreply") && !email.contains("no-reply") {
        exec(
            db,
            "INSERT INTO contacts (email, name, last) VALUES (?, ?, ?) ON CONFLICT (email) DO UPDATE \
             SET uses = uses + 1, last = excluded.last, name = CASE WHEN excluded.name = '' THEN name ELSE excluded.name END",
            vals![email.to_lowercase(), name, now()],
        )
        .await?;
    }
    Ok(())
}

pub async fn contacts(db: &Db, q: &str) -> Result<Vec<JsonValue>> {
    let like = format!("%{}%", q.to_lowercase());
    rows(
        db,
        "SELECT name, email FROM contacts WHERE email LIKE ? OR lower(name) LIKE ? ORDER BY uses DESC, last DESC LIMIT 4",
        vals![like.clone(), like],
    )
    .await
}

/// The raw message, fetched from the server first when only the header was synchronized.
pub async fn raw(db: &Db, id: i64) -> Result<Vec<u8>> {
    let body = db
        .query_one_raw(super::stmt(
            "SELECT raw FROM bodies WHERE message_id = ?",
            vals![id],
        ))
        .await?;
    match body {
        Some(r) => Ok(r.try_get_by_index(0)?),
        None => sync::fetch_body(db, id).await,
    }
}

/// Received HTML is untrusted: sanitized here, then rendered in a sandboxed iframe.
/// Inline (cid:) images point at the attachment endpoint; remote images stay allowed.
pub fn sanitize(html: &str, id: i64, cids: HashMap<String, usize>) -> String {
    ammonia::Builder::default()
        .rm_clean_content_tags(&["style"])
        .add_tags(&["style", "center", "font"])
        .add_generic_attributes(&[
            "style",
            "align",
            "valign",
            "bgcolor",
            "background",
            "width",
            "height",
            "border",
            "cellpadding",
            "cellspacing",
            "color",
            "dir",
            "class",
        ])
        .add_tag_attributes("font", &["face", "size"])
        .add_url_schemes(&["cid", "data"])
        .link_rel(Some("noopener noreferrer"))
        .attribute_filter(move |_, attr, value| match value.strip_prefix("cid:") {
            Some(cid) if attr == "src" || attr == "background" => cids
                .get(cid)
                .map(|part| format!("api/messages/{id}/parts/{part}").into()),
            _ => Some(value.into()),
        })
        .clean(html)
        .to_string()
}

pub fn mime(part: &MessagePart<'_>) -> String {
    part.content_type()
        .map_or("application/octet-stream".into(), |c| {
            format!("{}/{}", c.ctype(), c.subtype().unwrap_or("octet-stream")).to_lowercase()
        })
}

/// Everything the reader shows for one message.
pub async fn detail(db: &Db, id: i64) -> Result<JsonValue> {
    let mut m = row(
        db,
        &format!(
            "SELECT {SUMMARY}, m.to_addr AS \"to\", m.cc, m.bcc, m.reply_to, m.thread AS thread_key, \
             m.identity_id, m.html, (SELECT email FROM accounts WHERE id = m.account_id) AS received_by, \
             (SELECT COALESCE(f.name, CASE f.role WHEN 'junk' THEN 'Spam' ELSE upper(substr(f.role, 1, 1)) || substr(f.role, 2) END, f.path) \
              FROM locations l JOIN folders f ON f.id = l.folder_id WHERE l.message_id = m.id \
              ORDER BY f.role IS NULL, f.role = 'all' LIMIT 1) AS box \
             FROM messages m WHERE m.id = ?"
        ),
        vals![id],
    )
    .await?;
    if m["state"].is_string() {
        // Outgoing mail written in Mailrr: its own HTML and uploaded attachments.
        let html = text(&m, "html");
        m["html"] = sanitize(&html, id, HashMap::new()).into();
        m["attachments"] = rows(
            db,
            "SELECT id, name, type, length(data) AS size, 'api/attachments/' || id AS url FROM attachments WHERE message_id = ?",
            vals![id],
        )
        .await?
        .into();
    } else {
        let raw = raw(db, id).await?;
        let msg = MessageParser::new()
            .parse(&raw)
            .ok_or_else(|| Error::string("unreadable message"))?;
        let cids = msg
            .parts()
            .filter_map(|p| {
                p.content_id()
                    .map(|c| (c.trim_matches(['<', '>']).to_string(), p.id() as usize))
            })
            .collect();
        match msg.body_html(0).filter(|_| {
            msg.root()
                .html_body()
                .any(|p| p.is_content_type("text", "html"))
        }) {
            Some(html) => m["html"] = sanitize(&html, id, cids).into(),
            None => m["text"] = msg.body_text(0).unwrap_or_default().into_owned().into(),
        }
        let attachments: Vec<JsonValue> = files(&msg)
            .map(|p| {
                let part = p.id() as usize;
                json!({ "id": part, "name": p.attachment_name().unwrap_or("attachment"), "type": mime(&p),
                        "size": p.decoded_len(), "url": format!("api/messages/{id}/parts/{part}") })
            })
            .collect();
        m["attachments"] = attachments.into();
    }
    m["history"] = rows(
        db,
        &format!(
            "SELECT {SUMMARY} FROM messages m WHERE m.thread = ? AND m.id <> ? AND m.date <= ? \
             AND (m.state IS NULL OR m.state = 'sent') ORDER BY m.date LIMIT 50"
        ),
        vals![text(&m, "thread_key"), id, m["time"].as_i64()],
    )
    .await?
    .into();
    Ok(m)
}

/// One MIME part of a received message, for downloads and inline images.
pub async fn part(db: &Db, id: i64, part: usize) -> Result<(String, String, Vec<u8>)> {
    let raw = raw(db, id).await?;
    let msg = MessageParser::new().parse(&raw).ok_or(Error::NotFound)?;
    let p = msg
        .part(part as _)
        .filter(|p| !p.is_multipart())
        .ok_or(Error::NotFound)?;
    Ok((
        p.attachment_name().unwrap_or("attachment").to_string(),
        mime(&p),
        p.decoded().into_owned(),
    ))
}

#[derive(Debug, Deserialize)]
pub struct Action {
    pub ids: Vec<i64>,
    pub unread: Option<bool>,
    pub star: Option<bool>,
    /// inbox, archive, spam, trash or a folder id.
    pub to: Option<String>,
    /// Permanent deletion (from Trash or Spam).
    pub delete: Option<bool>,
}

/// Applies a mailbox action locally at once and queues the matching IMAP changes.
pub async fn act(db: &Db, a: Action) -> Result<()> {
    let mut accounts = vec![];
    for &id in &a.ids {
        let Ok(m) = row(
            db,
            "SELECT account_id, state FROM messages WHERE id = ?",
            vals![id],
        )
        .await
        else {
            continue;
        };
        let account = m["account_id"].as_i64();
        let locations = rows(
            db,
            "SELECT l.folder_id, l.uid, f.role, f.account_id FROM locations l JOIN folders f ON f.id = l.folder_id \
             WHERE l.message_id = ? AND l.uid > 0 ORDER BY f.role = 'all', f.role IS NULL, f.role <> 'inbox'",
            vals![id],
        )
        .await?;
        let queue = async |folder: &JsonValue, op: &str, arg: String| {
            let sql =
                "INSERT INTO ops (account_id, folder_id, uid, op, arg) VALUES (?, ?, ?, ?, ?)";
            let v = vals![
                folder["account_id"].as_i64(),
                folder["folder_id"].as_i64(),
                folder["uid"].as_i64(),
                op,
                arg
            ];
            exec(db, sql, v).await.map(|r| r.last_insert_id() as i64)
        };
        for (flag, value) in [("\\Seen", a.unread.map(|u| !u)), ("\\Flagged", a.star)] {
            let Some(on) = value else { continue };
            let column = if flag == "\\Seen" {
                "unread"
            } else {
                "starred"
            };
            exec(
                db,
                &format!("UPDATE messages SET {column} = ? WHERE id = ?"),
                vals![(column == "unread") != on, id],
            )
            .await?;
            for l in &locations {
                queue(l, "flag", format!("{}{flag}", if on { '+' } else { '-' })).await?;
            }
        }
        let local = m["state"].is_string() || account.is_none();
        if a.delete == Some(true) || (local && a.to.as_deref() == Some("trash")) {
            for l in &locations {
                queue(l, "delete", String::new()).await?;
            }
            exec(db, "DELETE FROM messages WHERE id = ?", vals![id]).await?;
        } else if let (Some(to), Some(account), Some(source)) = (&a.to, account, locations.first())
        {
            let dest = match to.parse::<i64>() {
                Ok(folder) => {
                    rows(
                        db,
                        "SELECT id, path, role FROM folders WHERE id = ? AND account_id = ?",
                        vals![folder, account],
                    )
                    .await?
                }
                Err(_) => {
                    let role = if to == "spam" { "junk" } else { to.as_str() };
                    let sql = "SELECT id, path, role FROM folders WHERE account_id = ? AND (role = ? OR (? = 'archive' AND role = 'all')) \
                               ORDER BY role = 'all' LIMIT 1";
                    rows(db, sql, vals![account, role, role]).await?
                }
            };
            let Some(dest) = dest.first() else { continue };
            if dest["id"] == source["folder_id"]
                || (dest["role"] == "all" && source["role"] != "inbox")
            {
                continue;
            }
            let op = queue(source, "move", text(dest, "path")).await?;
            exec(
                db,
                "DELETE FROM locations WHERE folder_id = ? AND uid = ?",
                vals![source["folder_id"].as_i64(), source["uid"].as_i64()],
            )
            .await?;
            // Placeholder until the next sync learns the message's UID in the destination.
            exec(
                db,
                "INSERT INTO locations (folder_id, uid, message_id) VALUES (?, ?, ?)",
                vals![dest["id"].as_i64(), -op, id],
            )
            .await?;
        }
        accounts.extend(account);
    }
    accounts.dedup();
    for account in accounts {
        sync::wake(account);
    }
    changed();
    Ok(())
}

/// Messages that left every folder (deleted or moved elsewhere remotely) are dropped once
/// nothing is pending for the account.
pub async fn collect_orphans(db: &impl ConnectionTrait, account: i64) -> Result<()> {
    if scalar(
        db,
        "SELECT COUNT(*) FROM ops WHERE account_id = ?",
        vals![account],
    )
    .await?
        == 0
    {
        exec(
            db,
            "DELETE FROM messages WHERE account_id = ? AND state IS NULL AND id NOT IN (SELECT message_id FROM locations)",
            vals![account],
        )
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const RAW: &[u8] = b"From: Maya Chen <Maya@formastudio.co>\r\nTo: hireme@ebra.dev\r\n\
Delivered-To: accounta@gmail.com\r\nX-Forwarded-To: accountA@gmail.com\r\n\
Received: from mx by gmail for <hireme@ebra.dev>; Tue, 1 Dec 2026 10:00:00 +0000\r\n\
Message-ID: <abc@forma>\r\nReferences: <root@x> <mid@x>\r\nIn-Reply-To: <mid@x>\r\n\
Subject: =?utf-8?q?Forma_=E2=80=94_guidelines?=\r\nDate: Tue, 1 Dec 2026 10:00:00 +0000\r\n\
Content-Type: text/plain\r\n\r\nHey,\r\n> quoted\r\nJust wrapped up.\r\n";

    #[test]
    fn parses_recipients_threading_and_snippet() {
        let p = parse(RAW);
        assert_eq!(p.subject, "Forma — guidelines");
        assert_eq!(p.from_email, "maya@formastudio.co");
        assert_eq!(p.rcpt, " accounta@gmail.com hireme@ebra.dev ");
        assert_eq!(p.refs, ["root@x", "mid@x"]);
        assert_eq!(p.snippet, "Hey, Just wrapped up.");
    }

    #[test]
    fn dedupe_prefers_provider_identity() {
        let p = parse(RAW);
        assert_eq!(dedupe_key(Some("1789"), &p, "f:1:2"), "r:1789");
        assert_eq!(
            dedupe_key(None, &p, "f:1:2"),
            "h:abc@forma|1796119200000|maya@formastudio.co"
        );
        assert_eq!(dedupe_key(None, &Parsed::default(), "f:1:2"), "u:f:1:2");
    }

    #[test]
    fn sanitizer_strips_scripts_and_maps_inline_images() {
        let html = r#"<p onclick="x()" style="color:red">Hi<script>alert(1)</script><img src="cid:logo@x"><a href="javascript:x">l</a></p>"#;
        let clean = sanitize(html, 7, HashMap::from([("logo@x".into(), 3)]));
        assert!(
            !clean.contains("script")
                && !clean.contains("onclick")
                && !clean.contains("javascript")
        );
        assert!(clean.contains(r#"src="api/messages/7/parts/3""#) && clean.contains("color:red"));
    }
}
