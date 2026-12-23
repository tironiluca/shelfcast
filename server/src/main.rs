use std::{fs, path::PathBuf};

use anyhow::Context;
use chrono::Utc;
use clap::{Parser, Subcommand};
use shelfcast::{
    api,
    app::App,
    backup,
    config::Config,
    db, demo,
    erp::{inspect::inspect, parse_csv},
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
    /// Read the ERP and show its columns, where each one goes and what a sync would do. Saves
    /// nothing.
    Check,
    /// Read the ERP once and stop.
    Sync {
        /// Accept a full import that removes more than half of a store's products.
        #[arg(long)]
        force: bool,
    },
    /// Copy the database to a new file, also while the service runs.
    Backup { file: PathBuf },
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
    let command = cli.command.unwrap_or(Command::Serve);
    if let Command::Backup { file } = command {
        // Before the database is opened as usual, which would create or migrate it.
        backup::copy(&config.database_file(), &file).await?;
        println!("{}", file.display());
        return Ok(());
    }
    fs::create_dir_all(&config.data_dir)
        .with_context(|| format!("cannot create {}", config.data_dir.display()))?;
    let pool = db::open(&config.database_file()).await?;

    match command {
        Command::Backup { .. } => unreachable!("done above"),
        Command::Serve => serve(config, pool).await,
        Command::Demo => demo::fill(&pool).await,
        Command::Check => check(&config, &pool).await,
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

async fn check(config: &Config, pool: &sqlx::SqlitePool) -> anyhow::Result<()> {
    let erp = config.erp.as_ref().context("the configuration has no [erp]")?;
    let source = erp.source.as_ref().context("the configuration has no [erp.source]")?;
    let rows = source.fetch().await?;
    println!("{} rows\n", rows.len());

    let (columns, missing) = inspect(&rows, &erp.mapping);
    let width = columns.iter().map(|c| c.path.chars().count()).max().unwrap_or(0).max(6);
    println!("{:width$}  {:32}  Goes to", "Column", "Example");
    for column in &columns {
        let mut sample: String = column.sample.chars().take(32).collect();
        sample = sample.replace(['\n', '\r', '\t'], " ");
        println!("{:width$}  {sample:32}  {}", column.path, column.used_for.join(", "));
    }
    for field in ["ean", "list_price"] {
        let read = columns.iter().flat_map(|column| &column.used_for);
        let known = read.chain(missing.iter().map(|(_, field)| field)).any(|name| name == field);
        if !known && !rows.is_empty() {
            println!("\nMISSING: say which column is {field}, under [erp.mapping.fields]");
        }
    }
    for (path, field) in &missing {
        println!("\nNOT FOUND: {field} is read from '{path}', which is in none of the rows");
    }

    let options = Options { dry_run: true, ..Options::new(erp.mode) };
    let report = ingest::apply_rows(pool, &erp.mapping, &rows, options).await?;
    println!(
        "\nA sync now: {} new products, {} updated, {} prices set, {} removed; rows rejected: {}",
        report.created, report.updated, report.price_changes, report.removed, report.rejected_count
    );
    for rejected in report.rejected.iter().take(10) {
        println!("  row {}: {}", rejected.row, rejected.reason);
    }
    Ok(())
}

fn print(report: &Report) -> anyhow::Result<()> {
    println!("{}", serde_json::to_string_pretty(report)?);
    Ok(())
}

async fn serve(config: Config, pool: sqlx::SqlitePool) -> anyhow::Result<()> {
    let admin_token = config.admin_token()?;
    let ingest_token = std::env::var("SHELFCAST_INGEST_TOKEN").ok().filter(|t| !t.is_empty());
    if let Some(backup) = config.backup.clone() {
        // Nobody waits for it: an unfinished copy keeps its `.part` name and is made again.
        tokio::spawn(backup::daily_forever(config.database_file(), backup));
    }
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
