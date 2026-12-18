use loco_rs::cli;
use mailrr::app::App;
use migration::Migrator;

#[tokio::main]
async fn main() -> loco_rs::Result<()> {
    // SQLite creates the database file but not its directory.
    std::fs::create_dir_all(std::env::var("MAILRR_DATA").unwrap_or_else(|_| "data".into()))?;
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    cli::main::<App, Migrator>().await
}
