//! What the parts of the service share.

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use chrono::Utc;
use sqlx::SqlitePool;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

use crate::{
    erp::ErpConfig,
    ingest::{self, Options, Report},
};

pub type Shared = Arc<App>;

pub struct App {
    pub pool: SqlitePool,
    pub erp: Option<ErpConfig>,
    pub admin_token: String,
    /// A second token, for an ERP that pushes: it can send products and nothing else.
    pub ingest_token: Option<String>,
    pub shutdown: CancellationToken,
    changes: broadcast::Sender<()>,
    screens: Mutex<HashMap<String, usize>>,
    sync: tokio::sync::Mutex<()>,
}

impl App {
    pub fn new(
        pool: SqlitePool,
        erp: Option<ErpConfig>,
        admin_token: String,
        ingest_token: Option<String>,
    ) -> Shared {
        Arc::new(Self {
            pool,
            erp,
            admin_token,
            ingest_token,
            shutdown: CancellationToken::new(),
            changes: broadcast::channel(16).0,
            screens: Mutex::default(),
            sync: tokio::sync::Mutex::default(),
        })
    }

    /// Tells the connected screens to look again. Each one gets data only if its own changed.
    pub fn notify(&self) {
        let _ = self.changes.send(()); // An error only means that nobody is listening.
    }

    pub fn changes(&self) -> broadcast::Receiver<()> {
        self.changes.subscribe()
    }

    /// Counts a screen as connected until the guard is dropped, however the connection ends.
    pub fn connect_screen(self: &Arc<Self>, id: &str) -> ScreenGuard {
        *self.screens.lock().unwrap().entry(id.to_owned()).or_default() += 1;
        ScreenGuard { app: Arc::clone(self), id: id.to_owned() }
    }

    pub fn connected_screens(&self, id: &str) -> usize {
        self.screens.lock().unwrap().get(id).copied().unwrap_or(0)
    }

    /// Fetches from the ERP and applies. `None` when there is no ERP to read.
    pub async fn sync_erp(&self, force: bool) -> Option<anyhow::Result<Report>> {
        let erp = self.erp.as_ref()?;
        let source = erp.source.as_ref()?;
        let _one_at_a_time = self.sync.lock().await;
        let started = Utc::now();
        let outcome = async {
            let rows = source.fetch().await?;
            // The time of the prices is when they are applied, not when the download began.
            let options = Options { force, ..Options::new(erp.mode) };
            ingest::apply_rows(&self.pool, &erp.mapping, &rows, options).await
        }
        .await;
        self.finish_run("erp", started, &outcome).await;
        Some(outcome)
    }

    pub async fn finish_run(
        &self,
        source: &str,
        started: chrono::DateTime<Utc>,
        outcome: &anyhow::Result<Report>,
    ) {
        match outcome {
            Ok(report) => tracing::info!(
                source,
                received = report.received,
                price_changes = report.price_changes,
                removed = report.removed,
                rejected = report.rejected_count,
                "import done"
            ),
            Err(error) => tracing::error!(source, "import failed: {error:#}"),
        }
        if let Err(error) = ingest::record_run(&self.pool, source, started, outcome).await {
            tracing::error!("cannot record the import: {error:#}");
        }
        if outcome.as_ref().is_ok_and(Report::has_changes) {
            self.notify();
        }
    }

    pub async fn sync_forever(self: Arc<Self>) {
        let reads = self.erp.as_ref().filter(|erp| erp.source.is_some() && erp.every_seconds > 0);
        let Some(seconds) = reads.map(|erp| erp.every_seconds) else { return };
        let mut timer = tokio::time::interval(Duration::from_secs(seconds));
        timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tokio::select! {
                () = self.shutdown.cancelled() => return,
                _ = timer.tick() => { self.sync_erp(false).await; }
            }
        }
    }
}

pub struct ScreenGuard {
    app: Shared,
    id: String,
}

impl Drop for ScreenGuard {
    fn drop(&mut self) {
        let mut screens = self.app.screens.lock().unwrap();
        if let Some(count) = screens.get_mut(&self.id) {
            *count -= 1;
            if *count == 0 {
                screens.remove(&self.id);
            }
        }
    }
}
