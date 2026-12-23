//! What tags, screens and the product list show. Reads the `shelf_item` view.

use serde::Serialize;
use serde_json::{Map, Value};
use sqlx::{SqlitePool, types::Json};

#[derive(sqlx::FromRow)]
struct Row {
    ean: String,
    category: String,
    brand: String,
    model: String,
    description: String,
    energy_class: String,
    attributes: Json<Map<String, Value>>,
    list_cents: i64,
    sale_cents: Option<i64>,
    price_cents: i64,
    prior_cents: Option<i64>,
    prior_days: Option<i64>,
    queued: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ShelfItem {
    pub ean: String,
    pub category: String,
    pub brand: String,
    pub model: String,
    pub description: String,
    pub energy_class: String,
    pub attributes: Map<String, Value>,
    pub list_cents: i64,
    /// What the customer pays.
    pub price_cents: i64,
    pub sale: Option<Sale>,
    /// Why its tag has to be printed again, when it has.
    pub queued: Option<String>,
}

/// A reduced price. Only [`SaleStatus::Valid`] may be shown as a discount.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct Sale {
    pub status: SaleStatus,
    /// The lowest price of the 30 days before the reduction.
    pub prior_cents: Option<i64>,
    /// How many of those days are on record.
    pub prior_days: Option<i64>,
    /// Off the prior price, rounded down so that it never promises more than it gives.
    pub percent: i64,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum SaleStatus {
    Valid,
    /// Nothing on record before the reduction, so there is no price to compare with.
    NoHistory,
    /// It was sold for this price, or for less, in the 30 days before.
    NotLower,
}

impl From<Row> for ShelfItem {
    fn from(row: Row) -> Self {
        let sale = row.sale_cents.map(|price| {
            let (status, percent) = match row.prior_cents {
                None => (SaleStatus::NoHistory, 0),
                Some(prior) if prior <= price => (SaleStatus::NotLower, 0),
                Some(prior) => (SaleStatus::Valid, (prior - price) * 100 / prior),
            };
            Sale { status, prior_cents: row.prior_cents, prior_days: row.prior_days, percent }
        });
        Self {
            ean: row.ean,
            category: row.category,
            brand: row.brand,
            model: row.model,
            description: row.description,
            energy_class: row.energy_class,
            attributes: row.attributes.0,
            list_cents: row.list_cents,
            price_cents: row.price_cents,
            sale,
            queued: row.queued,
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct Filter {
    pub store_id: i64,
    /// Every word must be there, in the brand, model, description or barcode.
    pub search: String,
    pub category: String,
    pub only_on_sale: bool,
    pub only_queued: bool,
    /// When not empty, only these barcodes, in this order.
    pub eans: Vec<String>,
    pub limit: i64,
    pub offset: i64,
}

// A macro because sqlx only takes literals as SQL: a string built at run time does not compile.
macro_rules! filtered {
    ($select:literal, $tail:literal) => {
        concat!(
            "SELECT ",
            $select,
            " FROM shelf_item s
              LEFT JOIN print_queue q ON q.store_id = s.store_id AND q.ean = s.ean
              LEFT JOIN json_each(?4) picked ON picked.value = s.ean
             WHERE s.store_id = ?1
               AND (?2 = '' OR s.category = ?2)
               AND NOT EXISTS (
                     SELECT 1 FROM json_each(?3) word
                      WHERE s.brand || ' ' || s.model || ' ' || s.description || ' ' || s.ean
                            NOT LIKE '%' || word.value || '%' ESCAPE '\\')
               AND (?4 = '[]' OR picked.value IS NOT NULL)
               AND (?5 = 0 OR s.sale_cents < s.prior_cents)
               AND (?6 = 0 OR q.ean IS NOT NULL) ",
            $tail
        )
    };
}

pub async fn list(pool: &SqlitePool, filter: &Filter) -> sqlx::Result<(Vec<ShelfItem>, i64)> {
    let words: Vec<String> = filter
        .search
        .split_whitespace()
        .map(|w| w.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_"))
        .collect();

    let rows: Vec<Row> = sqlx::query_as(filtered!(
        "s.*, q.reason AS queued",
        "ORDER BY picked.key, s.category, s.brand, s.model, s.ean LIMIT ?7 OFFSET ?8"
    ))
    .bind(filter.store_id)
    .bind(&filter.category)
    .bind(Json(&words))
    .bind(Json(&filter.eans))
    .bind(filter.only_on_sale)
    .bind(filter.only_queued)
    .bind(filter.limit)
    .bind(filter.offset)
    .fetch_all(pool)
    .await?;

    let total: i64 = sqlx::query_scalar(filtered!("COUNT(*)", ""))
        .bind(filter.store_id)
        .bind(&filter.category)
        .bind(Json(&words))
        .bind(Json(&filter.eans))
        .bind(filter.only_on_sale)
        .bind(filter.only_queued)
        .fetch_one(pool)
        .await?;
    Ok((rows.into_iter().map(ShelfItem::from).collect(), total))
}
