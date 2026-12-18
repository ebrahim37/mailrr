use sea_orm_migration::prelude::*;

pub struct Migration;

impl MigrationName for Migration {
    fn name(&self) -> &str {
        "m20261218_000001_mailrr"
    }
}

// The schema is plain SQL: FTS5 tables and triggers have no schema-builder equivalent.
const SCHEMA: &str = r"
CREATE TABLE accounts (
  id INTEGER PRIMARY KEY,
  position INTEGER NOT NULL DEFAULT 0,
  name TEXT NOT NULL DEFAULT '',
  email TEXT NOT NULL,
  username TEXT NOT NULL,
  password TEXT NOT NULL,
  host TEXT NOT NULL,
  port INTEGER NOT NULL DEFAULT 993,
  notify INTEGER NOT NULL DEFAULT 1,
  status TEXT NOT NULL DEFAULT 'connecting',
  error TEXT
);
CREATE TABLE folders (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  path TEXT NOT NULL,
  role TEXT,
  name TEXT,
  hidden INTEGER NOT NULL DEFAULT 0,
  position INTEGER NOT NULL DEFAULT 0,
  uidvalidity INTEGER,
  uidnext INTEGER NOT NULL DEFAULT 0,
  modseq INTEGER,
  UNIQUE (account_id, path)
);
CREATE TABLE transports (
  id INTEGER PRIMARY KEY,
  name TEXT NOT NULL,
  kind TEXT NOT NULL CHECK (kind IN ('smtp', 'resend')),
  host TEXT NOT NULL DEFAULT '',
  port INTEGER NOT NULL DEFAULT 465,
  username TEXT NOT NULL DEFAULT '',
  secret TEXT NOT NULL,
  domain TEXT NOT NULL DEFAULT '',
  copy_to INTEGER REFERENCES accounts(id) ON DELETE SET NULL
);
CREATE TABLE identities (
  id INTEGER PRIMARY KEY,
  position INTEGER NOT NULL DEFAULT 0,
  name TEXT NOT NULL,
  email TEXT NOT NULL,
  reply_to TEXT NOT NULL DEFAULT '',
  transport_id INTEGER NOT NULL REFERENCES transports(id) ON DELETE CASCADE,
  signature TEXT NOT NULL DEFAULT ''
);
CREATE TABLE vfolders (
  id INTEGER PRIMARY KEY,
  position INTEGER NOT NULL DEFAULT 0,
  name TEXT NOT NULL,
  color TEXT NOT NULL DEFAULT '#8962ed',
  account_id INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
  recipients TEXT NOT NULL DEFAULT '',
  query TEXT NOT NULL DEFAULT '',
  keep INTEGER NOT NULL DEFAULT 0
);
-- Received, drafted, queued and locally sent mail. `state` is NULL for synchronized mail.
CREATE TABLE messages (
  id INTEGER PRIMARY KEY,
  account_id INTEGER REFERENCES accounts(id) ON DELETE CASCADE,
  key TEXT,
  state TEXT CHECK (state IN ('draft', 'queued', 'sending', 'failed', 'sent')),
  thread TEXT NOT NULL,
  message_id TEXT,
  refs TEXT NOT NULL DEFAULT '',
  subject TEXT NOT NULL DEFAULT '',
  from_name TEXT NOT NULL DEFAULT '',
  from_email TEXT NOT NULL DEFAULT '',
  to_addr TEXT NOT NULL DEFAULT '',
  cc TEXT NOT NULL DEFAULT '',
  bcc TEXT NOT NULL DEFAULT '',
  reply_to TEXT NOT NULL DEFAULT '',
  rcpt TEXT NOT NULL DEFAULT '',
  date INTEGER NOT NULL,
  unread INTEGER NOT NULL DEFAULT 0,
  starred INTEGER NOT NULL DEFAULT 0,
  files TEXT NOT NULL DEFAULT '',
  snippet TEXT NOT NULL DEFAULT '',
  body TEXT NOT NULL DEFAULT '',
  size INTEGER NOT NULL DEFAULT 0,
  notified INTEGER NOT NULL DEFAULT 0,
  identity_id INTEGER REFERENCES identities(id) ON DELETE SET NULL,
  html TEXT,
  signed INTEGER NOT NULL DEFAULT 0,
  source_id INTEGER,
  send_at INTEGER,
  attempts INTEGER NOT NULL DEFAULT 0,
  error TEXT,
  UNIQUE (account_id, key)
);
CREATE INDEX messages_date ON messages(date);
CREATE INDEX messages_thread ON messages(thread);
CREATE INDEX messages_message_id ON messages(message_id);
CREATE INDEX messages_state ON messages(state) WHERE state IS NOT NULL;
CREATE TABLE bodies (
  message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,
  raw BLOB NOT NULL
);
CREATE TABLE locations (
  folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
  uid INTEGER NOT NULL,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  PRIMARY KEY (folder_id, uid)
);
CREATE INDEX locations_message ON locations(message_id);
-- Remote changes waiting for the account's sync connection.
CREATE TABLE ops (
  id INTEGER PRIMARY KEY,
  account_id INTEGER NOT NULL REFERENCES accounts(id) ON DELETE CASCADE,
  folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
  uid INTEGER NOT NULL,
  op TEXT NOT NULL,
  arg TEXT NOT NULL DEFAULT ''
);
CREATE TABLE attachments (
  id INTEGER PRIMARY KEY,
  message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
  name TEXT NOT NULL,
  type TEXT NOT NULL,
  data BLOB NOT NULL
);
CREATE TABLE contacts (
  email TEXT PRIMARY KEY,
  name TEXT NOT NULL DEFAULT '',
  uses INTEGER NOT NULL DEFAULT 1,
  last INTEGER NOT NULL
);
CREATE VIRTUAL TABLE search USING fts5(
  subject, from_name, from_email, to_addr, cc, rcpt, body, files,
  content = 'messages', content_rowid = 'id', tokenize = 'unicode61 remove_diacritics 2'
);
CREATE TRIGGER search_insert AFTER INSERT ON messages BEGIN
  INSERT INTO search(rowid, subject, from_name, from_email, to_addr, cc, rcpt, body, files)
  VALUES (new.id, new.subject, new.from_name, new.from_email, new.to_addr, new.cc, new.rcpt, new.body, new.files);
END;
CREATE TRIGGER search_delete AFTER DELETE ON messages BEGIN
  INSERT INTO search(search, rowid, subject, from_name, from_email, to_addr, cc, rcpt, body, files)
  VALUES ('delete', old.id, old.subject, old.from_name, old.from_email, old.to_addr, old.cc, old.rcpt, old.body, old.files);
END;
CREATE TRIGGER search_update AFTER UPDATE OF subject, from_name, from_email, to_addr, cc, rcpt, body, files ON messages BEGIN
  INSERT INTO search(search, rowid, subject, from_name, from_email, to_addr, cc, rcpt, body, files)
  VALUES ('delete', old.id, old.subject, old.from_name, old.from_email, old.to_addr, old.cc, old.rcpt, old.body, old.files);
  INSERT INTO search(rowid, subject, from_name, from_email, to_addr, cc, rcpt, body, files)
  VALUES (new.id, new.subject, new.from_name, new.from_email, new.to_addr, new.cc, new.rcpt, new.body, new.files);
END;
";

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager.get_connection().execute_unprepared(SCHEMA).await?;
        Ok(())
    }
}
