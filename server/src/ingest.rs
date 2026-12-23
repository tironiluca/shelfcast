//! Applies products and prices to the database. Every way in ends up here: ERP sync, push from
//! the ERP, CSV upload and manual edits. So the price history is always complete.

use std::collections::{HashMap, HashSet};

use anyhow::{Context, bail};
use chrono::{DateTime, SubsecRound, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sqlx::{SqliteConnection, SqlitePool, types::Json};

use crate::{mapping::Mapping, problem::Problem};

/// One product as it arrives. `None` means "not sent": what is stored stays as it is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Incoming {
    pub ean: String,
    /// The store's code; `None` is every store.
    pub store: Option<String>,
    pub category: Option<String>,
    pub brand: Option<String>,
    pub model: Option<String>,
    pub description: Option<String>,
    pub energy_class: Option<String>,
    pub list_cents: Option<i64>,
    /// `Some(None)` ends the sale.
    pub sale_cents: Option<Option<i64>>,
    pub attributes: Map<String, Value>,
    /// Attributes are merged by default, so facts typed in by hand survive the next ERP sync.
    pub replace_attributes: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    /// The rows are changes; products that are not there stay on the shelf.
    #[default]
    Delta,
    /// The rows are the whole catalogue; products that are not there leave the shelf.
    Full,
}

#[derive(Debug, Clone, Copy)]
pub struct Options {
    pub mode: Mode,
    /// Do everything, report it, and save nothing.
    pub dry_run: bool,
    /// Let a full import remove more than half of a store's products.
    pub force: bool,
    pub now: DateTime<Utc>,
}

impl Options {
    pub fn new(mode: Mode) -> Self {
        Self { mode, dry_run: false, force: false, now: Utc::now() }
    }
}

#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Rejected {
    /// Counted from 1, without the header.
    pub row: usize,
    pub ean: Option<String>,
    pub reason: String,
    #[serde(flatten)]
    pub problem: Problem,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Report {
    pub received: usize,
    pub created: usize,
    pub updated: usize,
    pub price_changes: usize,
    pub removed: usize,
    pub rejected_count: usize,
    /// The first [`MAX_REJECTED`] of them.
    pub rejected: Vec<Rejected>,
    pub dry_run: bool,
}

const MAX_REJECTED: usize = 200;
/// Below this many removals a full import never asks for confirmation.
const SMALL_REMOVAL: usize = 10;

impl Report {
    pub fn has_changes(&self) -> bool {
        self.created + self.updated + self.price_changes + self.removed > 0
    }

    fn reject(&mut self, row: usize, ean: Option<String>, problem: Problem) {
        self.rejected_count += 1;
        if self.rejected.len() < MAX_REJECTED {
            let reason = problem.to_string();
            self.rejected.push(Rejected { row, ean, reason, problem });
        }
    }
}

