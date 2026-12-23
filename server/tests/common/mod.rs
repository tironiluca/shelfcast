#![allow(dead_code)] // Each test file uses a part of it.

use chrono::{DateTime, TimeZone, Utc};
use serde_json::Value;
use shelfcast::{
    db,
    ingest::{self, Mode, Options, Report},
    mapping::Mapping,
    shelf::{self, Filter, ShelfItem},
};
use sqlx::SqlitePool;
use tempfile::TempDir;

pub const EAN: &str = "4006381333931";
pub const OTHER: &str = "0036000291452";

pub struct TestDb {
    pub pool: SqlitePool,
    _folder: TempDir,
}

pub async fn database() -> TestDb {
    let folder = tempfile::tempdir().unwrap();
    let pool = db::open(&folder.path().join("test.db")).await.unwrap();
    TestDb { pool, _folder: folder }
}

pub fn day(day: i64) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(2026, 1, 1, 9, 0, 0).unwrap() + chrono::Duration::days(day)
}

impl TestDb {
    pub async fn apply(&self, at: i64, rows: &[Value]) -> Report {
        self.apply_with(Options { now: day(at), ..Options::new(Mode::Delta) }, rows).await.unwrap()
    }

    pub async fn apply_with(&self, options: Options, rows: &[Value]) -> anyhow::Result<Report> {
        ingest::apply_rows(&self.pool, &Mapping::default(), rows, options).await
    }

    pub async fn items(&self) -> Vec<ShelfItem> {
        let filter = Filter { store_id: 1, limit: 1000, ..Filter::default() };
        shelf::list(&self.pool, &filter).await.unwrap().0
    }

    pub async fn item(&self, ean: &str) -> ShelfItem {
        self.items().await.into_iter().find(|item| item.ean == ean).expect("not on the shelf")
    }
}
