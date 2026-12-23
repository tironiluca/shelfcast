use std::{fs, path::PathBuf};

use anyhow::Context;
use chrono::Utc;
use clap::{Parser, Subcommand};
use shelfcast::{
    api,
    app::App,
    config::Config,
    db, demo,
    erp::parse_csv,
    ingest::{self, Mode, Options, Report},
    mapping::Mapping,
};
use tokio::net::TcpListener;

/// Shelf prices from the ERP to printed tags and in-store screens.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// The configuration file; without one the defaults are used, and no ERP.
    #[arg(long, short, global = true, env = "SHELFCAST_CONFIG")]
    config: Option<PathBuf>,
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// Run the service (what happens without a command).
    Serve,
    /// Fill an empty database with an invented shop.
    Demo,
    /// Read the ERP once and stop.
    Sync {
        /// Accept a full import that removes more than half of a store's products.
        #[arg(long)]
        force: bool,
    },
    /// Import a CSV file.
    Import {
        file: PathBuf,
        /// The category of the rows, when the file has no such column.
        #[arg(long, default_value = "")]
        category: String,
        /// The code of the store, when the file has no such column. All of them by default.
        #[arg(long, default_value = "")]
        store: String,
        /// Columns to keep as attributes of the product; repeat for each one.
        #[arg(long = "attribute")]
        attributes: Vec<String>,
        /// The file is the whole catalogue: remove what is not in it.
        #[arg(long)]
        full: bool,
        #[arg(long)]
        force: bool,
        /// Show what would happen and save nothing.
        #[arg(long)]
        dry_run: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,sqlx=warn".into()),
        )
        .init();
    let cli = Cli::parse();
    let config = Config::load(cli.config)?;
    fs::create_dir_all(&config.data_dir)
        .with_context(|| format!("cannot create {}", config.data_dir.display()))?;
    let pool = db::open(&config.database_file()).await?;

    match cli.command.unwrap_or(Command::Serve) {
        Command::Serve => serve(config, pool).await,
        Command::Demo => demo::fill(&pool).await,
        Command::Sync { force } => {
            let app = App::new(pool, config.erp, String::new(), None);
            let outcome = app.sync_erp(force).await.context("no ERP is configured")?;
            print(&outcome?)
        }
        Command::Import { file, category, store, attributes, full, force, dry_run } => {
            let bytes =
                fs::read(&file).with_context(|| format!("cannot read {}", file.display()))?;
            let (_, mut rows) = parse_csv(&bytes, None)?;
            api::fill_missing(&mut rows, "category", &category);
            api::fill_missing(&mut rows, "store", &store);
            let mapping = Mapping::default().with_attributes(attributes);
            let mode = if full { Mode::Full } else { Mode::Delta };
            let options = Options { force, dry_run, ..Options::new(mode) };
            let started = Utc::now();
            let outcome = ingest::apply_rows(&pool, &mapping, &rows, options).await;
            if !dry_run {
                ingest::record_run(&pool, "csv", started, &outcome).await?;
            }
            print(&outcome?)
        }
    }
}

fn print(report: &Report) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string_pretty(report)?);
    Ok(())
}

async fn serve(config: Config, pool: sqlx::SqlitePool) -> anyhow::Result<()> {
    let admin_token = config.admin_token()?;
    let ingest_token = std::env::var("SHELFCAST_INGEST_TOKEN").ok().filter(|t| !t.is_empty());
    let app = App::new(pool, config.erp, admin_token, ingest_token);
    let sync = tokio::spawn(app.clone().sync_forever());

    let listener = TcpListener::bind(config.bind)
        .await
        .with_context(|| format!("cannot listen on {}", config.bind))?;
    tracing::info!("open http://{}", listener.local_addr()?);
    let shutdown = app.shutdown.clone();
    axum::serve(listener, api::router(app.clone()))
        .with_graceful_shutdown(async move {
            stop_requested().await;
            // Closes the feeds of the screens too: they never end by themselves.
            shutdown.cancel();
        })
        .await?;
    sync.await?;
    app.pool.close().await;
    Ok(())
}

async fn stop_requested() {
    let ctrl_c = async { tokio::signal::ctrl_c().await.expect("cannot listen for Ctrl+C") };
    #[cfg(unix)]
    {
        use tokio::signal::unix::{SignalKind, signal};
        let mut terminate = signal(SignalKind::terminate()).expect("cannot listen for SIGTERM");
        tokio::select! {
            () = ctrl_c => {}
            _ = terminate.recv() => {}
        }
    }
    #[cfg(not(unix))]
    ctrl_c.await;
}
