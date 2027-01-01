//! IMAP synchronization, each account runs inside the app process:
//! - a syncer holding one connection, which applies queued mailbox changes, then reconciles every
//!   folder incrementally (UIDVALIDITY, UID ranges, CONDSTORE flag changes)
//! - IDLE watchers on Inbox and All Mail or Sent wake the syncer when the server reports a change
//! - periodic Inbox and full checks catch missed push events and changes in unwatched folders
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
use sea_orm::{
	ConnectionTrait, DatabaseTransaction, FromQueryResult, SqliteTransactionMode,
	TransactionOptions, TransactionTrait,
};
use tokio::{
	net::TcpStream,
	sync::Notify,
	task::JoinSet,
	time::{Instant, sleep, timeout},
};
use tokio_rustls::{TlsConnector, client::TlsStream, rustls};

use super::{Db, changed, decrypt, exec, mail, now, row, rows, scalar, settings, text};

type Imap = async_imap::Session<TlsStream<TcpStream>>;

/// a plain BEGIN reads first and fails at once with "database is locked" when another account's
/// sync wrote in the meantime, IMMEDIATE takes the write lock up front and waits out busy_timeout
async fn write(db: &Db) -> Result<DatabaseTransaction> {
	let options = TransactionOptions {
		sqlite_transaction_mode: Some(SqliteTransactionMode::Immediate),
		..Default::default()
	};
	Ok(db.begin_with_options(options).await?)
}

