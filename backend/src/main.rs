use loco_rs::cli;
use mailrr::{app::App, config, migration::Migrator};

#[cfg(target_env = "musl")]
#[global_allocator]
static ALLOCATOR: mimalloc::MiMalloc = mimalloc::MiMalloc;

#[tokio::main]
async fn main() -> loco_rs::Result<()> {
	// SQLite creates the database file but not its directory
	std::fs::create_dir_all(config::text("MAILRR_DATA", "data"))?;
	let _ = tokio_rustls::rustls::crypto::aws_lc_rs::default_provider().install_default();
	cli::main::<App, Migrator>().await
}
