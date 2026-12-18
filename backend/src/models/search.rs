//! Mailbox views, virtual folders and the search syntax shared with the frontend
//! (`from: to: subject: filename: account: is: has: after: before: in:` plus words).
use loco_rs::Result;
use sea_orm::{JsonValue, Value};
use serde::Deserialize;

use super::{Db, rows, scalar, text};

#[derive(Debug, Default, Deserialize)]
pub struct Filter {
    pub view: Option<String>,
    pub account: Option<i64>,
    pub folder: Option<i64>,
    pub vfolder: Option<i64>,
    pub unread: Option<bool>,
    pub scheduled: Option<bool>,
    pub q: Option<String>,
    pub offset: Option<u64>,
    pub limit: Option<u64>,
    pub ids: Option<bool>,
}

/// A conjunction of SQL conditions over `messages m` with their parameters.
#[derive(Default)]
pub struct Where {
    pub sql: Vec<String>,
    pub vals: Vec<Value>,
}

impl Where {
    pub fn and(&mut self, sql: impl Into<String>, vals: Vec<Value>) {
        self.sql.push(sql.into());
        self.vals.extend(vals);
    }
    fn and_where(&mut self, prefix: &str, other: Where) {
        self.and(format!("{prefix}({})", other.to_sql()), other.vals);
    }
    pub fn to_sql(&self) -> String {
        if self.sql.is_empty() {
            "1".into()
        } else {
            self.sql.join(" AND ")
        }
    }
}

/// Messages with a location in a folder of this role.
fn located(role: &str, account: Option<i64>) -> String {
    let scope = account
        .map(|a| format!(" AND f.account_id = {a}"))
        .unwrap_or_default();
    format!(
        "m.id IN (SELECT l.message_id FROM locations l JOIN folders f ON f.id = l.folder_id \
         WHERE f.role = '{role}'{scope})"
    )
}

const OUTGOING: &str = "m.state IN ('queued', 'sending', 'failed')";

/// The condition for a standard mailbox, unified or within one account.
pub fn view(name: &str, account: Option<i64>) -> String {
    let at = |role| located(role, account);
    match name {
        "starred" => format!(
            "m.starred = 1 AND (m.state IS NULL OR m.state = 'sent') AND NOT {} AND NOT {}",
            at("trash"),
            at("junk")
        ),
        "drafts" if account.is_some() => at("drafts"),
        "drafts" => format!("(m.state = 'draft' OR {})", at("drafts")),
        "sent" => {
            let own = account.map_or("1".into(), |a| {
                format!("m.identity_id IN (SELECT i.id FROM identities i JOIN accounts a ON lower(a.email) = lower(i.email) WHERE a.id = {a})")
            });
            format!(
                "({} OR ((m.state = 'sent' OR {OUTGOING}) AND {own}))",
                at("sent")
            )
        }
        "archive" => format!(
            "({} OR ({} AND NOT {} AND NOT {} AND NOT {} AND NOT {} AND NOT {}))",
            at("archive"),
            at("all"),
            at("inbox"),
            at("sent"),
            at("drafts"),
            at("trash"),
            at("junk")
        ),
        "spam" | "junk" => at("junk"),
        "trash" => at("trash"),
        _ => at("inbox"),
    }
}

fn like(value: &str) -> Value {
    let escaped = value
        .to_lowercase()
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{escaped}%").into()
}

/// Splits a query into `key:value` operators and free words ("quoted phrases" kept whole).
pub fn parse(query: &str) -> (Vec<(String, String)>, Vec<String>) {
    let (mut fields, mut words) = (vec![], vec![]);
    let mut chars = query.chars().peekable();
    while chars.peek().is_some() {
        let mut token = String::new();
        let mut quoted = false;
        while let Some(&c) = chars.peek() {
            chars.next();
            if c == '"' {
                quoted = !quoted;
                token.push(c);
            } else if c.is_whitespace() && !quoted {
                break;
            } else {
                token.push(c);
            }
        }
        if token.is_empty() {
            continue;
        }
        match token.split_once(':') {
            Some((key, value))
                if !key.starts_with('"') && OPERATORS.contains(&key.to_lowercase().as_str()) =>
            {
                fields.push((key.to_lowercase(), value.trim_matches('"').to_string()))
            }
            _ => words.push(token),
        }
    }
    (fields, words)
}

const OPERATORS: [&str; 10] = [
    "from", "to", "subject", "filename", "account", "is", "has", "after", "before", "in",
];