pub fn timestamp(at: DateTime<Utc>) -> String {
    at.trunc_subsecs(0).format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Maps raw rows and applies the good ones; the bad ones are listed in the report.
pub async fn apply_rows(
    pool: &SqlitePool,
    mapping: &Mapping,
    rows: &[Value],
    options: Options,
) -> anyhow::Result<Report> {
    apply(pool, rows.iter().map(|row| mapping.map(row)).collect(), options).await
}

type Mapped = Result<Incoming, (Option<String>, Problem)>;

pub async fn apply(
    pool: &SqlitePool,
    rows: Vec<Mapped>,
    options: Options,
) -> anyhow::Result<Report> {
    // IMMEDIATE takes the write lock now, so two imports queue instead of failing half way.
    let mut tx = pool.begin_with("BEGIN IMMEDIATE").await?;
    let stores: Vec<(i64, String)> =
        sqlx::query_as("SELECT id, code FROM store ORDER BY id").fetch_all(&mut *tx).await?;
    let store_ids: HashMap<String, i64> =
        stores.iter().map(|(id, code)| (code.to_lowercase(), *id)).collect();

    let now = timestamp(options.now);
    let mut report = Report { received: rows.len(), dry_run: options.dry_run, ..Report::default() };
    let mut seen: HashSet<(i64, String)> = HashSet::new();
    let mut touched_stores: HashSet<i64> = HashSet::new();
    // Rejected, but still in the catalogue: a full import must not remove them.
    let mut listed: HashSet<String> = HashSet::new();

    for (index, row) in rows.into_iter().enumerate() {
        let row_number = index + 1;
        let item = match row {
            Ok(item) => item,
            Err((ean, problem)) => {
                listed.extend(ean.clone());
                report.reject(row_number, ean, problem);
                continue;
            }
        };
        let targets: Vec<i64> = match &item.store {
            None => stores.iter().map(|(id, _)| *id).collect(),
            Some(code) => match store_ids.get(&code.to_lowercase()) {
                Some(id) => vec![*id],
                None => {
                    listed.insert(item.ean.clone());
                    let problem = Problem::StoreUnknown(code.clone());
                    report.reject(row_number, Some(item.ean), problem);
                    continue;
                }
            },
        };
        if targets.iter().any(|id| seen.contains(&(*id, item.ean.clone()))) {
            report.reject(row_number, Some(item.ean), Problem::BarcodeTwice);
            continue;
        }

        let change = save_product(&mut tx, &item, &now).await?;
        match change {
            ProductChange::Created => report.created += 1,
            ProductChange::Updated => report.updated += 1,
            ProductChange::None => {}
        }
        for store_id in targets {
            seen.insert((store_id, item.ean.clone()));
            touched_stores.insert(store_id);
            if save_offer(&mut tx, store_id, &item, change, &now).await? {
                report.price_changes += 1;
            }
        }
    }

    if options.mode == Mode::Full {
        for store_id in touched_stores {
            report.removed += remove_missing(
                &mut tx,
                store_id,
                |ean| listed.contains(ean) || seen.contains(&(store_id, ean.to_owned())),
                options.force,
                &now,
            )
            .await?;
        }
    }
    if options.dry_run {
        tx.rollback().await?;
    } else {
        tx.commit().await?;
    }
    Ok(report)
}

#[derive(Clone, Copy, PartialEq)]
enum ProductChange {
    None,
    Created,
    Updated,
}

#[derive(sqlx::FromRow, Clone, PartialEq, Default)]
struct Product {
    category: String,
    brand: String,
    model: String,
    description: String,
    energy_class: String,
    attributes: Json<Map<String, Value>>,
}

async fn save_product(
    db: &mut SqliteConnection,
    item: &Incoming,
    now: &str,
) -> anyhow::Result<ProductChange> {
    let stored: Option<Product> = sqlx::query_as(
        "SELECT category, brand, model, description, energy_class, attributes
           FROM product WHERE ean = ?",
    )
    .bind(&item.ean)
    .fetch_optional(&mut *db)
    .await?;

    let mut product = stored.clone().unwrap_or_default();
    for (field, sent) in [
        (&mut product.category, &item.category),
        (&mut product.brand, &item.brand),
        (&mut product.model, &item.model),
        (&mut product.description, &item.description),
        (&mut product.energy_class, &item.energy_class),
    ] {
        if let Some(sent) = sent {
            field.clone_from(sent);
        }
    }
    if item.replace_attributes {
        product.attributes.0.clone_from(&item.attributes);
    } else {
        product.attributes.0.extend(item.attributes.clone());
    }
    product.attributes.0.retain(|_, value| value.as_str() != Some(""));

    let change = match &stored {
        None => ProductChange::Created,
        Some(stored) if *stored != product => ProductChange::Updated,
        Some(_) => return Ok(ProductChange::None),
    };
    sqlx::query(
        "INSERT INTO product (ean, category, brand, model, description, energy_class, attributes, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (ean) DO UPDATE SET
             category = excluded.category, brand = excluded.brand, model = excluded.model,
             description = excluded.description, energy_class = excluded.energy_class,
             attributes = excluded.attributes, updated_at = excluded.updated_at",
    )
    .bind(&item.ean)
    .bind(product.category)
    .bind(product.brand)
    .bind(product.model)
    .bind(product.description)
    .bind(product.energy_class)
    .bind(product.attributes)
    .bind(now)
    .execute(db)
    .await?;
    Ok(change)
}

#[derive(sqlx::FromRow, Clone)]
struct Offer {
    list_cents: i64,
    sale_cents: Option<i64>,
    reduction_since: Option<String>,
    active: bool,
}

/// Returns whether the shelf price changed.
async fn save_offer(
    db: &mut SqliteConnection,
    store_id: i64,
    item: &Incoming,
    product_change: ProductChange,
    now: &str,
) -> anyhow::Result<bool> {
    let stored: Option<Offer> = sqlx::query_as(
        "SELECT list_cents, sale_cents, reduction_since, active
           FROM offer WHERE store_id = ? AND ean = ?",
    )
    .bind(store_id)
    .bind(&item.ean)
    .fetch_optional(&mut *db)
    .await?;
    let on_shelf = stored.as_ref().filter(|offer| offer.active);

    let Some(list) = item.list_cents.or(on_shelf.map(|offer| offer.list_cents)) else {
        return Ok(false); // Texts only, for a product this store does not sell.
    };
    let sale = item
        .sale_cents
        .unwrap_or_else(|| on_shelf.and_then(|offer| offer.sale_cents))
        .filter(|sale| *sale < list);

    if let Some(offer) = on_shelf
        && (offer.list_cents, offer.sale_cents) == (list, sale)
    {
        if product_change == ProductChange::Updated {
            queue_tag(db, store_id, &item.ean, "details", now).await?;
        }
        return Ok(false);
    }

    let reduction_since = sale.map(|sale| match on_shelf {
        // The same campaign, with a deeper cut: the prior price stays the one before the first.
        Some(Offer { sale_cents: Some(old), reduction_since: Some(since), .. }) if sale <= *old => {
            since.clone()
        }
        _ => now.to_owned(),
    });
    sqlx::query(
        "INSERT INTO offer (store_id, ean, list_cents, sale_cents, reduction_since, active)
         VALUES (?, ?, ?, ?, ?, 1)
         ON CONFLICT (store_id, ean) DO UPDATE SET
             list_cents = excluded.list_cents, sale_cents = excluded.sale_cents,
             reduction_since = excluded.reduction_since, active = 1",
    )
    .bind(store_id)
    .bind(&item.ean)
    .bind(list)
    .bind(sale)
    .bind(reduction_since)
    .execute(&mut *db)
    .await?;

    close_period(db, store_id, &item.ean, now).await?;
    sqlx::query(
        "INSERT INTO price_period (store_id, ean, list_cents, sale_cents, valid_from)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(store_id)
    .bind(&item.ean)
    .bind(list)
    .bind(sale)
    .bind(now)
    .execute(&mut *db)
    .await?;
    let reason = if on_shelf.is_some() { "price" } else { "new" };
    queue_tag(db, store_id, &item.ean, reason, now).await?;
    Ok(true)
}

async fn close_period(
    db: &mut SqliteConnection,
    store_id: i64,
    ean: &str,
    now: &str,
) -> sqlx::Result<()> {
    // A price replaced within the same second was never on the shelf.
    sqlx::query(
        "DELETE FROM price_period
          WHERE store_id = ? AND ean = ? AND valid_to IS NULL AND valid_from >= ?",
    )
    .bind(store_id)
    .bind(ean)
    .bind(now)
    .execute(&mut *db)
    .await?;
    sqlx::query(
        "UPDATE price_period SET valid_to = ?
          WHERE store_id = ? AND ean = ? AND valid_to IS NULL",
    )
    .bind(now)
    .bind(store_id)
    .bind(ean)
    .execute(db)
    .await?;
    Ok(())
}

pub async fn queue_tag(
    db: &mut SqliteConnection,
    store_id: i64,
    ean: &str,
    reason: &str,
    now: &str,
) -> sqlx::Result<()> {
    sqlx::query(
        "INSERT INTO print_queue (store_id, ean, reason, queued_at) VALUES (?, ?, ?, ?)
         ON CONFLICT (store_id, ean) DO UPDATE SET
             reason = excluded.reason, queued_at = excluded.queued_at",
    )
    .bind(store_id)
    .bind(ean)
    .bind(reason)
    .bind(now)
    .execute(db)
    .await?;
    Ok(())
}

async fn remove_missing(
    db: &mut SqliteConnection,
    store_id: i64,
    in_catalogue: impl Fn(&str) -> bool,
    force: bool,
    now: &str,
) -> anyhow::Result<usize> {
    let active: Vec<String> =
        sqlx::query_scalar("SELECT ean FROM offer WHERE store_id = ? AND active = 1")
            .bind(store_id)
            .fetch_all(&mut *db)
            .await?;
    let total = active.len();
    let missing: Vec<String> = active.into_iter().filter(|ean| !in_catalogue(ean)).collect();

    // An ERP that answers with half a catalogue is far more likely than a shop that drops it.
    if !force && missing.len() > SMALL_REMOVAL && missing.len() * 2 > total {
        bail!(
            "refused: this full import would remove {} of {total} products. \
             If that is right, run it again with --force",
            missing.len()
        );
    }
    for ean in &missing {
        close_period(db, store_id, ean, now).await?;
        sqlx::query(
            "UPDATE offer SET active = 0, sale_cents = NULL, reduction_since = NULL
              WHERE store_id = ? AND ean = ?",
        )
        .bind(store_id)
        .bind(ean)
        .execute(&mut *db)
        .await?;
        sqlx::query("DELETE FROM print_queue WHERE store_id = ? AND ean = ?")
            .bind(store_id)
            .bind(ean)
            .execute(&mut *db)
            .await?;
    }
    Ok(missing.len())
}

/// Keeps the outcome of an import for the Imports page.
pub async fn record_run(
    pool: &SqlitePool,
    source: &str,
    started: DateTime<Utc>,
    outcome: &anyhow::Result<Report>,
) -> anyhow::Result<()> {
    let (status, message, report) = match outcome {
        Ok(report) if report.rejected_count > 0 => ("partial", String::new(), Some(report)),
        Ok(report) => ("ok", String::new(), Some(report)),
        Err(error) => ("failed", format!("{error:#}"), None),
    };
    let report = match report {
        Some(report) => serde_json::to_string(report).context("report")?,
        None => "{}".to_owned(),
    };
    // A sync every few minutes would bury the runs that did something, so a run repeats the
    // previous one of its source instead of adding a line.
    sqlx::query(
        "DELETE FROM import_run
          WHERE id = (SELECT MAX(id) FROM import_run WHERE source = ?1)
            AND status = ?2 AND message = ?3
            AND COALESCE(json_extract(report, '$.created') + json_extract(report, '$.updated')
                + json_extract(report, '$.price_changes') + json_extract(report, '$.removed'), 0) = 0
            AND COALESCE(json_extract(report, '$.rejected'), '')
                = COALESCE(json_extract(?4, '$.rejected'), '')",
    )
    .bind(source)
    .bind(status)
    .bind(&message)
    .bind(&report)
    .execute(pool)
    .await?;
    sqlx::query(
        "INSERT INTO import_run (source, started_at, status, message, report)
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(source)
    .bind(timestamp(started))
    .bind(status)
    .bind(message)
    .bind(report)
    .execute(pool)
    .await?;
    sqlx::query("DELETE FROM import_run WHERE id <= (SELECT MAX(id) FROM import_run) - 500")
        .execute(pool)
        .await?;
    Ok(())
}
