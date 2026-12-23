//! Copies of the database, made while the service runs.
//!
//! Copying the files is not enough: the last changes are in the write-ahead log, and a copy taken
//! during a write may not open at all. SQLite makes the copy itself, from one moment in time.

use std::{
    fs, io,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context, bail, ensure};
use chrono::{Local, NaiveDate};
use serde::Deserialize;
use sqlx::{ConnectOptions, Connection, sqlite::SqliteConnectOptions};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BackupConfig {
    /// Better on another disk, or in a folder that is copied elsewhere.
    pub folder: PathBuf,
    /// How many daily copies stay.
    #[serde(default = "default_keep")]
    pub keep: usize,
}

fn default_keep() -> usize {
    14
}

/// Writes a copy of the database to a new file, and checks it.
pub async fn copy(database: &Path, target: &Path) -> anyhow::Result<()> {
    ensure!(database.is_file(), "there is no database at {}", database.display());
    ensure!(!target.exists(), "{} is already there: choose another name", target.display());
    let name = target.file_name().context("the backup needs the name of a file")?;
    // Under its real name only once it is complete, so half a copy is never taken for a good one.
    let mut part_name = name.to_owned();
    part_name.push(".part");
    let part = target.with_file_name(part_name);
    remove_if_there(&part)?;

    let written = write(database, &part).await;
    if let Err(error) = written {
        let _ = remove_if_there(&part);
        return Err(error.context(format!("cannot write the backup {}", target.display())));
    }
    fs::rename(&part, target).with_context(|| format!("cannot name {}", target.display()))
}

async fn write(database: &Path, part: &Path) -> anyhow::Result<()> {
    // Not `db::open`: that applies migrations, and the running service may be an older version.
    let mut source = SqliteConnectOptions::new()
        .filename(database)
        .busy_timeout(Duration::from_secs(30))
        .connect()
        .await?;
    let path = part.to_str().context("the path is not valid Unicode")?;
    sqlx::query("VACUUM INTO ?").bind(path).execute(&mut source).await?;
    source.close().await?;
    // SQLite leaves this to us. Writable, because Windows refuses it otherwise.
    fs::OpenOptions::new().write(true).open(part)?.sync_all()?;

    let mut copy = SqliteConnectOptions::new()
        .filename(part)
        .read_only(true)
        .immutable(true)
        .connect()
        .await?;
    let answer: String =
        sqlx::query_scalar("PRAGMA integrity_check(1)").fetch_one(&mut copy).await?;
    copy.close().await?;
    if answer != "ok" {
        bail!("the copy is damaged: {answer}");
    }
    Ok(())
}

fn remove_if_there(file: &Path) -> io::Result<()> {
    match fs::remove_file(file) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

/// Makes the copy of the day, if it is not there yet, and removes the oldest ones.
pub async fn daily(database: &Path, config: &BackupConfig, day: NaiveDate) -> anyhow::Result<bool> {
    let target = config.folder.join(day.format("shelfcast-%Y-%m-%d.db").to_string());
    if target.exists() {
        return Ok(false);
    }
    fs::create_dir_all(&config.folder)
        .with_context(|| format!("cannot create {}", config.folder.display()))?;
    copy(database, &target).await?;

    let mut copies = Vec::new();
    for entry in fs::read_dir(&config.folder)? {
        let path = entry?.path();
        // Only the ones made here: the folder may hold other things.
        if day_of(&path).is_some() {
            copies.push(path);
        }
    }
    copies.sort_by_key(|path| day_of(path));
    let extra = copies.len().saturating_sub(config.keep.max(1));
    for path in &copies[..extra] {
        fs::remove_file(path).with_context(|| format!("cannot remove {}", path.display()))?;
    }
    Ok(true)
}

fn day_of(path: &Path) -> Option<NaiveDate> {
    NaiveDate::parse_from_str(path.file_name()?.to_str()?, "shelfcast-%Y-%m-%d.db").ok()
}

/// Looks every hour, so that a computer turned off at night still gets its copy.
pub async fn daily_forever(database: PathBuf, config: BackupConfig) {
    let mut timer = tokio::time::interval(Duration::from_secs(60 * 60));
    loop {
        timer.tick().await;
        match daily(&database, &config, Local::now().date_naive()).await {
            Ok(true) => tracing::info!("backup made in {}", config.folder.display()),
            Ok(false) => {}
            Err(error) => tracing::error!("no backup today: {error:#}"),
        }
    }
}