/// Milliseconds from `after:`/`before:` values: epoch milliseconds, or an ISO date or time in UTC.
fn timestamp(value: &str) -> Option<i64> {
    if let Ok(ms) = value.parse() {
        return Some(ms);
    }
    let value = if value.len() == 10 {
        format!("{value}T00:00")
    } else {
        value.to_string()
    };
    chrono::NaiveDateTime::parse_from_str(&value, "%Y-%m-%dT%H:%M")
        .ok()
        .map(|t| t.and_utc().timestamp_millis())
}

/// Conditions for a search query. Unknown operator values match nothing rather than everything.
pub fn query(q: &str) -> Where {
    let (fields, words) = parse(q);
    let mut w = Where::default();
    for (key, value) in fields {
        let v = value.to_lowercase();
        match key.as_str() {
            "from" => w.and("lower(m.from_name || ' ' || m.from_email) LIKE ? ESCAPE '\\'", vals![like(&v)]),
            "to" => w.and("lower(m.to_addr || ' ' || m.cc || ' ' || m.rcpt) LIKE ? ESCAPE '\\'", vals![like(&v)]),
            "subject" => w.and("lower(m.subject) LIKE ? ESCAPE '\\'", vals![like(&v)]),
            "filename" => w.and("lower(m.files) LIKE ? ESCAPE '\\'", vals![like(&v)]),
            "account" if v.len() == 1 && v.as_bytes()[0].is_ascii_lowercase() => w.and(
                "m.account_id = (SELECT id FROM accounts ORDER BY position, id LIMIT 1 OFFSET ?)",
                vals![(v.as_bytes()[0] - b'a') as i64],
            ),
            "account" => w.and(
                "m.account_id IN (SELECT id FROM accounts WHERE lower(email) = ? OR lower(name) = ?)",
                vals![v.clone(), v],
            ),
            "is" if v == "unread" => w.and("m.unread = 1", vec![]),
            "is" if v == "read" => w.and("m.unread = 0", vec![]),
            "is" if v == "starred" => w.and("m.starred = 1", vec![]),
            "has" if v.starts_with("attachment") => w.and("m.files <> ''", vec![]),
            "after" | "before" => match timestamp(&value) {
                Some(ms) => w.and(if key == "after" { "m.date >= ?" } else { "m.date < ?" }, vals![ms]),
                None => w.and("0", vec![]),
            },
            "in" => w.and(view(&v, None), vec![]),
            _ => w.and("0", vec![]),
        }
    }
    // Every word must appear (prefix match); quoted phrases match exactly.
    let terms: Vec<String> = words
        .iter()
        .filter(|word| word.chars().any(char::is_alphanumeric))
        .map(|word| {
            let phrase = word.starts_with('"');
            let inner = word.trim_matches('"').replace('"', "\"\"");
            if phrase {
                format!("\"{inner}\"")
            } else {
                format!("\"{inner}\"*")
            }
        })
        .collect();
    if !terms.is_empty() {
        w.and(
            "m.id IN (SELECT rowid FROM search WHERE search MATCH ?)",
            vals![terms.join(" ")],
        );
    }
    w
}

/// The matching rule of a virtual folder: receiving account, recipient patterns
/// (`*` wildcards) checked against To, Cc and delivery headers, and an optional query.
pub fn vfolder(vf: &JsonValue) -> Where {
    let mut w = Where::default();
    if let Some(account) = vf["account_id"].as_i64() {
        w.and("m.account_id = ?", vals![account]);
    }
    let patterns: Vec<String> = text(vf, "recipients")
        .split([',', ' ', ';', '\n'])
        .filter(|p| !p.is_empty())
        .map(|p| format!("% {} %", p.to_lowercase().replace('*', "%")))
        .collect();
    if !patterns.is_empty() {
        let any = vec!["m.rcpt LIKE ?"; patterns.len()].join(" OR ");
        w.and(
            format!("({any})"),
            patterns.into_iter().map(Into::into).collect(),
        );
    }
    let q = text(vf, "query");
    if !q.trim().is_empty() {
        w.and_where("", query(&q));
    }
    if w.sql.len() == usize::from(vf["account_id"].is_i64()) {
        w.and("0", vec![]); // No criteria: match nothing rather than the whole account.
    }
    w
}

pub async fn vfolders(db: &Db) -> Result<Vec<JsonValue>> {
    rows(db, "SELECT * FROM vfolders ORDER BY position, id", vec![]).await
}

