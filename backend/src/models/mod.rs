//! Mailrr's domain logic. Mail data is queried with parameterized SQL through SeaORM's
//! connection: list, search and sync queries are set-based and read naturally as SQL.
pub mod compose;
pub mod mail;
pub mod outbox;
pub mod search;
pub mod sync;

use std::sync::{LazyLock, OnceLock};

use base64::{Engine, prelude::BASE64_STANDARD};
use chacha20poly1305::{
    ChaCha20Poly1305, Key, Nonce,
    aead::{Aead, Generate, KeyInit},
};
use loco_rs::{Error, Result};
use sea_orm::{
    ConnectionTrait, DatabaseConnection, DbBackend, ExecResult, JsonValue, Statement, Value,
};
use serde::Deserialize;
use tokio::sync::broadcast;

pub type Db = DatabaseConnection;

/// `settings:` from the Loco configuration.
#[derive(Debug, Clone, Deserialize)]
pub struct Settings {
    pub data: String,
    pub base_url: String,
    pub secret_key: String,
    pub undo_seconds: i64,
    pub body_days: i64,
    pub ntfy_url: String,
    pub ntfy_topic: String,
    pub ntfy_token: String,
    pub ntfy_content: String,
}

static SETTINGS: OnceLock<Settings> = OnceLock::new();
static CIPHER: OnceLock<ChaCha20Poly1305> = OnceLock::new();
static EVENTS: LazyLock<broadcast::Sender<()>> = LazyLock::new(|| broadcast::channel(16).0);

/// Shared HTTPS client for Resend and ntfy (certificates verified with the system roots).
pub static HTTP: LazyLock<reqwest::Client> = LazyLock::new(reqwest::Client::new);

pub fn settings() -> &'static Settings {
    SETTINGS.get().expect("settings are loaded at startup")
}

/// Loads settings and the credential key: `MAILRR_SECRET_KEY` (32 bytes, base64) if set,
/// otherwise `<data>/secret.key`, created on first start with owner-only permissions.
pub fn init(settings: Settings) -> Result<()> {
    let key = if settings.secret_key.is_empty() {
        let path = std::path::Path::new(&settings.data).join("secret.key");
        if !path.exists() {
            use std::{io::Write, os::unix::fs::OpenOptionsExt};
            let mut file = std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)?;
            file.write_all(&Key::generate())?;
        }
        std::fs::read(path)?
    } else {
        BASE64_STANDARD
            .decode(settings.secret_key.trim())
            .map_err(Error::wrap)?
    };
    let key = Key::try_from(key.as_slice())
        .map_err(|_| Error::string("the credential key must be exactly 32 bytes"))?;
    let _ = CIPHER.set(ChaCha20Poly1305::new(&key));
    let _ = SETTINGS.set(settings);
    Ok(())
}

pub fn encrypt(plain: &str) -> String {
    let nonce = Nonce::generate();
    let cipher = CIPHER
        .get()
        .expect("key loaded")
        .encrypt(&nonce, plain.as_bytes());
    BASE64_STANDARD.encode([nonce.as_slice(), &cipher.expect("encryption cannot fail")].concat())
}

pub fn decrypt(sealed: &str) -> Result<String> {
    let bytes = BASE64_STANDARD.decode(sealed).map_err(Error::wrap)?;
    let (nonce, cipher) = bytes
        .split_at_checked(12)
        .ok_or_else(|| Error::string("bad secret"))?;
    let plain = CIPHER.get().expect("key loaded").decrypt(
        &Nonce::try_from(nonce).map_err(|_| Error::string("bad nonce"))?,
        cipher,
    );
    let plain = plain.map_err(|_| Error::string("cannot decrypt credentials: wrong secret key"))?;
    String::from_utf8(plain).map_err(Error::wrap)
}

/// Notify open browsers (server-sent events) that mail or settings changed.
pub fn changed() {
    let _ = EVENTS.send(());
}

pub fn subscribe() -> broadcast::Receiver<()> {
    EVENTS.subscribe()
}

/// A random identifier (Message-IDs, idempotency keys).
pub fn token() -> String {
    Nonce::generate()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn now() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

pub fn stmt(sql: &str, values: Vec<Value>) -> Statement {
    Statement::from_sql_and_values(DbBackend::Sqlite, sql, values)
}

/// Rows as JSON objects. Values are read by their runtime type: SQLite gives computed
/// columns (counts, expressions) no declared type, so they would otherwise be dropped.
pub async fn rows(
    db: &impl ConnectionTrait,
    sql: &str,
    values: Vec<Value>,
) -> Result<Vec<JsonValue>> {
    let to_json = |r: &sea_orm::QueryResult| -> JsonValue {
        let names = r.column_names();
        let pairs = names.into_iter().enumerate().map(|(i, name)| {
            let v = (r
                .try_get_by_index::<Option<i64>>(i)
                .ok()
                .flatten()
                .map(JsonValue::from))
            .or_else(|| {
                r.try_get_by_index::<Option<f64>>(i)
                    .ok()
                    .flatten()
                    .map(JsonValue::from)
            })
            .or_else(|| {
                r.try_get_by_index::<Option<String>>(i)
                    .ok()
                    .flatten()
                    .map(JsonValue::from)
            });
            (name, v.unwrap_or(JsonValue::Null))
        });
        JsonValue::Object(pairs.collect())
    };
    Ok(db
        .query_all_raw(stmt(sql, values))
        .await?
        .iter()
        .map(to_json)
        .collect())
}

pub async fn row(db: &impl ConnectionTrait, sql: &str, values: Vec<Value>) -> Result<JsonValue> {
    rows(db, sql, values)
        .await?
        .into_iter()
        .next()
        .ok_or(Error::NotFound)
}

pub async fn exec(db: &impl ConnectionTrait, sql: &str, values: Vec<Value>) -> Result<ExecResult> {
    Ok(db.execute_raw(stmt(sql, values)).await?)
}

pub async fn scalar(db: &impl ConnectionTrait, sql: &str, values: Vec<Value>) -> Result<i64> {
    let row = db
        .query_one_raw(stmt(sql, values))
        .await?
        .ok_or(Error::NotFound)?;
    Ok(row.try_get_by_index::<Option<i64>>(0)?.unwrap_or(0))
}

/// Text field of a JSON row, empty when missing or null.
pub fn text(row: &JsonValue, key: &str) -> String {
    row[key].as_str().unwrap_or_default().to_string()
}

/// Every e-mail address that appears in a header value, lowercased.
pub fn addresses(text: &str) -> Vec<String> {
    text.split(|c: char| c.is_whitespace() || "<>,;\"'()[]".contains(c))
        .filter(|t| t.contains('@') && !t.starts_with('@') && !t.ends_with('@'))
        .map(str::to_lowercase)
        .collect()
}

pub fn valid_address(address: &str) -> bool {
    let Some((local, domain)) = address.rsplit_once('@') else {
        return false;
    };
    !local.is_empty()
        && domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && !address
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "<>,;\"".contains(c))
}

#[cfg(test)]
mod tests {
    #[test]
    fn extracts_addresses() {
        assert_eq!(
            super::addresses("Ann <Ann@Example.com>, bob@x.io; \"c@d\" <e@f.g>"),
            ["ann@example.com", "bob@x.io", "c@d", "e@f.g"]
        );
        assert!(super::valid_address("hello@ebra.dev"));
        assert!(!super::valid_address("hello@ebra"));
        assert!(!super::valid_address("a b@ebra.dev"));
    }
}
