use std::convert::Infallible;

use axum::{
	extract::{Path, Query, State},
	http::{HeaderValue, header},
	response::sse::{Event, KeepAlive, Sse},
};
use futures::{Stream, StreamExt};
use loco_rs::prelude::*;
use serde_json::{Map, json};

use crate::models::{
	self, mail, rows,
	search::{self, Filter},
	settings,
};

/// credentials are never selected
async fn state(State(ctx): State<AppContext>) -> Result<Response> {
	let db = &ctx.db;
	let vfolders = search::vfolders(db).await?;
	let accounts = rows(db, "SELECT id, name, email, username, host, port, notify, status, error FROM accounts ORDER BY position, id", vec![]).await?;
	let (mut unread, mut folders_unread) = (Map::new(), Map::new());
	for a in &accounts {
		let filter = Filter { account: a["id"].as_i64(), ..Default::default() };
		unread.insert(a["id"].to_string(), search::unread(db, filter, &vfolders).await?.into());
	}
	for vf in &vfolders {
		let filter = Filter { vfolder: vf["id"].as_i64(), ..Default::default() };
		folders_unread.insert(vf["id"].to_string(), search::unread(db, filter, &vfolders).await?.into());
	}
	let drafts = Filter {
		view: Some("drafts".into()),
		..Default::default()
	};
	format::json(json!({
		"accounts": accounts,
		"folders": rows(db, "SELECT id, account_id, path, role, name, hidden, position FROM folders \
							WHERE role IS NULL OR role NOT IN ('flagged', 'important') ORDER BY position, id", vec![]).await?,
		"transports": rows(db, "SELECT id, name, kind, host, port, username, domain, copy_to FROM transports ORDER BY id", vec![]).await?,
		"identities": rows(db, "SELECT i.*, t.kind, t.domain, t.name AS transport FROM identities i \
								JOIN transports t ON t.id = i.transport_id ORDER BY i.position, i.id", vec![]).await?,
		"vfolders": vfolders,
		"unread": { "inbox": search::unread(db, Filter::default(), &vfolders).await?, "accounts": unread, "vfolders": folders_unread },
		"drafts": search::build(&drafts, &vfolders).count(db).await?,
		"undo_seconds": settings().undo_seconds,
	}))
}

async fn list(State(ctx): State<AppContext>, Query(filter): Query<Filter>) -> Result<Response> {
	format::json(search::list(&ctx.db, &filter).await?)
}

async fn show(State(ctx): State<AppContext>, Path(id): Path<i64>) -> Result<Response> {
	format::json(mail::detail(&ctx.db, id).await?)
}

async fn act(State(ctx): State<AppContext>, Json(action): Json<mail::Action>) -> Result<Response> {
	mail::act(&ctx.db, action).await?;
	format::empty_json()
}

/// serves stored content so it can never run in Mailrr's origin: a sandbox CSP, no sniffing,
/// and only plain raster images displayed inline
pub fn download(name: &str, kind: &str, data: Vec<u8>) -> Result<Response> {
	let inline = ["image/png", "image/jpeg", "image/gif", "image/webp"].contains(&kind);
	let encoded: String = name
		.bytes()
		.map(|b| {
			if b.is_ascii_alphanumeric() || b".-_".contains(&b) {
				(b as char).to_string()
			} else {
				format!("%{b:02X}")
			}
		})
		.collect();
	let disposition = format!(
		"{}; filename*=UTF-8''{encoded}",
		if inline { "inline" } else { "attachment" }
	);
	let kind =
		HeaderValue::from_str(kind).unwrap_or(HeaderValue::from_static("application/octet-stream"));
	let headers = [
		(header::CONTENT_TYPE, kind),
		(
			header::CONTENT_DISPOSITION,
			HeaderValue::from_str(&disposition).map_err(Error::wrap)?,
		),
		(
			header::CONTENT_SECURITY_POLICY,
			HeaderValue::from_static(
				"sandbox; default-src 'none'; img-src data:; style-src 'unsafe-inline'",
			),
		),
		(
			header::X_CONTENT_TYPE_OPTIONS,
			HeaderValue::from_static("nosniff"),
		),
		(
			header::CACHE_CONTROL,
			HeaderValue::from_static("private, max-age=3600"),
		),
	];
	Ok((headers, data).into_response())
}

async fn part(
	State(ctx): State<AppContext>,
	Path((id, part)): Path<(i64, usize)>,
) -> Result<Response> {
	let (name, kind, data) = mail::part(&ctx.db, id, part).await?;
	download(&name, &kind, data)
}

/// a stop waits for open requests to finish, so the stream ends on Ctrl+C or SIGTERM
/// otherwise an open page would keep the server running
async fn stopping() {
	use tokio::signal::unix::{SignalKind, signal};
	let mut term = signal(SignalKind::terminate()).expect("signals can be watched");
	tokio::select! {
		_ = tokio::signal::ctrl_c() => {}
		_ = term.recv() => {}
	}
}

async fn events() -> Sse<impl Stream<Item = std::result::Result<Event, Infallible>>> {
	let stream = futures::stream::unfold(models::subscribe(), |mut rx| async move {
		match rx.recv().await {
			Err(tokio::sync::broadcast::error::RecvError::Closed) => None,
			_ => Some((Ok(Event::default().data("change")), rx)),
		}
	});
	Sse::new(stream.take_until(stopping())).keep_alive(KeepAlive::default())
}

pub fn routes() -> Routes {
	Routes::new()
		.prefix("/api")
		.add("/state", get(state))
		.add("/events", get(events))
		.add("/messages", get(list).patch(act))
		.add("/messages/{id}", get(show))
		.add("/messages/{id}/parts/{part}", get(part))
		// unknown API paths answer 404 instead of falling through to the web app
		.add(
			"/{*path}",
			axum::routing::any(|| async { Err::<Response, _>(Error::NotFound) }),
		)
}
