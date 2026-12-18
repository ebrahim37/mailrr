//! Starts the in-process background work: IMAP synchronization and the outgoing queue.
//! Neither waits for the other or blocks the HTTP server.
use async_trait::async_trait;
use loco_rs::{
    Result,
    app::{AppContext, Initializer},
};

use crate::models::{self, outbox, sync};

pub struct Background;

#[async_trait]
impl Initializer for Background {
    fn name(&self) -> String {
        "background".to_string()
    }

    async fn before_run(&self, ctx: &AppContext) -> Result<()> {
        models::init(ctx.config.settings()?)?;
        tokio::spawn(outbox::run(ctx.db.clone()));
        sync::start(ctx.db.clone()).await
    }
}