#[derive(Debug, Clone, FromQueryResult)]
pub struct Account {
	pub id: i64,
	pub name: String,
	pub email: String,
	pub username: String,
	pub password: String,
	pub host: String,
	pub port: i64,
	/// 0 off, 1 notify, 2 notify and mark as read
	pub notify: i64,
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

/// bodies fetched in one command stop growing past this size, bounding memory during sync
const BODY_CHUNK: u64 = 16 << 20;
const BATCH: usize = 100;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(120);
const IDLE_RENEW: Duration = Duration::from_secs(20 * 60);
const INBOX_CHECK: Duration = Duration::from_secs(60);
const FULL_CHECK: Duration = Duration::from_secs(20 * 60);
const FULL_CHECK_WITHOUT_IDLE: Duration = Duration::from_secs(5 * 60);

static DB: OnceLock<Db> = OnceLock::new();
type Syncer = (Arc<Notify>, tokio::task::JoinHandle<()>);
static ACCOUNTS: LazyLock<Mutex<HashMap<i64, Syncer>>> = LazyLock::new(Default::default);

pub async fn start(db: Db) -> Result<()> {
	let _ = DB.set(db);
	reload().await
}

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

pub fn wake(account: i64) {
	if let Some((wake, _)) = ACCOUNTS.lock().expect("lock").get(&account) {
		wake.notify_one();
	}
}

/// bounds every network step so a dead connection is noticed
async fn t<T, E: std::fmt::Display>(
	f: impl Future<Output = std::result::Result<T, E>>,
) -> Result<T> {
	within(COMMAND_TIMEOUT, f).await
}

async fn within<T, E: std::fmt::Display>(
	limit: Duration,
	f: impl Future<Output = std::result::Result<T, E>>,
) -> Result<T> {
	match timeout(limit, f).await {
		Ok(r) => r.map_err(|e| Error::string(&e.to_string())),
		Err(_) => Err(Error::string("the server did not respond in time")),
	}
}

pub async fn connect(a: &Account) -> Result<Imap> {
	use rustls_platform_verifier::BuilderVerifierExt;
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
	let login = async {
		client
			.login(&a.username, &password)
			.await
			.map_err(|(e, _)| format!("Sign-in failed: {e}"))
	};
	within(Duration::from_secs(60), login).await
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
	let mut full = true;
	let mut next_full = Instant::now();
	set_status(&db, account.id, "syncing", None).await;
	loop {
		let refresh_folders = session.is_none() || Instant::now() >= next_full;
		full |= refresh_folders;
		let result = async {
			if session.is_none() {
				session = Some(open_session(&account).await?);
			}
			let (s, caps) = session.as_mut().expect("connected");
			apply_ops(&db, account.id, s, caps).await?;
			if refresh_folders {
				discover(&db, account.id, s).await?;
			}
			// Gmail's Starred and Important are views of mail already synchronized elsewhere.
			let sql = "SELECT * FROM folders WHERE account_id = ? AND (? OR role = 'inbox') \
				AND role IS NOT 'flagged' AND role IS NOT 'important' ORDER BY (role IS 'inbox') DESC, id";
			let folders = Folder::find_by_statement(super::stmt(sql, vals![account.id, full]))
				.all(&db)
				.await?;
			if full && caps.idle && watchers.is_empty() {
				let find = |role| folders.iter().find(|f| f.role.as_deref() == Some(role));
				for f in find("inbox")
					.into_iter()
					.chain(find("all").or_else(|| find("sent")))
				{
					watchers.spawn(watch(account.clone(), f.path.clone(), wake.clone()));
				}
			}
			for f in &folders {
				if sync_folder(&db, &account, s, f, caps, full).await? && !full {
					// Messages removed from Inbox may have moved to another folder.
					wake.notify_one();
				}
			}
			if full {
				mail::collect_orphans(&db, account.id).await?;
			}
			Ok::<_, Error>(())
		}
		.await;
		match result {
			Ok(()) => {
				set_status(&db, account.id, "ok", None).await;
				backoff = 5;
				if refresh_folders {
					let (_, caps) = session.as_ref().expect("connected");
					let interval = if caps.idle {
						FULL_CHECK
					} else {
						FULL_CHECK_WITHOUT_IDLE
					};
					next_full = Instant::now() + interval;
				}
				full = wait_for_check(next_full, &wake).await;
			}
			Err(e) => {
				tracing::warn!(account = account.id, "sync failed: {e}");
				session = None;
				set_status(&db, account.id, "error", Some(e.to_string())).await;
				let _ = timeout(Duration::from_secs(backoff), wake.notified()).await;
				backoff = (backoff * 2).min(INBOX_CHECK.as_secs());
			}
		}
	}
}

/// Push, local actions, and the full-check deadline reconcile all folders.
/// Otherwise the one-minute timeout checks only Inbox.
async fn wait_for_check(next_full: Instant, wake: &Notify) -> bool {
	let delay = INBOX_CHECK.min(next_full.saturating_duration_since(Instant::now()));
	timeout(delay, wake.notified()).await.is_ok() || Instant::now() >= next_full
}

async fn open_session(a: &Account) -> Result<(Imap, Caps)> {
	let mut s = connect(a).await?;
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
	Ok((s, caps))
}

async fn watch(a: Account, path: String, wake: Arc<Notify>) {
	let mut backoff = 5;
	loop {
		let result: Result<()> = async {
			use async_imap::extensions::idle::IdleResponse;
			let mut s = connect(&a).await?;
			t(s.examine(&path)).await?;
			let unsolicited = s.unsolicited_responses.clone();
			let mut reconnect = true;
			loop {
				let mut handle = s.idle();
				t(handle.init()).await?;
				// The library queues mailbox responses that arrive during DONE or IDLE setup.
				let mut catch_up = reconnect;
				while unsolicited.try_recv().is_ok() {
					catch_up = true;
				}
				if catch_up {
					wake.notify_one();
				}
				reconnect = false;
				let event = {
					let (event, _stop) = handle.wait();
					// Enforce renewal even if the server keeps sending keepalives.
					timeout(IDLE_RENEW, event).await
				};
				match event {
					Ok(Ok(IdleResponse::NewData(_))) => {
						tracing::debug!(account = a.id, "IMAP push woke syncer");
						wake.notify_one(); // don't wait for DONE on this separate connection
					}
					Ok(Ok(IdleResponse::ManualInterrupt)) => {
						return Err(Error::string("IDLE stream closed"));
					}
					Ok(Err(e)) => return Err(Error::string(&e.to_string())),
					Ok(Ok(IdleResponse::Timeout)) | Err(_) => {}
				}
				s = t(handle.done()).await?;
				backoff = 5;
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

async fn discover(db: &Db, account: i64, s: &mut Imap) -> Result<()> {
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
	// folders deleted on the server, their messages are collected as orphans
	exec(
		db,
		"DELETE FROM folders WHERE account_id = ? AND path NOT IN (SELECT value FROM json_each(?))",
		vals![account, serde_json::Value::from(paths).to_string()],
	)
	.await?;
	Ok(())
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

async fn fetch(s: &mut Imap, command: &str) -> Result<Vec<Item>> {
	let tag = t(s.run_command(command)).await?;
	let mut items = vec![];
	// one response can carry a whole message, so a slow connection needs time for large ones
	while let Some(response) = within(Duration::from_secs(900), s.read_response()).await? {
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

pub async fn pending(db: &impl ConnectionTrait, account: i64) -> Result<bool> {
	let sql = "SELECT COUNT(*) FROM ops WHERE account_id = ?";
	Ok(scalar(db, sql, vals![account]).await? > 0)
}

async fn sync_folder(
	db: &Db,
	a: &Account,
	s: &mut Imap,
	f: &Folder,
	caps: &Caps,
	full: bool,
) -> Result<bool> {
	let mb = if caps.condstore {
		t(s.select_condstore(&f.path)).await?
	} else {
		t(s.select(&f.path)).await?
	};
	let validity = i64::from(mb.uid_validity.unwrap_or(0));
	let (mut uidnext, mut modseq) = (f.uidnext, f.modseq);
	let mut removed = false;
	if f.uidvalidity != Some(validity) {
		removed = exec(db, "DELETE FROM locations WHERE folder_id = ?", vals![f.id])
			.await?
			.rows_affected()
			> 0;
		(uidnext, modseq) = (0, None);
	}
	let waiting = pending(db, a.id).await?;
	if !waiting {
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
			// something was expunged (or an earlier sync was interrupted): compare everything
			let all = t(s.uid_search("ALL")).await?;
			gone = known.difference(&all).copied().collect();
			new = all.difference(&known).copied().collect();
		}
	}
	removed |= !gone.is_empty();
	for uid in gone {
		exec(
			db,
			"DELETE FROM locations WHERE folder_id = ? AND uid = ?",
			vals![f.id, uid],
		)
		.await?;
	}
	if removed {
		changed();
	}
	new.sort_unstable_by(|a, b| b.cmp(a)); // newest first, so a large initial sync fills the list from the top
	let notify = uidnext > 0 && f.role.as_deref() == Some("inbox");
	for batch in new.chunks(BATCH) {
		fetch_batch(db, a, s, f, validity, batch, caps, notify).await?;
		if pending(db, a.id).await? {
			apply_ops(db, a.id, s, caps).await?;
			t(s.select(&f.path)).await?;
		}
	}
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
		// A fallback poll discovers new mail without downloading every old flag each minute.
		_ if full && !caps.condstore && uidnext > 0 && mb.exists <= 20_000 => {
			fetch(s, "UID FETCH 1:* (UID FLAGS)").await?
		}
		_ => vec![],
	};
	if !changes.is_empty() && !waiting {
		let txn = write(db).await?;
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
	Ok(removed)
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
	// larger messages are downloaded when opened rather than during sync
	let eager = settings().body_max_mb.saturating_mul(1_000_000);
	let (mut wanted, mut fresh) = (vec![], vec![]);
	let txn = write(db).await?;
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
		if new && u64::from(it.size) <= eager && it.date >= cutoff {
			wanted.push((it.uid, id, u64::from(it.size)));
		}
		// The UID is new to Inbox even if All Mail or Sent already supplied the message.
		if notify && unread {
			fresh.push(id);
		}
	}
	txn.commit().await?;
	if !items.is_empty() {
		tracing::debug!(account = a.id, count = items.len(), "IMAP headers saved");
		changed();
	}
	// Only full notifications need the body preview. A failed body fetch must not skip them.
	if settings().ntfy_content != "full" {
		for id in fresh.drain(..) {
			notify_new(db, a, id).await;
		}
	}
	// Eager caching is optional. Keep a stalled download from blocking message discovery
	// for as long as an on-demand body request. A timed-out session is discarded by syncer.
	let result = within(INBOX_CHECK, cache_bodies(db, s, &wanted)).await;
	for id in fresh {
		notify_new(db, a, id).await;
	}
	result
}

async fn cache_bodies(db: &Db, s: &mut Imap, wanted: &[(u32, i64, u64)]) -> Result<()> {
	let mut rest = wanted;
	while !rest.is_empty() {
		let (mut n, mut bytes) = (0, 0);
		while n < rest.len() && (n == 0 || bytes + rest[n].2 <= BODY_CHUNK) {
			bytes += rest[n].2;
			n += 1;
		}
		let (chunk, tail) = rest.split_at(n);
		rest = tail;
		let ids: HashMap<u32, i64> = chunk.iter().map(|&(uid, id, _)| (uid, id)).collect();
		let set = ids.keys().map(u32::to_string).collect::<Vec<_>>().join(",");
		let bodies = fetch(s, &format!("UID FETCH {set} (UID BODY.PEEK[])")).await?;
		let txn = write(db).await?;
		for it in bodies {
			if let (Some(id), Some(raw)) = (ids.get(&it.uid), it.body) {
				mail::store_body(&txn, *id, &raw).await?;
			}
		}
		txn.commit().await?;
		changed();
	}
	Ok(())
}

async fn apply_ops(db: &Db, account: i64, s: &mut Imap, caps: &Caps) -> Result<()> {
	let sql = "SELECT o.id, o.uid, o.op, o.arg, f.path FROM ops o JOIN folders f ON f.id = o.folder_id WHERE o.account_id = ? ORDER BY o.id";
	let mut selected = String::new();
	for op in rows(db, sql, vals![account]).await? {
		let (path, uid, arg) = (text(&op, "path"), op["uid"].to_string(), text(&op, "arg"));
		if path != selected {
			t(s.select(&path)).await?;
			selected = path;
		}
		let result = timeout(COMMAND_TIMEOUT, async {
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
				op => {
					if op == "move" {
						s.uid_copy(&uid, &arg).await?;
					}
					s.uid_store(&uid, "+FLAGS.SILENT (\\Deleted)")
						.await?
						.try_collect::<Vec<_>>()
						.await?;
					expunge(s, &uid, caps).await
				}
			}
		})
		.await
		.map_err(|_| Error::string("mailbox change timed out"))?;
		match result {
			Ok(()) => {}
			// the server refused (the message is already gone, say), so drop it and let sync
			// reconcile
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

// Claim once, and check that the message is still unread and in Inbox after any preview work.
async fn claim_notification(db: &Db, id: i64, cutoff: i64) -> Result<bool> {
	let sql = "UPDATE messages SET notified = 1 WHERE id = ? AND notified = 0 AND unread = 1 AND date > ? \
		AND EXISTS (SELECT 1 FROM locations l JOIN folders f ON f.id = l.folder_id \
		WHERE l.message_id = messages.id AND l.uid > 0 AND f.role = 'inbox')";
	Ok(exec(db, sql, vals![id, cutoff]).await?.rows_affected() > 0)
}

async fn notify_new(db: &Db, a: &Account, id: i64) {
	let st = settings();
	if st.ntfy_topic.is_empty() || a.notify == 0 {
		return;
	}
	if !matches!(
		claim_notification(db, id, now() - 86_400_000).await,
		Ok(true)
	) {
		return;
	}
	let Ok(m) = row(
		db,
		"SELECT from_name, from_email, subject, snippet FROM messages WHERE id = ?",
		vals![id],
	)
	.await
	else {
		return;
	};
	let sender = Some(text(&m, "from_name"))
		.filter(|n| !n.is_empty())
		.unwrap_or_else(|| text(&m, "from_email"));
	let account = if a.name.is_empty() {
		a.email.clone()
	} else {
		a.name.clone()
	};
	// only a nickname, an address would crowd out the sender
	let titled = if a.name.is_empty() {
		sender.clone()
	} else {
		format!("{sender} ({})", a.name)
	};
	let (title, message) = match st.ntfy_content.as_str() {
		"full" => (
			titled,
			format!(
				"{}\n{}",
				text(&m, "subject"),
				text(&m, "snippet").chars().take(140).collect::<String>()
			),
		),
		"sender" => (sender, format!("New email · {account}")),
		"minimal" => ("New email".into(), account),
		_ => (titled, text(&m, "subject")),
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
	let (db, account_id, mark_read) = (db.clone(), a.id, a.notify == 2);
	tokio::spawn(async move {
		match request
			.send()
			.await
			.and_then(reqwest::Response::error_for_status)
		{
			Ok(_) => {
				tracing::debug!(account = account_id, "ntfy accepted notification");
				if !mark_read {
					return;
				}
				let read = mail::Action {
					ids: vec![id],
					unread: Some(false),
					star: None,
					to: None,
					delete: None,
				};
				if let Err(e) = mail::act(&db, read).await {
					tracing::warn!("marking notified message {id} as read failed: {e}");
				}
			}
			Err(e) => tracing::warn!(account = account_id, "ntfy notification failed: {e}"),
		}
	});
}

#[cfg(test)]
mod tests {
	use super::*;

	#[tokio::test(start_paused = true)]
	async fn inbox_push_does_not_wait_for_poll() {
		let wake = Notify::new();
		let start = Instant::now();
		wake.notify_one();
		assert!(wait_for_check(start + FULL_CHECK, &wake).await);
		assert_eq!(start.elapsed(), Duration::ZERO);
	}

	#[tokio::test(start_paused = true)]
	async fn missed_push_falls_back_to_periodic_inbox_check() {
		let wake = Notify::new();
		let start = Instant::now();
		assert!(!wait_for_check(start + FULL_CHECK, &wake).await);
		assert_eq!(start.elapsed(), INBOX_CHECK);
	}

	#[tokio::test]
	async fn notification_requires_current_unread_inbox_membership_and_claims_once() -> Result<()> {
		use sea_orm_migration::MigratorTrait;

		let db = sea_orm::Database::connect("sqlite::memory:").await?;
		crate::migration::Migrator::up(&db, None).await?;
		db.execute_unprepared("INSERT INTO accounts (id, email, username, password, host) VALUES (1, '', '', '', '');
			INSERT INTO folders (id, account_id, path, role) VALUES (1, 1, 'All Mail', 'all'), (2, 1, 'INBOX', 'inbox');
			INSERT INTO messages (id, account_id, key, thread, date, unread) VALUES (1, 1, 'r:1', 'r:1', 1, 1);
			INSERT INTO locations (folder_id, uid, message_id) VALUES (1, 10, 1);").await?;
		assert!(!claim_notification(&db, 1, 0).await?);
		db.execute_unprepared(
			"INSERT INTO locations (folder_id, uid, message_id) VALUES (2, 20, 1);
			UPDATE messages SET unread = 0 WHERE id = 1;",
		)
		.await?;
		assert!(!claim_notification(&db, 1, 0).await?);
		db.execute_unprepared("UPDATE messages SET unread = 1 WHERE id = 1")
			.await?;
		assert!(claim_notification(&db, 1, 0).await?);
		assert!(!claim_notification(&db, 1, 0).await?);
		Ok(())
	}

	#[tokio::test(start_paused = true)]
	async fn full_check_deadline_takes_priority_over_inbox_poll() {
		let start = Instant::now();
		let delay = INBOX_CHECK / 2;
		assert!(wait_for_check(start + delay, &Notify::new()).await);
		assert_eq!(start.elapsed(), delay);
	}
}
