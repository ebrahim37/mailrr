use std::{env, fmt::Display, str::FromStr};

use loco_rs::{Error, Result, config::Config};
use serde_json::json;

pub fn text(name: &str, default: &str) -> String {
	env::var(name)
		.ok()
		.filter(|v| !v.is_empty())
		.unwrap_or_else(|| default.to_string())
}

fn number<T: FromStr + Display>(name: &str, default: T) -> Result<T> {
	let value = text(name, &default.to_string());
	value
		.trim()
		.parse()
		.map_err(|_| Error::Message(format!("{name} must be a whole number, not \"{value}\"")))
}

pub fn load() -> Result<Config> {
	let data = text("MAILRR_DATA", "data");
	let base_url = text("MAILRR_BASE_URL", "http://localhost:5173");
	let send_max_mb = number("MAILRR_SEND_MAX_MB", 25_u64)?;
	let config = json!({
		"logger": {
			"enable": true,
			"pretty_backtrace": cfg!(debug_assertions),
			"level": text("LOG_LEVEL", "info"),
			"format": "compact",
		},
		"server": {
			"port": number("PORT", 5150_u16)?,
			"binding": text("BINDING", "127.0.0.1"),
			"host": base_url,
			"middlewares": {
				// one upload: the attachments and a little for the form around them
				"limit_payload": { "body_limit": format!("{}mb", send_max_mb.saturating_add(1)) },
				"forgery_protection": { "enable": true, "mode": "header" },
				// the web app, and the page for unknown paths, are served by app.rs
				"fallback": { "enable": false },
				"static": { "enable": false },
			},
		},
		"workers": { "mode": "BackgroundAsync" },
		"database": {
			"uri": format!("sqlite://{data}/mailrr.sqlite?mode=rwc"),
			"enable_logging": false,
			"connect_timeout": 5000,
			"idle_timeout": 600_000,
			"min_connections": 1,
			"max_connections": 8,
			"auto_migrate": true,
			"dangerously_truncate": false,
			"dangerously_recreate": false,
		},
		"settings": {
			"data": data,
			"frontend": text("MAILRR_FRONTEND", "../frontend/dist"),
			"base_url": base_url,
			"secret_key": text("MAILRR_SECRET_KEY", ""),
			"undo_seconds": number("MAILRR_UNDO_SECONDS", 10_i64)?,
			"body_days": number("MAILRR_BODY_DAYS", 90_i64)?,
			"body_max_mb": number("MAILRR_BODY_MAX_MB", 100_u64)?,
			"send_max_mb": send_max_mb,
			"ntfy_url": text("MAILRR_NTFY_URL", "https://ntfy.sh"),
			"ntfy_topic": text("MAILRR_NTFY_TOPIC", ""),
			"ntfy_token": text("MAILRR_NTFY_TOKEN", ""),
			"ntfy_content": text("MAILRR_NTFY_CONTENT", "subject"),
		},
	});
	serde_json::from_value(config).map_err(|e| Error::Message(format!("configuration: {e}")))
}

#[cfg(test)]
mod tests {
	#[test]
	fn defaults_are_valid() {
		let config = super::load().unwrap();
		config.settings::<crate::models::Settings>().unwrap();
	}
}
