//! A copy must be whole, whatever the service is doing, and must not be lost to the next one.

mod common;

use std::{fs, path::Path};

use chrono::NaiveDate;
use common::{day, ean8};
use serde_json::json;
use shelfcast::{
    backup::{self, BackupConfig},
    db,
    ingest::{self, Mode, Options},
    mapping::Mapping,
};
use sqlx::SqlitePool;

const BATCH: u32 = 50;

async fn import(pool: &SqlitePool, batch: u32) {
    let rows: Vec<_> = (batch * BATCH..(batch + 1) * BATCH)
        .map(|index| json!({ "ean": ean8(index), "model": "x".repeat(200), "price": 10 }))
        .collect();
    let options = Options { now: day(0), ..Options::new(Mode::Delta) };
    let report = ingest::apply_rows(pool, &Mapping::default(), &rows, options).await.unwrap();
    assert_eq!(report.created, BATCH as usize);
}

async fn count(file: &Path) -> (i64, i64, i64) {
    let pool = db::open(file).await.unwrap();
    let counts = sqlx::query_as(
        "SELECT (SELECT COUNT(*) FROM product), (SELECT COUNT(*) FROM offer),
                (SELECT COUNT(*) FROM price_period)",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    pool.close().await;
    counts
}

#[tokio::test(flavor = "multi_thread")]
async fn a_backup_during_imports_has_whole_imports_only() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("shelfcast.db");
    let pool = db::open(&file).await.unwrap();
    import(&pool, 0).await;

    let writer = tokio::spawn({
        let pool = pool.clone();
        async move {
            for batch in 1..40 {
                import(&pool, batch).await;
            }
        }
    });
    let mut copies = Vec::new();
    while !writer.is_finished() {
        let copy = folder.path().join(format!("copy-{}.db", copies.len()));
        backup::copy(&file, &copy).await.unwrap();
        copies.push(copy);
    }
    writer.await.unwrap();

    assert!(copies.len() > 1, "the backups were to run during the imports");
    let mut before = 0;
    for copy in &copies {
        let (products, offers, periods) = count(copy).await;
        assert_eq!((products, offers), (periods, periods));
        assert_eq!(products % i64::from(BATCH), 0, "half an import");
        assert!(products >= before.max(i64::from(BATCH)), "a later copy has less");
        before = products;
    }
}

#[tokio::test]
async fn a_backup_never_replaces_a_file_and_leaves_nothing_behind() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("shelfcast.db");
    let copy = folder.path().join("copy.db");
    let error = backup::copy(&file, &copy).await.unwrap_err();
    assert!(error.to_string().contains("no database"), "{error}");
    assert!(!file.exists(), "asking for a backup must not make a database");

    let pool = db::open(&file).await.unwrap();
    fs::write(&copy, "something else").unwrap();
    let error = backup::copy(&file, &copy).await.unwrap_err();
    assert!(error.to_string().contains("already there"), "{error}");
    assert_eq!(fs::read_to_string(&copy).unwrap(), "something else");

    // What an interrupted backup left does not stop the next one.
    let part = folder.path().join("second.db.part");
    fs::write(&part, "half").unwrap();
    backup::copy(&file, &folder.path().join("second.db")).await.unwrap();
    assert!(!part.exists());
    pool.close().await;

    fs::write(&file, "not a database, but long enough to be read as the header of one".repeat(20))
        .unwrap();
    backup::copy(&file, &folder.path().join("third.db")).await.unwrap_err();
    assert!(
        !folder.path().join("third.db").exists() && !folder.path().join("third.db.part").exists()
    );
}

#[tokio::test]
async fn restoring_as_the_readme_says_brings_the_data_back() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("shelfcast.db");
    let copy = folder.path().join("copy.db");
    let pool = db::open(&file).await.unwrap();
    import(&pool, 0).await;
    backup::copy(&file, &copy).await.unwrap();
    import(&pool, 1).await;
    pool.close().await;

    for name in ["shelfcast.db", "shelfcast.db-wal", "shelfcast.db-shm"] {
        let _ = fs::remove_file(folder.path().join(name));
    }
    fs::copy(&copy, &file).unwrap();
    assert_eq!(count(&file).await.0, i64::from(BATCH));

    let pool = db::open(&file).await.unwrap();
    import(&pool, 1).await; // It is a working database, not only a readable one.
}

#[tokio::test]
async fn keeps_one_copy_a_day_and_the_last_few() {
    let folder = tempfile::tempdir().unwrap();
    let file = folder.path().join("shelfcast.db");
    let _pool = db::open(&file).await.unwrap();
    let config = BackupConfig { folder: folder.path().join("backups"), keep: 3 };
    let date = |day| NaiveDate::from_ymd_opt(2026, 1, day).unwrap();

    assert!(backup::daily(&file, &config, date(1)).await.unwrap());
    assert!(!backup::daily(&file, &config, date(1)).await.unwrap(), "one a day");
    // Not made here, so not ours to remove.
    fs::write(config.folder.join("shelfcast-before-the-move.db"), "").unwrap();
    fs::write(config.folder.join("notes.txt"), "").unwrap();
    for day in 2..=5 {
        backup::daily(&file, &config, date(day)).await.unwrap();
    }
    let mut names: Vec<_> = fs::read_dir(&config.folder)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert_eq!(
        names,
        [
            "notes.txt",
            "shelfcast-2026-01-03.db",
            "shelfcast-2026-01-04.db",
            "shelfcast-2026-01-05.db",
            "shelfcast-before-the-move.db",
        ]
    );
}
