//! Configuration: receiving accounts, sending transports and identities, virtual folders and
//! local folder customization. Secrets are encrypted at rest and never returned.
use axum::extract::{Path, State};
use loco_rs::prelude::*;
use sea_orm::{JsonValue, Value};
use serde_json::Map;

use crate::models::{changed, encrypt, exec, row, sync, text, valid_address};

/// Editable tables and columns. Names come only from this list, never from the request.
const TABLES: [(&str, &[&str]); 5] = [
    (
        "accounts",
        &[
            "name", "email", "username", "password", "host", "port", "notify",
        ],
    ),
    (
        "transports",
        &[
            "name", "kind", "host", "port", "username", "secret", "domain", "copy_to",
        ],
    ),
    (
        "identities",
        &["name", "email", "reply_to", "transport_id", "signature"],
    ),
    (
        "vfolders",
        &["name", "color", "account_id", "recipients", "query", "keep"],
    ),
    ("folders", &["name", "hidden"]),
];
const SECRETS: [&str; 2] = ["password", "secret"];

fn columns(table: &str) -> Result<(&'static str, &'static [&'static str])> {
    TABLES
        .into_iter()
        .find(|(t, _)| *t == table)
        .ok_or(Error::NotFound)
}

fn bad(message: &str) -> Error {
    Error::BadRequest(message.into())
}

fn value(table: &str, column: &str, v: &JsonValue) -> Value {
    match v {
        JsonValue::Bool(b) => i64::from(*b).into(),
        JsonValue::Number(n) => n.as_i64().into(),
        JsonValue::String(s) if SECRETS.contains(&column) => encrypt(s).into(),
        // A blank folder name restores the server's name; a blank reference clears it.
        JsonValue::String(s)
            if s.trim().is_empty()
                && (table == "folders" || column.ends_with("_id") || column == "copy_to") =>
        {
            Value::String(None)
        }
        JsonValue::String(s) => s.trim().to_string().into(),
        _ => Value::String(None),
    }
}

/// Checks the merged record (stored values overlaid with the request) before saving.
async fn validate(ctx: &AppContext, table: &str, r: &Map<String, JsonValue>) -> Result<()> {
    let s = |k: &str| {
        r.get(k)
            .and_then(JsonValue::as_str)
            .unwrap_or_default()
            .trim()
            .to_string()
    };
    let port_ok = r
        .get("port")
        .and_then(JsonValue::as_i64)
        .is_none_or(|p| (1..=65535).contains(&p));
    match table {
        "accounts" if !valid_address(&s("email")) => Err(bad("Enter the account's email address.")),
        "accounts" if s("host").is_empty() || !port_ok => {
            Err(bad("Enter the IMAP server and port."))
        }
        "accounts" if s("password").is_empty() => {
            Err(bad("Enter the password or app-specific password."))
        }
        "transports" if s("name").is_empty() => Err(bad("Name the transport.")),
        "transports" if s("secret").is_empty() => Err(bad("Enter the password or API key.")),
        "transports"
            if s("kind") == "smtp"
                && (s("host").is_empty() || s("username").is_empty() || !port_ok) =>
        {
            Err(bad("Enter the SMTP server, port and username."))
        }
        "transports"
            if s("kind") == "resend" && (s("domain").is_empty() || s("domain").contains('@')) =>
        {
            Err(bad("Enter the verified Resend sending domain."))
        }
        "transports" if !["smtp", "resend"].contains(&s("kind").as_str()) => {
            Err(bad("Choose SMTP or Resend."))
        }
        "identities" if s("name").is_empty() || !valid_address(&s("email")) => {
            Err(bad("Enter a name and a valid address."))
        }
        "identities" if !s("reply_to").is_empty() && !valid_address(&s("reply_to")) => {
            Err(bad("Check the reply-to address."))
        }
        "identities" => {
            let transport = row(
                &ctx.db,
                "SELECT kind, domain FROM transports WHERE id = ?",
                vals![r.get("transport_id").and_then(JsonValue::as_i64)],
            )
            .await
            .map_err(|_| bad("Choose a transport."))?;
            let domain = text(&transport, "domain").to_lowercase();
            if text(&transport, "kind") == "resend"
                && !s("email").to_lowercase().ends_with(&format!("@{domain}"))
            {
                return Err(bad(&format!("Resend can only send from {domain}.")));
            }
            Ok(())
        }
        "vfolders" if s("name").is_empty() => Err(bad("Name the folder.")),
        "vfolders"
            if !s("color").is_empty()
                && !(s("color").len() == 7 && s("color").starts_with('#')) =>
        {
            Err(bad("Choose a color."))
        }
        _ => Ok(()),
    }
}

/// Keeps only known columns. An empty secret on update means "keep the stored one".
fn fields(cols: &[&str], body: &JsonValue, creating: bool) -> Map<String, JsonValue> {
    let mut out = Map::new();
    for &c in cols {
        if let Some(v) = body.get(c) {
            let blank_secret = SECRETS.contains(&c) && v.as_str().is_none_or(str::is_empty);
            if creating || !blank_secret {
                out.insert(c.into(), v.clone());
            }
        }
    }
    out
}

async fn after_change(table: &str) -> Result<()> {
    if matches!(table, "accounts") {
        sync::reload().await?;
    }
    changed();
    Ok(())
}

async fn create(
    State(ctx): State<AppContext>,
    Path(table): Path<String>,
    Json(body): Json<JsonValue>,
) -> Result<Response> {
    let (table, cols) = columns(&table)?;
    if table == "folders" {
        return Err(Error::NotFound); // Folders come from the server.
    }
    let mut f = fields(cols, &body, true);
    if table == "accounts"
        && f.get("username")
            .and_then(JsonValue::as_str)
            .is_none_or(str::is_empty)
    {
        f.insert(
            "username".into(),
            f.get("email").cloned().unwrap_or_default(),
        );
    }
    validate(&ctx, table, &f).await?;
    let names: Vec<&str> = f.keys().map(String::as_str).collect();
    let sql = format!(
        "INSERT INTO {table} ({}{}) VALUES ({}{})",
        names.join(", "),
        if table == "transports" {
            ""
        } else {
            ", position"
        },
        vec!["?"; names.len()].join(", "),
        if table == "transports" {
            String::new()
        } else {
            format!(", (SELECT COALESCE(MAX(position), 0) + 1 FROM {table})")
        },
    );
    let res = exec(
        &ctx.db,
        &sql,
        f.iter().map(|(k, v)| value(table, k, v)).collect(),
    )
    .await?;
    after_change(table).await?;
    format::json(serde_json::json!({ "id": res.last_insert_id() }))
}

async fn update(
    State(ctx): State<AppContext>,
    Path((table, id)): Path<(String, i64)>,
    Json(body): Json<JsonValue>,
) -> Result<Response> {
    let (table, cols) = columns(&table)?;
    let f = fields(cols, &body, false);
    if f.is_empty() {
        return format::empty_json();
    }
    let current = row(
        &ctx.db,
        &format!("SELECT * FROM {table} WHERE id = ?"),
        vals![id],
    )
    .await?;
    let mut merged = current.as_object().cloned().unwrap_or_default();
    merged.extend(f.clone());
    validate(&ctx, table, &merged).await?;
    let sets: Vec<String> = f.keys().map(|k| format!("{k} = ?")).collect();
    let mut values: Vec<Value> = f.iter().map(|(k, v)| value(table, k, v)).collect();
    values.push(id.into());
    exec(
        &ctx.db,
        &format!("UPDATE {table} SET {} WHERE id = ?", sets.join(", ")),
        values,
    )
    .await?;
    after_change(table).await?;
    format::empty_json()
}

async fn remove(
    State(ctx): State<AppContext>,
    Path((table, id)): Path<(String, i64)>,
) -> Result<Response> {
    let (table, _) = columns(&table)?;
    exec(
        &ctx.db,
        &format!("DELETE FROM {table} WHERE id = ?"),
        vals![id],
    )
    .await?;
    after_change(table).await?;
    format::empty_json()
}

/// Sets the order of accounts, identities, virtual folders or one account's folders.
async fn order(
    State(ctx): State<AppContext>,
    Path(table): Path<String>,
    Json(ids): Json<Vec<i64>>,
) -> Result<Response> {
    let (table, _) = columns(&table)?;
    if table == "transports" {
        return Err(Error::NotFound);
    }
    for (position, id) in ids.into_iter().enumerate() {
        exec(
            &ctx.db,
            &format!("UPDATE {table} SET position = ? WHERE id = ?"),
            vals![position as i64, id],
        )
        .await?;
    }
    changed();
    format::empty_json()
}

pub fn routes() -> Routes {
    Routes::new()
        .prefix("/api/settings")
        .add("/{table}", post(create))
        .add("/{table}/order", post(order))
        .add("/{table}/{id}", put(update).delete(remove))
}
