//! The rules of the price history: what may be called a discount, and what an import may remove.

mod common;

use common::{EAN, OTHER, database, day};
use serde_json::json;
use shelfcast::{
    ingest::{Mode, Options},
    shelf::SaleStatus,
};

#[tokio::test]
async fn compares_with_the_lowest_price_of_the_30_days_before_the_sale() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 80 })]).await; // Too old to count.
    db.apply(10, &[json!({ "ean": EAN, "price": 120 })]).await;
    db.apply(50, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(55, &[json!({ "ean": EAN, "price": 130 })]).await;
    db.apply(60, &[json!({ "ean": EAN, "sale_price": 90 })]).await;

    let sale = db.item(EAN).await.sale.unwrap();
    assert_eq!(sale.status, SaleStatus::Valid);
    assert_eq!(sale.prior_cents, Some(10_000), "neither the 130 before nor the 80 of long ago");
    assert_eq!(sale.prior_days, Some(30));
    assert_eq!(sale.percent, 10, "off the 100, not off the 130");
}

#[tokio::test]
async fn a_price_that_ended_exactly_30_days_before_does_not_count() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 50 })]).await;
    db.apply(30, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(60, &[json!({ "ean": EAN, "sale_price": 70 })]).await;
    assert_eq!(db.item(EAN).await.sale.unwrap().prior_cents, Some(10_000));
}

#[tokio::test]
async fn a_deeper_cut_keeps_the_price_before_the_first_one() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(40, &[json!({ "ean": EAN, "sale_price": 80 })]).await;
    db.apply(45, &[json!({ "ean": EAN, "sale_price": 60 })]).await;

    let sale = db.item(EAN).await.sale.unwrap();
    assert_eq!((sale.prior_cents, sale.percent), (Some(10_000), 40));
}

#[tokio::test]
async fn a_new_sale_after_an_interruption_starts_again() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(40, &[json!({ "ean": EAN, "sale_price": 70 })]).await;
    db.apply(45, &[json!({ "ean": EAN, "sale_price": null })]).await;
    db.apply(50, &[json!({ "ean": EAN, "sale_price": 70 })]).await;

    let sale = db.item(EAN).await.sale.unwrap();
    assert_eq!(sale.status, SaleStatus::NotLower, "it was already sold for 70 this month");
    assert_eq!(sale.percent, 0);
}

#[tokio::test]
async fn a_smaller_discount_is_a_new_sale() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(40, &[json!({ "ean": EAN, "sale_price": 60 })]).await;
    db.apply(45, &[json!({ "ean": EAN, "sale_price": 80 })]).await;
    assert_eq!(db.item(EAN).await.sale.unwrap().status, SaleStatus::NotLower);
}

#[tokio::test]
async fn without_history_nothing_is_a_discount() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 100, "sale_price": 50 })]).await;
    let sale = db.item(EAN).await.sale.unwrap();
    assert_eq!((sale.status, sale.prior_cents), (SaleStatus::NoHistory, None));
}