/// The conditions selecting a mailbox page's messages.
pub fn build(f: &Filter, vfolders: &[JsonValue]) -> Where {
    let mut w = Where::default();
    if let Some(q) = f.q.as_deref().filter(|q| !q.trim().is_empty()) {
        w = query(q);
    } else if let Some(id) = f.vfolder {
        w.and(view("inbox", None), vec![]);
        let vf = vfolders.iter().find(|v| v["id"].as_i64() == Some(id));
        match vf {
            Some(vf) => w.and_where("", vfolder(vf)),
            None => w.and("0", vec![]),
        }
    } else if let Some(folder) = f.folder {
        w.and(
            "m.id IN (SELECT message_id FROM locations WHERE folder_id = ?)",
            vals![folder],
        );
    } else {
        let name = f.view.as_deref().unwrap_or("inbox");
        w.and(view(name, f.account), vec![]);
        if name == "inbox" {
            for vf in vfolders.iter().filter(|v| v["keep"].as_i64() == Some(0)) {
                w.and_where("NOT ", vfolder(vf));
            }
        }
    }
    if f.unread == Some(true) {
        w.and("m.unread = 1", vec![]);
    }
    if f.scheduled == Some(true) {
        w.and(OUTGOING, vec![]);
    }
    w
}

pub const SUMMARY: &str = "m.id, m.from_name AS name, m.from_email AS email, m.subject, m.snippet, \
    m.date AS time, m.account_id AS account, m.unread, m.starred AS star, m.files <> '' AS files, \
    m.state, m.send_at AS scheduled, m.error, \
    (SELECT COUNT(*) FROM messages t WHERE t.thread = m.thread AND (t.state IS NULL OR t.state = 'sent')) AS thread";

pub async fn list(db: &Db, f: &Filter) -> Result<JsonValue> {
    let w = build(f, &vfolders(db).await?);
    let sql = w.to_sql();
    if f.ids == Some(true) {
        let ids = rows(
            db,
            &format!("SELECT m.id FROM messages m WHERE {sql}"),
            w.vals,
        )
        .await?;
        return Ok(ids.into_iter().map(|r| r["id"].clone()).collect());
    }
    let total = scalar(
        db,
        &format!("SELECT COUNT(*) FROM messages m WHERE {sql}"),
        w.vals.clone(),
    )
    .await?;
    let mut vals = w.vals;
    vals.extend(vals![
        f.limit.unwrap_or(10).min(200) as i64,
        f.offset.unwrap_or(0) as i64
    ]);
    let items = rows(
        db,
        &format!("SELECT {SUMMARY} FROM messages m WHERE {sql} ORDER BY m.date DESC, m.id DESC LIMIT ? OFFSET ?"),
        vals,
    )
    .await?;
    Ok(serde_json::json!({ "total": total, "items": items }))
}

/// Unread count for a mailbox; used for the sidebar badges.
pub async fn unread(db: &Db, f: Filter, vfolders: &[JsonValue]) -> Result<i64> {
    let w = build(
        &Filter {
            unread: Some(true),
            ..f
        },
        vfolders,
    );
    scalar(
        db,
        &format!("SELECT COUNT(*) FROM messages m WHERE {}", w.to_sql()),
        w.vals,
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_operators_and_phrases() {
        let (fields, words) =
            parse(r#"from:maya subject:"brand guide" hello "exact phrase" note:x"#);
        assert_eq!(
            fields,
            [
                ("from".into(), "maya".into()),
                ("subject".into(), "brand guide".into())
            ]
        );
        assert_eq!(words, ["hello", "\"exact phrase\"", "note:x"]);
    }

    #[test]
    fn vfolder_matches_recipients_with_wildcards() {
        let vf = serde_json::json!({"account_id": 1, "recipients": "hireme@ebra.dev, *@queensu.ca", "query": ""});
        let w = vfolder(&vf);
        assert_eq!(
            w.to_sql(),
            "m.account_id = ? AND (m.rcpt LIKE ? OR m.rcpt LIKE ?)"
        );
        assert_eq!(w.vals[2], Value::from("% %@queensu.ca %"));
        // A folder without criteria never swallows the whole inbox.
        let empty = vfolder(&serde_json::json!({"account_id": 1, "recipients": "", "query": " "}));
        assert!(empty.to_sql().ends_with("AND 0"));
    }

    #[test]
    fn unknown_values_match_nothing() {
        assert_eq!(query("has:nothing").to_sql(), "0");
        assert_eq!(
            query("after:2026-12-01").vals[0],
            Value::from(1_796_083_200_000_i64)
        );
    }
}
