use std::path::Path;

use loco_rs::prelude::async_trait;
use axum::{
	extract::Request,
	http::{
		HeaderValue, StatusCode,
		header::{CACHE_CONTROL, HOST},
	},
	middleware::{self, Next},
	response::{IntoResponse, Response},
};
use loco_rs::{
	Result,
	app::{AppContext, Hooks, Initializer},
	bgworker::Queue,
	boot::{BootResult, StartMode, create_app},
	config::Config,
	controller::AppRoutes,
	environment::Environment,
	task::Tasks,
};
use tower_http::services::{ServeDir, ServeFile};

use crate::{config, controllers, initializers, migration::Migrator, models};

pub struct App;

/// Mailrr has no login, so it must only be reachable on a private network
/// requests must also name this host, which stops DNS-rebinding pages from reading the API through
/// the browser
async fn allowed_host(req: Request, next: Next) -> Response {
	let name = |url: &str| {
		let url = url.to_lowercase();
		let host = url.split_once("://").map_or(url.as_str(), |(_, rest)| rest);
		let host = host.split('/').next().unwrap_or_default();
		match host.rsplit_once(':') {
			Some((name, port)) if port.chars().all(|c| c.is_ascii_digit()) => name.to_string(),
			_ => host.to_string(),
		}
	};
	let host = req.headers().get(HOST).and_then(|h| h.to_str().ok());
	let host = name(host.unwrap_or_default());
	if ["localhost", "127.0.0.1", "[::1]"].contains(&host.as_str())
		|| host == name(&models::settings().base_url)
	{
		next.run(req).await
	} else {
		(
			StatusCode::MISDIRECTED_REQUEST,
			"Unknown host: set MAILRR_BASE_URL to the address used to open Mailrr.",
		)
			.into_response()
	}
}

/// built assets have content hashes in their names and never change
/// everything else (the page itself) is revalidated so a new build is picked up at once
async fn cache_control(req: Request, next: Next) -> Response {
	let path = req.uri().path();
	let value = if path.starts_with("/assets/") {
		Some("public, max-age=31536000, immutable")
	} else if !path.starts_with("/api/") {
		Some("no-cache")
	} else {
		None
	};
	let mut res = next.run(req).await;
	if let Some(value) = value
		&& res.status().is_success()
	{
		res.headers_mut()
			.insert(CACHE_CONTROL, HeaderValue::from_static(value));
	}
	res
}

#[async_trait]
impl Hooks for App {
	fn app_name() -> &'static str {
		env!("CARGO_CRATE_NAME")
	}

	fn app_version() -> String {
		env!("CARGO_PKG_VERSION").to_string()
	}

	async fn load_config(_environment: &Environment) -> Result<Config> {
		config::load()
	}

	async fn boot(
		mode: StartMode,
		environment: &Environment,
		config: Config,
	) -> Result<BootResult> {
		create_app::<Self, Migrator>(mode, environment, config).await
	}

	async fn initializers(_ctx: &AppContext) -> Result<Vec<Box<dyn Initializer>>> {
		Ok(vec![Box::new(initializers::background::Background)])
	}

	fn routes(_ctx: &AppContext) -> AppRoutes {
		AppRoutes::with_default_routes()
			.add_route(controllers::mail::routes())
			.add_route(controllers::drafts::routes())
			.add_route(controllers::settings::routes())
	}

	async fn after_routes(router: axum::Router, _ctx: &AppContext) -> Result<axum::Router> {
		// paths that are not files get the page itself (single-page app), except under /assets
		// a missing asset is from another build, and the page must not be cached in its place
		let dir = Path::new(&models::settings().frontend);
		let serve = |dir| ServeDir::new(dir).precompressed_br().precompressed_gzip();
		let page = ServeFile::new(dir.join("index.html"))
			.precompressed_br()
			.precompressed_gzip();
		Ok(router
			.nest_service("/assets", serve(dir.join("assets")))
			.fallback_service(serve(dir.to_path_buf()).fallback(page))
			.layer(middleware::from_fn(cache_control))
			.layer(middleware::from_fn(allowed_host)))
	}

	async fn connect_workers(_ctx: &AppContext, _queue: &Queue) -> Result<()> {
		Ok(())
	}

	fn register_tasks(_tasks: &mut Tasks) {}

	async fn truncate(_ctx: &AppContext) -> Result<()> {
		Ok(())
	}

	async fn seed(_ctx: &AppContext, _base: &Path) -> Result<()> {
		Ok(())
	}
}