#[tokio::test]
async fn says_how_many_days_the_history_covers() {
    let db = database().await;
    db.apply(0, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(12, &[json!({ "ean": EAN, "sale_price": 90 })]).await;
    assert_eq!(db.item(EAN).await.sale.unwrap().prior_days, Some(12));
}

#[tokio::test]
async fn each_store_has_its_own_prices() {
    let db = database().await;
    sqlx::query("INSERT INTO store (code, name) VALUES ('B', 'B')")
        .execute(&db.pool)
        .await
        .unwrap();
    db.apply(0, &[json!({ "ean": EAN, "price": 100 })]).await;
    db.apply(1, &[json!({ "ean": EAN, "price": 90, "store": "b" })]).await;

    assert_eq!(db.item(EAN).await.price_cents, 10_000);
    let other: i64 = sqlx::query_scalar("SELECT price_cents FROM shelf_item WHERE store_id = 2")
        .fetch_one(&db.pool)
        .await
        .unwrap();
    assert_eq!(other, 9_000);

    let report = db.apply(2, &[json!({ "ean": EAN, "price": 1, "store": "C" })]).await;
    assert!(report.rejected[0].reason.contains("no store"), "{report:?}");
}

#[tokio::test]
async fn the_same_import_twice_changes_nothing() {
    let db = database().await;
    let rows = [json!({ "ean": EAN, "brand": "X", "price": 100, "sale_price": 90 })];
    assert_eq!(db.apply(0, &rows).await.created, 1);
    assert!(!db.apply(1, &rows).await.has_changes());
    let periods: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM price_period").fetch_one(&db.pool).await.unwrap();
    assert_eq!(periods, 1);
}

#[tokio::test]
async fn only_tags_that_changed_are_queued() {
    let db = database().await;
    let rows = [json!({ "ean": EAN, "price": 100 }), json!({ "ean": OTHER, "price": 50 })];
    db.apply(0, &rows).await;
    sqlx::query("DELETE FROM print_queue").execute(&db.pool).await.unwrap();

    db.apply(1, &[json!({ "ean": EAN, "price": 110 }), json!({ "ean": OTHER, "price": 50 })]).await;
    assert_eq!(db.item(EAN).await.queued.as_deref(), Some("price"));
    assert_eq!(db.item(OTHER).await.queued, None);

    db.apply(2, &[json!({ "ean": OTHER, "model": "New name" })]).await;
    assert_eq!(db.item(OTHER).await.queued.as_deref(), Some("details"));
}

#[tokio::test]
async fn a_full_import_removes_what_is_missing_but_not_what_was_rejected() {
    let db = database().await;
    let gone = "96385074";
    let rows: Vec<_> = [EAN, OTHER, gone].map(|e| json!({ "ean": e, "price": 10 })).into();
    db.apply(0, &rows).await;

    let full = Options { now: day(1), ..Options::new(Mode::Full) };
    let rows = [json!({ "ean": EAN, "price": 10 }), json!({ "ean": OTHER, "price": "oops" })];
    let report = db.apply_with(full, &rows).await.unwrap();
    assert_eq!((report.removed, report.rejected_count), (1, 1));
    assert_eq!(db.items().await.len(), 2);

    // Back after a while: its old price still counts for the 30 days.
    db.apply(5, &[json!({ "ean": gone, "price": 20, "sale_price": 15 })]).await;
    assert_eq!(db.item(gone).await.sale.unwrap().status, SaleStatus::NotLower);
}

#[tokio::test]
async fn half_a_catalogue_is_refused_unless_forced() {
    let db = database().await;
    let rows: Vec<_> = (0..30).map(|i| json!({ "ean": ean8(i), "price": 10 })).collect();
    assert_eq!(db.apply(0, &rows).await.created, 30);

    let full = Options { now: day(1), ..Options::new(Mode::Full) };
    let error = db.apply_with(full, &rows[..10]).await.unwrap_err();
    assert!(error.to_string().contains("20 of 30"), "{error}");
    assert_eq!(db.items().await.len(), 30, "nothing was saved");

    db.apply_with(Options { force: true, ..full }, &rows[..10]).await.unwrap();
    assert_eq!(db.items().await.len(), 10);
}

#[tokio::test]
async fn a_dry_run_reports_and_saves_nothing() {
    let db = database().await;
    let dry = Options { dry_run: true, ..Options::new(Mode::Delta) };
    let rows = [json!({ "ean": EAN, "price": 10 }), json!({ "ean": EAN, "price": 11 })];
    let report = db.apply_with(dry, &rows).await.unwrap();
    assert_eq!((report.created, report.rejected_count), (1, 1), "the second is a duplicate");
    assert!(db.items().await.is_empty());
}

fn ean8(index: u32) -> String {
    let body = format!("{:07}", 2_000_000 + index);
    let sum: u32 = body
        .bytes()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 3 } else { 1 })
        .sum();
    format!("{body}{}", (10 - sum % 10) % 10)
}
