use axum::extract::{Multipart, Path, State, multipart::MultipartError};
use loco_rs::prelude::*;
use sea_orm::ConnectionTrait;
use serde::Deserialize;

use super::mail::download;
use crate::models::{
	compose::{self, DraftUpdate, NewDraft},
	settings, stmt,
};

async fn create(State(ctx): State<AppContext>, Json(new): Json<NewDraft>) -> Result<Response> {
	format::json(compose::create(&ctx.db, new).await?)
}

async fn show(State(ctx): State<AppContext>, Path(id): Path<i64>) -> Result<Response> {
	format::json(compose::get(&ctx.db, id).await?)
}

async fn update(
	State(ctx): State<AppContext>,
	Path(id): Path<i64>,
	Json(u): Json<DraftUpdate>,
) -> Result<Response> {
	format::json(compose::update(&ctx.db, id, u).await?)
}

async fn remove(State(ctx): State<AppContext>, Path(id): Path<i64>) -> Result<Response> {
	compose::delete(&ctx.db, id).await?;
	format::empty_json()
}

async fn attach(
	State(ctx): State<AppContext>,
	Path(id): Path<i64>,
	mut form: Multipart,
) -> Result<Response> {
	// a form over the body limit (see limit_payload in config.rs) ends in an error
	let failed = |e: MultipartError| {
		Error::BadRequest(match e.status().as_u16() {
			413 => format!(
				"Attachments can add up to at most {} MB.",
				settings().send_max_mb
			),
			_ => e.body_text(),
		})
	};
	let mut added = vec![];
	while let Some(field) = form.next_field().await.map_err(failed)? {
		let name = field.file_name().unwrap_or("attachment").to_string();
		let kind = field.content_type().filter(|k| {
			k.chars()
				.all(|c| c.is_ascii_alphanumeric() || "/.+-".contains(c))
		});
		let kind = kind.unwrap_or("application/octet-stream").to_lowercase();
		let data = field.bytes().await.map_err(failed)?;
		added.push(compose::attach(&ctx.db, id, &name, &kind, data.to_vec()).await?);
	}
	format::json(added)
}

async fn attachment(State(ctx): State<AppContext>, Path(id): Path<i64>) -> Result<Response> {
	let sql = "SELECT name, type, data FROM attachments WHERE id = ?";
	let row = ctx
		.db
		.query_one_raw(stmt(sql, vals![id]))
		.await?
		.ok_or(Error::NotFound)?;
	download(
		&row.try_get::<String>("", "name")?,
		&row.try_get::<String>("", "type")?,
		row.try_get("", "data")?,
	)
}

async fn detach(State(ctx): State<AppContext>, Path(id): Path<i64>) -> Result<Response> {
	compose::detach(&ctx.db, id).await?;
	format::empty_json()
}

#[derive(Deserialize)]
struct Send {
	/// scheduled time in UTC milliseconds, omitted for an immediate (undoable) send
	at: Option<i64>,
}

async fn send(
	State(ctx): State<AppContext>,
	Path(id): Path<i64>,
	Json(s): Json<Send>,
) -> Result<Response> {
	format::json(compose::send(&ctx.db, id, s.at).await?)
}

async fn cancel(State(ctx): State<AppContext>, Path(id): Path<i64>) -> Result<Response> {
	compose::cancel(&ctx.db, id).await?;
	format::empty_json()
}

pub fn routes() -> Routes {
	Routes::new()
		.prefix("/api")
		.add("/drafts", post(create))
		.add("/drafts/{id}", get(show).put(update).delete(remove))
		.add("/drafts/{id}/attachments", post(attach))
		.add("/drafts/{id}/send", post(send))
		.add("/drafts/{id}/cancel", post(cancel))
		.add("/attachments/{id}", get(attachment).delete(detach))
}
