//! IMAP synchronization. Each account runs, inside the app process:
//! - a syncer holding one connection: applies queued mailbox changes, then reconciles every
//!   folder incrementally (UIDVALIDITY, UID ranges, CONDSTORE flag changes);
//! - IDLE watchers (push, no polling) on the Inbox and on All Mail or Sent, which wake the
//!   syncer as soon as the server reports a change. IDLE is renewed every 20 minutes, which
//!   also reconciles folders that have no watcher.
use std::{
    collections::{HashMap, HashSet},
    sync::{Arc, LazyLock, Mutex, OnceLock},
    time::Duration,
};

use async_imap::{
    error::Error as ImapError,
    imap_proto::{AttributeValue, MessageSection, Response, SectionPath, Status},
    types::NameAttribute,
};
use futures::TryStreamExt;
use loco_rs::{Error, Result};
use sea_orm::{FromQueryResult, TransactionTrait};
use tokio::{
    net::TcpStream,
    sync::Notify,
    task::JoinSet,
    time::{sleep, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream};

use super::{Db, changed, decrypt, exec, mail, now, row, rows, scalar, settings, text};

type Imap = async_imap::Session<TlsStream<TcpStream>>;

#[derive(Debug, Clone, FromQueryResult)]
pub struct Account {
    pub id: i64,
    pub name: String,
    pub email: String,
    pub username: String,
    pub password: String,
    pub host: String,
    pub port: i64,
    pub notify: bool,
}

#[derive(Debug, FromQueryResult)]
struct Folder {
    id: i64,
    path: String,
    role: Option<String>,
    uidvalidity: Option<i64>,
    uidnext: i64,
    modseq: Option<i64>,
}

#[derive(Default)]
struct Caps {
    gmail: bool,
    objectid: bool,
    condstore: bool,
    idle: bool,
    mv: bool,
    uidplus: bool,
}

/// Messages larger than this are downloaded when opened rather than during sync.
const EAGER_BYTES: u32 = 2 << 20;
const BATCH: usize = 100;
const IDLE_RENEW: Duration = Duration::from_secs(20 * 60);

static DB: OnceLock<Db> = OnceLock::new();
/// A running account syncer: its wake-up signal and task.
type Syncer = (Arc<Notify>, tokio::task::JoinHandle<()>);
static ACCOUNTS: LazyLock<Mutex<HashMap<i64, Syncer>>> = LazyLock::new(Default::default);

pub async fn start(db: Db) -> Result<()> {
    let _ = DB.set(db);
    reload().await
}

/// (Re)starts synchronization after accounts were added, edited or removed.
pub async fn reload() -> Result<()> {
    let db = DB.get().expect("sync started");
    let accounts = Account::find_by_statement(super::stmt("SELECT * FROM accounts", vec![]))
        .all(db)
        .await?;
    let mut running = ACCOUNTS.lock().expect("lock");
    for (_, (_, task)) in running.drain() {
        task.abort();
    }
    for account in accounts {
        let wake = Arc::new(Notify::new());
        let task = tokio::spawn(syncer(db.clone(), account.clone(), wake.clone()));
        running.insert(account.id, (wake, task));
    }
    Ok(())
}

/// Asks an account's syncer to run now (queued changes, a sent copy to pick up).
pub fn wake(account: i64) {
    if let Some((wake, _)) = ACCOUNTS.lock().expect("lock").get(&account) {
        wake.notify_one();
    }
}

/// Bounds every network step so a dead connection is noticed.
async fn t<T, E: std::fmt::Display>(
    f: impl Future<Output = std::result::Result<T, E>>,
) -> Result<T> {
    match timeout(Duration::from_secs(120), f).await {
        Ok(r) => r.map_err(|e| Error::string(&e.to_string())),
        Err(_) => Err(Error::string("the server did not respond in time")),
    }
}

pub async fn connect(a: &Account) -> Result<Imap> {
    use rustls_platform_verifier::BuilderVerifierExt;
    // Certificates are verified against the operating system's trust store.
    let config = rustls::ClientConfig::builder_with_provider(Arc::new(
        rustls::crypto::aws_lc_rs::default_provider(),
    ))
    .with_safe_default_protocol_versions()
    .and_then(|b| b.with_platform_verifier())
    .map_err(Error::wrap)?
    .with_no_client_auth();
    let name = rustls::pki_types::ServerName::try_from(a.host.clone()).map_err(Error::wrap)?;
    let tcp = t(TcpStream::connect((a.host.as_str(), a.port as u16))).await?;
    let tls = t(TlsConnector::from(Arc::new(config)).connect(name, tcp)).await?;
    let mut client = async_imap::Client::new(tls);
    t(client.read_response()).await?;
    let password = decrypt(&a.password)?;
    match timeout(
        Duration::from_secs(60),
        client.login(&a.username, &password),
    )
    .await
    {
        Ok(Ok(session)) => Ok(session),
        Ok(Err((e, _))) => Err(Error::string(&format!("Sign-in failed: {e}"))),
        Err(_) => Err(Error::string("the server did not respond in time")),
    }
}

async fn set_status(db: &Db, id: i64, status: &str, error: Option<String>) {
    let sql = "UPDATE accounts SET status = ?, error = ? WHERE id = ? AND (status <> ? OR error IS NOT ?)";
    let res = exec(db, sql, vals![status, error.clone(), id, status, error]).await;
    if res.is_ok_and(|r| r.rows_affected() > 0) {
        changed();
    }
}

async fn syncer(db: Db, account: Account, wake: Arc<Notify>) {
    let (mut session, mut watchers, mut backoff) = (None, JoinSet::new(), 5);
    set_status(&db, account.id, "syncing", None).await;
    loop {
        match pass(&db, &account, &mut session, &mut watchers, &wake).await {
            Ok(()) => {
                set_status(&db, account.id, "ok", None).await;
                backoff = 5;
                let _ = timeout(IDLE_RENEW * 2, wake.notified()).await;
                sleep(Duration::from_millis(400)).await; // Coalesce bursts of server events.
            }
            Err(e) => {
                tracing::warn!(account = account.id, "sync failed: {e}");
                session = None;
                set_status(&db, account.id, "error", Some(e.to_string())).await;
                let _ = timeout(Duration::from_secs(backoff), wake.notified()).await;
                backoff = (backoff * 2).min(600);
            }
        }
    }
}

async fn pass(
    db: &Db,
    a: &Account,
    session: &mut Option<Imap>,
    watchers: &mut JoinSet<()>,
    wake: &Arc<Notify>,
) -> Result<()> {
    if let Some(s) = session.as_mut()
        && t(s.noop()).await.is_err()
    {
        *session = None;
    }
    if session.is_none() {
        *session = Some(connect(a).await?);
    }
    let s = session.as_mut().expect("connected");
    let caps = t(s.capabilities()).await?;
    let has = |c: &str| caps.has_str(c);
    let caps = Caps {
        gmail: has("X-GM-EXT-1"),
        objectid: has("OBJECTID"),
        condstore: has("CONDSTORE"),
        idle: has("IDLE"),
        mv: has("MOVE"),
        uidplus: has("UIDPLUS"),
    };
    apply_ops(db, a.id, s, &caps).await?;
    let folders = discover(db, a.id, s).await?;
    if watchers.is_empty() {
        let watched = folders
            .iter()
            .filter(|f| f.role.as_deref() == Some("inbox"));
        let other = folders
            .iter()
            .find(|f| f.role.as_deref() == Some("all"))
            .or_else(|| folders.iter().find(|f| f.role.as_deref() == Some("sent")));
        for (i, f) in watched.chain(other).enumerate() {
            watchers.spawn(watch(
                a.clone(),
                f.path.clone(),
                wake.clone(),
                caps.idle,
                i == 0,
            ));
        }
    }
    for f in &folders {
        // Gmail's Starred and Important are views of mail already synchronized elsewhere.
        if matches!(f.role.as_deref(), Some("flagged" | "important")) {
            continue;
        }
        sync_folder(db, a, s, f, &caps).await?;
    }
    mail::collect_orphans(db, a.id).await
}

/// Watches one folder with IDLE and wakes the syncer when the server reports changes.
async fn watch(a: Account, path: String, wake: Arc<Notify>, idle: bool, renew_wakes: bool) {
    let mut backoff = 5;
    loop {
        let result: Result<()> = async {
            if !idle {
                // Only for servers without IDLE support.
                sleep(Duration::from_secs(300)).await;
                wake.notify_one();
                return Ok(());
            }
            let mut s = connect(&a).await?;
            t(s.select(&path)).await?;
            loop {
                let mut handle = s.idle();
                t(handle.init()).await?;
                let (event, _stop) = handle.wait_with_timeout(IDLE_RENEW);
                let event = event.await.map_err(|e| Error::string(&e.to_string()))?;
                s = t(handle.done()).await?;
                backoff = 5;
                if renew_wakes
                    || !matches!(event, async_imap::extensions::idle::IdleResponse::Timeout)
                {
                    wake.notify_one();
                }
            }
        }
        .await;
        if let Err(e) = result {
            tracing::debug!(account = a.id, path, "idle connection lost: {e}");
            sleep(Duration::from_secs(backoff)).await;
            backoff = (backoff * 2).min(600);
        }
    }
}

/// Lists folders, maps special-use attributes (or common names) to roles and stores them.
async fn discover(db: &Db, account: i64, s: &mut Imap) -> Result<Vec<Folder>> {
    let names: Vec<_> = t(async {
        s.list(Some(""), Some("*"))
            .await?
            .try_collect::<Vec<_>>()
            .await
    })
    .await?;
    let mut paths = vec![];
    for n in &names {
        if n.attributes()
            .iter()
            .any(|a| matches!(a, NameAttribute::NoSelect))
        {
            continue;
        }
        let role = n.attributes().iter().find_map(|a| match a {
            NameAttribute::All => Some("all"),
            NameAttribute::Archive => Some("archive"),
            NameAttribute::Drafts => Some("drafts"),
            NameAttribute::Flagged => Some("flagged"),
            NameAttribute::Junk => Some("junk"),
            NameAttribute::Sent => Some("sent"),
            NameAttribute::Trash => Some("trash"),
            NameAttribute::Extension(e) if e.eq_ignore_ascii_case("\\Important") => {
                Some("important")
            }
            _ => None,
        });
        let path = n.name();
        let role = role.or(match path.to_lowercase().as_str() {
            "inbox" => Some("inbox"),
            "sent" | "sent messages" | "sent items" | "sent mail" => Some("sent"),
            "drafts" => Some("drafts"),
            "trash" | "deleted messages" | "deleted items" => Some("trash"),
            "junk" | "spam" | "junk e-mail" => Some("junk"),
            "archive" => Some("archive"),
            _ => None,
        });
        let rank = ["inbox", "drafts", "sent", "archive", "all", "junk", "trash"]
            .iter()
            .position(|r| Some(*r) == role)
            .unwrap_or(10) as i64;
        exec(
            db,
            "INSERT INTO folders (account_id, path, role, position) VALUES (?, ?, ?, ?) \
             ON CONFLICT (account_id, path) DO UPDATE SET role = excluded.role",
            vals![account, path, role, rank],
        )
        .await?;
        paths.push(serde_json::Value::from(path));
    }
    // Folders deleted on the server; their messages are collected as orphans.
    exec(
        db,
        "DELETE FROM folders WHERE account_id = ? AND path NOT IN (SELECT value FROM json_each(?))",
        vals![account, serde_json::Value::from(paths).to_string()],
    )
    .await?;
    let sql = "SELECT * FROM folders WHERE account_id = ? ORDER BY role <> 'inbox', id";
    Ok(Folder::find_by_statement(super::stmt(sql, vals![account]))
        .all(db)
        .await?)
}

#[derive(Default)]
struct Item {
    uid: u32,
    flags: Vec<String>,
    date: i64,
    size: u32,
    header: Vec<u8>,
    body: Option<Vec<u8>>,
    remote_id: Option<String>,
    thread: Option<String>,
}

/// Runs a FETCH and reads every attribute, including the Gmail and RFC 8474 extensions.
async fn fetch(s: &mut Imap, command: &str) -> Result<Vec<Item>> {
    let tag = t(s.run_command(command)).await?;
    let mut items = vec![];
    while let Some(response) = t(s.read_response()).await? {
        match response.parsed() {
            Response::Fetch(_, attrs) => {
                let mut item = Item::default();
                for attr in attrs {
                    match attr {
                        AttributeValue::Uid(uid) => item.uid = *uid,
                        AttributeValue::Flags(f) => {
                            item.flags = f.iter().map(|f| f.to_string()).collect()
                        }
                        AttributeValue::Rfc822Size(size) => item.size = *size,
                        AttributeValue::InternalDate(d) => {
                            item.date = chrono::DateTime::parse_from_str(d, "%d-%b-%Y %H:%M:%S %z")
                                .map_or(0, |d| d.timestamp_millis())
                        }
                        AttributeValue::BodySection {
                            section,
                            data: Some(data),
                            ..
                        } => match section {
                            Some(SectionPath::Full(MessageSection::Header)) => {
                                item.header = data.to_vec()
                            }
                            None => item.body = Some(data.to_vec()),
                            _ => {}
                        },
                        AttributeValue::GmailMsgId(id) => item.remote_id = Some(id.to_string()),
                        AttributeValue::GmailThrId(id) => item.thread = Some(id.to_string()),
                        AttributeValue::EmailId(id) => item.remote_id = Some(id.to_string()),
                        AttributeValue::ThreadId(Some(id)) => item.thread = Some(id.to_string()),
                        _ => {}
                    }
                }
                if item.uid > 0 {
                    items.push(item);
                }
            }
            Response::Done {
                tag: done,
                status,
                outcome,
                ..
            } if *done == tag => {
                return match status {
                    Status::Ok => Ok(items),
                    _ => Err(Error::string(&format!(
                        "FETCH failed: {}",
                        outcome.information.as_deref().unwrap_or("")
                    ))),
                };
            }
            _ => {}
        }
    }
    Err(Error::string("connection closed"))
}

async fn sync_folder(db: &Db, a: &Account, s: &mut Imap, f: &Folder, caps: &Caps) -> Result<()> {
    let mb = if caps.condstore {
        t(s.select_condstore(&f.path)).await?
    } else {
        t(s.select(&f.path)).await?
    };
    let validity = i64::from(mb.uid_validity.unwrap_or(0));
    let (mut uidnext, mut modseq) = (f.uidnext, f.modseq);
    if f.uidvalidity != Some(validity) {
        exec(db, "DELETE FROM locations WHERE folder_id = ?", vals![f.id]).await?;
        (uidnext, modseq) = (0, None);
    }
    let pending = scalar(
        db,
        "SELECT COUNT(*) FROM ops WHERE account_id = ?",
        vals![a.id],
    )
    .await?
        > 0;
    if !pending {
        exec(
            db,
            "DELETE FROM locations WHERE folder_id = ? AND uid < 0",
            vals![f.id],
        )
        .await?;
    }
    let known: HashSet<u32> = rows(
        db,
        "SELECT uid FROM locations WHERE folder_id = ? AND uid > 0",
        vals![f.id],
    )
    .await?
    .iter()
    .filter_map(|r| r["uid"].as_u64().map(|u| u as u32))
    .collect();
    let server_next = i64::from(mb.uid_next.unwrap_or(0));
    let (mut new, mut gone): (Vec<u32>, Vec<u32>) = (vec![], vec![]);
    if mb.exists == 0 {
        gone.extend(&known);
    } else {
        if uidnext == 0 || server_next != uidnext {
            let recent = t(s.uid_search(format!("UID {}:*", uidnext.max(1)))).await?;
            new = recent
                .into_iter()
                .filter(|u| i64::from(*u) >= uidnext && !known.contains(u))
                .collect();
        }
        if known.len() + new.len() != mb.exists as usize {
            // Something was expunged (or an earlier sync was interrupted): compare everything.
            let all = t(s.uid_search("ALL")).await?;
            gone = known.difference(&all).copied().collect();
            new = all.difference(&known).copied().collect();
        }
    }
    for uid in gone {
        exec(
            db,
            "DELETE FROM locations WHERE folder_id = ? AND uid = ?",
            vals![f.id, uid],
        )
        .await?;
    }
    new.sort_unstable_by(|a, b| b.cmp(a)); // Newest first, so a large initial sync fills the list from the top.
    let notify = uidnext > 0 && f.role.as_deref() == Some("inbox");
    for batch in new.chunks(BATCH) {
        fetch_batch(db, a, s, f, validity, batch, caps, notify).await?;
        if scalar(
            db,
            "SELECT COUNT(*) FROM ops WHERE account_id = ?",
            vals![a.id],
        )
        .await?
            > 0
        {
            apply_ops(db, a.id, s, caps).await?;
            t(s.select(&f.path)).await?;
        }
    }
    // Flag changes made by other clients.
    let changes = match (modseq, mb.highest_modseq) {
        (Some(old), Some(cur)) if caps.condstore && uidnext > 0 => {
            if old as u64 == cur {
                vec![]
            } else {
                fetch(
                    s,
                    &format!("UID FETCH 1:* (UID FLAGS) (CHANGEDSINCE {old})"),
                )
                .await?
            }
        }
        _ if !caps.condstore && uidnext > 0 && mb.exists <= 20_000 => {
            fetch(s, "UID FETCH 1:* (UID FLAGS)").await?
        }
        _ => vec![],
    };
    if !changes.is_empty() && !pending {
        let txn = db.begin().await?;
        for it in changes {
            let (unread, starred) = flags(&it.flags);
            let sql = "UPDATE messages SET unread = ?, starred = ? WHERE id = (SELECT message_id FROM locations WHERE folder_id = ? AND uid = ?) AND (unread <> ? OR starred <> ?)";
            exec(
                &txn,
                sql,
                vals![unread, starred, f.id, it.uid, unread, starred],
            )
            .await?;
        }
        txn.commit().await?;
        changed();
    }
    let sql = "UPDATE folders SET uidvalidity = ?, uidnext = ?, modseq = ? WHERE id = ?";
    exec(
        db,
        sql,
        vals![
            validity,
            server_next,
            mb.highest_modseq.map(|m| m as i64),
            f.id
        ],
    )
    .await?;
    Ok(())
}

fn flags(flags: &[String]) -> (bool, bool) {
    (
        !flags.iter().any(|f| f == "\\Seen"),
        flags.iter().any(|f| f == "\\Flagged"),
    )
}

#[allow(clippy::too_many_arguments)]
async fn fetch_batch(
    db: &Db,
    a: &Account,
    s: &mut Imap,
    f: &Folder,
    validity: i64,
    uids: &[u32],
    caps: &Caps,
    notify: bool,
) -> Result<()> {
    let set = uids
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let ext = match (caps.gmail, caps.objectid) {
        (true, _) => " X-GM-MSGID X-GM-THRID",
        (false, true) => " EMAILID THREADID",
        _ => "",
    };
    let items = fetch(
        s,
        &format!("UID FETCH {set} (UID FLAGS INTERNALDATE RFC822.SIZE BODY.PEEK[HEADER]{ext})"),
    )
    .await?;
    let cutoff = match settings().body_days {
        0 => 0,
        days => now() - days * 86_400_000,
    };
    let (mut wanted, mut fresh) = (HashMap::new(), vec![]);
    let txn = db.begin().await?;
    for it in &items {
        let (unread, starred) = flags(&it.flags);
        let incoming = mail::Incoming {
            account: a.id,
            folder: f.id,
            uid: it.uid,
            remote_id: it.remote_id.clone(),
            remote_thread: it.thread.clone(),
            unread,
            starred,
            internal_date: it.date,
            size: i64::from(it.size),
            data: &it.header,
        };
        let (id, new) =
            mail::ingest(&txn, incoming, &format!("{}:{validity}:{}", f.id, it.uid)).await?;
        if new && it.size <= EAGER_BYTES && it.date >= cutoff {
            wanted.insert(it.uid, id);
        }
        if new && notify && unread {
            fresh.push(id);
        }
    }
    txn.commit().await?;
    if !wanted.is_empty() {
        let set = wanted
            .keys()
            .map(u32::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let bodies = fetch(s, &format!("UID FETCH {set} (UID BODY.PEEK[])")).await?;
        let txn = db.begin().await?;
        for it in bodies {
            if let (Some(id), Some(raw)) = (wanted.get(&it.uid), it.body) {
                mail::store_body(&txn, *id, &raw).await?;
            }
        }
        txn.commit().await?;
    }
    changed();
    for id in fresh {
        notify_new(db, a, id).await;
    }
    Ok(())
}

/// Pushes queued local changes (flags, moves, deletions) to the server.
async fn apply_ops(db: &Db, account: i64, s: &mut Imap, caps: &Caps) -> Result<()> {
    let sql = "SELECT o.id, o.uid, o.op, o.arg, f.path FROM ops o JOIN folders f ON f.id = o.folder_id WHERE o.account_id = ? ORDER BY o.id";
    let mut selected = String::new();
    for op in rows(db, sql, vals![account]).await? {
        let (path, uid, arg) = (text(&op, "path"), op["uid"].to_string(), text(&op, "arg"));
        if path != selected {
            t(s.select(&path)).await?;
            selected = path;
        }
        let result: std::result::Result<(), ImapError> = async {
            match text(&op, "op").as_str() {
                "flag" => {
                    let (sign, flag) = arg.split_at(1);
                    s.uid_store(&uid, format!("{sign}FLAGS.SILENT ({flag})"))
                        .await?
                        .try_collect::<Vec<_>>()
                        .await
                        .map(drop)
                }
                "move" if caps.mv => s.uid_mv(&uid, &arg).await,
                "move" => {
                    s.uid_copy(&uid, &arg).await?;
                    s.uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
                        .await?
                        .try_collect::<Vec<_>>()
                        .await?;
                    expunge(s, &uid, caps).await
                }
                _ => {
                    s.uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
                        .await?
                        .try_collect::<Vec<_>>()
                        .await?;
                    expunge(s, &uid, caps).await
                }
            }
        }
        .await;
        match result {
            Ok(()) => {}
            // The server refused (the message is already gone, say): drop it; sync reconciles.
            Err(ImapError::No(e) | ImapError::Bad(e)) => {
                tracing::warn!(account, "remote change refused: {e}")
            }
            Err(e) => return Err(Error::string(&e.to_string())),
        }
        exec(db, "DELETE FROM ops WHERE id = ?", vals![op["id"].as_i64()]).await?;
    }
    Ok(())
}

async fn expunge(s: &mut Imap, uid: &str, caps: &Caps) -> std::result::Result<(), ImapError> {
    if caps.uidplus {
        s.uid_expunge(uid).await?.try_collect::<Vec<_>>().await?;
    } else {
        s.expunge().await?.try_collect::<Vec<_>>().await?;
    }
    Ok(())
}

async fn account(db: &Db, id: i64) -> Result<Account> {
    Account::find_by_statement(super::stmt(
        "SELECT * FROM accounts WHERE id = ?",
        vals![id],
    ))
    .one(db)
    .await?
    .ok_or(Error::NotFound)
}

/// Downloads a message that was synchronized header-only (large or old).
pub async fn fetch_body(db: &Db, id: i64) -> Result<Vec<u8>> {
    let sql = "SELECT f.account_id, f.path, l.uid FROM locations l JOIN folders f ON f.id = l.folder_id WHERE l.message_id = ? AND l.uid > 0 LIMIT 1";
    let at = row(db, sql, vals![id]).await?;
    let mut s = connect(&account(db, at["account_id"].as_i64().unwrap_or_default()).await?).await?;
    t(s.examine(text(&at, "path"))).await?;
    let items = fetch(
        &mut s,
        &format!("UID FETCH {} (UID BODY.PEEK[])", at["uid"]),
    )
    .await?;
    let _ = s.logout().await;
    let raw = items
        .into_iter()
        .find_map(|i| i.body)
        .ok_or(Error::NotFound)?;
    mail::store_body(db, id, &raw).await?;
    Ok(raw)
}

/// Stores a copy of sent mail in the account's Sent folder (providers that do not keep one).
pub async fn append_sent(db: &Db, account_id: i64, raw: &[u8]) -> Result<()> {
    let sent = row(
        db,
        "SELECT path FROM folders WHERE account_id = ? AND role = 'sent'",
        vals![account_id],
    )
    .await?;
    let mut s = connect(&account(db, account_id).await?).await?;
    t(s.append(text(&sent, "path"), Some("(\\Seen)"), None, raw)).await?;
    let _ = s.logout().await;
    wake(account_id);
    Ok(())
}

/// ntfy notification for a newly arrived message. Failures never affect synchronization.
async fn notify_new(db: &Db, a: &Account, id: i64) {
    let st = settings();
    if st.ntfy_topic.is_empty() || !a.notify {
        return;
    }
    // Claiming the message first means reconnects and restarts never notify twice.
    let sql = "UPDATE messages SET notified = 1 WHERE id = ? AND notified = 0 AND date > ?";
    let Ok(claimed) = exec(db, sql, vals![id, now() - 86_400_000]).await else {
        return;
    };
    let Ok(m) = row(
        db,
        "SELECT from_name, from_email, subject, snippet FROM messages WHERE id = ?",
        vals![id],
    )
    .await
    else {
        return;
    };
    if claimed.rows_affected() == 0 {
        return;
    }
    let sender = Some(text(&m, "from_name"))
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| text(&m, "from_email"));
    let account = if a.name.is_empty() {
        a.email.clone()
    } else {
        a.name.clone()
    };
    let (title, message) = match st.ntfy_content.as_str() {
        "full" => (
            sender,
            format!(
                "{}\n{}",
                text(&m, "subject"),
                text(&m, "snippet").chars().take(140).collect::<String>()
            ),
        ),
        "sender" => (sender, format!("New email · {account}")),
        "minimal" => ("New email".into(), account),
        _ => (sender, text(&m, "subject")),
    };
    let body = serde_json::json!({
        "topic": st.ntfy_topic, "title": title, "message": message, "tags": ["envelope"],
        "click": format!("{}/#/messages/{id}", st.base_url.trim_end_matches('/')),
    });
    let mut request = super::HTTP
        .post(st.ntfy_url.trim_end_matches('/'))
        .json(&body)
        .timeout(Duration::from_secs(15));
    if !st.ntfy_token.is_empty() {
        request = request.bearer_auth(&st.ntfy_token);
    }
    tokio::spawn(async move {
        match request
            .send()
            .await
            .and_then(reqwest::Response::error_for_status)
        {
            Ok(_) => {}
            Err(e) => tracing::warn!("ntfy notification failed: {e}"),
        }
    });
}
