//! The HTTP API. Everything under `/api` needs the admin token, except `/api/public` and
//! `/api/health`; `/api/ingest` also takes the ingest token.

use std::{convert::Infallible, time::Duration};

use axum::{
    Json, Router,
    body::Bytes,
    extract::{DefaultBodyLimit, Path, Query, Request, State},
    http::{HeaderValue, StatusCode, header},
    middleware::{self, Next},
    response::{
        IntoResponse, Response,
        sse::{Event, KeepAlive, Sse},
    },
    routing::{get, post, put},
};
use chrono::Utc;
use futures_util::Stream;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::types::Json as SqlJson;
use subtle::ConstantTimeEq;
use tower_http::{
    compression::CompressionLayer, set_header::SetResponseHeaderLayer, trace::TraceLayer,
};

use crate::{
    app::Shared,
    config::random_id,
    ean,
    erp::{Source, parse_csv},
    ingest::{self, Incoming, Mode, Options, Report, timestamp},
    mapping::Mapping,
    money::Decimal,
    shelf::{self, Filter, ShelfItem},
    ui,
};

const MAX_UPLOAD: usize = 64 * 1024 * 1024;

pub fn router(app: Shared) -> Router {
    let admin = Router::new()
        .route("/session", get(|| async { StatusCode::NO_CONTENT }))
        .route("/stores", get(stores).post(create_store))
        .route("/stores/{id}", put(update_store))
        .route("/categories", get(categories))
        .route("/products", get(products))
        .route("/products/{ean}", put(save_product))
        .route("/products/{ean}/history", get(history))
        .route("/print-queue", post(queue_tags))
        .route("/print-queue/done", post(tags_printed))
        .route("/displays", get(displays).post(create_display))
        .route("/displays/{id}", put(update_display).delete(delete_display))
        .route("/imports", get(imports))
        .route("/imports/csv", post(import_csv).layer(DefaultBodyLimit::max(MAX_UPLOAD)))
        .route("/erp", get(erp_status))
        .route("/erp/sync", post(erp_sync))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_admin));

    let push = Router::new()
        .route("/ingest", post(push).layer(DefaultBodyLimit::max(MAX_UPLOAD)))
        .route_layer(middleware::from_fn_with_state(app.clone(), require_ingest));

    let public = Router::new()
        .route("/health", get(health))
        .route("/public/displays/{id}/events", get(display_events));

    let policy = "default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:; \
                  frame-ancestors 'none'; base-uri 'self'";
    Router::new()
        .nest("/api", admin.merge(push).merge(public).fallback(|| async { Error::NotFound }))
        .fallback(ui::serve)
        .layer(CompressionLayer::new()) // Leaves event streams alone.
        .layer(SetResponseHeaderLayer::overriding(
            header::CONTENT_SECURITY_POLICY,
            HeaderValue::from_static(policy),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::X_CONTENT_TYPE_OPTIONS,
            HeaderValue::from_static("nosniff"),
        ))
        .layer(SetResponseHeaderLayer::overriding(
            header::REFERRER_POLICY,
            HeaderValue::from_static("no-referrer"),
        ))
        .layer(TraceLayer::new_for_http())
        .with_state(app)
}

// ---------------------------------------------------------------------------------------------
// Errors and access

#[derive(Debug)]
pub enum Error {
    Unauthorized,
    NotFound,
    /// Something the user can fix: the message is for them.
    Invalid(String),
    Internal(anyhow::Error),
}

type Result<T, E = Error> = std::result::Result<T, E>;

impl IntoResponse for Error {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "the token is not valid".into()),
            Self::NotFound => (StatusCode::NOT_FOUND, "not found".into()),
            Self::Invalid(message) => (StatusCode::UNPROCESSABLE_ENTITY, message),
            Self::Internal(error) => {
                tracing::error!("{error:#}");
                (StatusCode::INTERNAL_SERVER_ERROR, "something went wrong: see the log".into())
            }
        };
        (status, Json(json!({ "error": message }))).into_response()
    }
}

impl From<sqlx::Error> for Error {
    fn from(error: sqlx::Error) -> Self {
        match &error {
            sqlx::Error::RowNotFound => Self::NotFound,
            sqlx::Error::Database(e) if e.is_unique_violation() => {
                Self::Invalid("it is already there".into())
            }
            sqlx::Error::Database(e) if e.is_check_violation() => {
                Self::Invalid("a value is out of range".into())
            }
            sqlx::Error::Database(e) if e.is_foreign_key_violation() => Self::NotFound,
            _ => Self::Internal(error.into()),
        }
    }
}

impl From<anyhow::Error> for Error {
    fn from(error: anyhow::Error) -> Self {
        Self::Internal(error)
    }
}

fn has_token(request: &Request, expected: &str) -> bool {
    request
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .is_some_and(|token| token.as_bytes().ct_eq(expected.as_bytes()).into())
}

async fn require_admin(
    State(app): State<Shared>,
    request: Request,
    next: Next,
) -> Result<Response> {
    if !has_token(&request, &app.admin_token) {
        return Err(Error::Unauthorized);
    }
    Ok(next.run(request).await)
}

async fn require_ingest(
    State(app): State<Shared>,
    request: Request,
    next: Next,
) -> Result<Response> {
    let allowed = has_token(&request, &app.admin_token)
        || app.ingest_token.as_ref().is_some_and(|token| has_token(&request, token));
    if !allowed {
        return Err(Error::Unauthorized);
    }
    Ok(next.run(request).await)
}

async fn health(State(app): State<Shared>) -> Result<&'static str> {
    sqlx::query("SELECT 1").execute(&app.pool).await?;
    Ok("ok")
}

// ---------------------------------------------------------------------------------------------
// Stores and categories

#[derive(Serialize, sqlx::FromRow)]
struct Store {
    id: i64,
    code: String,
    name: String,
    locale: String,
}

#[derive(Deserialize)]
struct StoreInput {
    code: String,
    name: String,
    locale: String,
}

impl StoreInput {
    fn check(&self) -> Result<()> {
        if self.code.trim().is_empty() || self.name.trim().is_empty() {
            return Err(Error::Invalid("a store needs a code and a name".into()));
        }
        if !["it-IT", "en-GB"].contains(&self.locale.as_str()) {
            return Err(Error::Invalid("the language must be it-IT or en-GB".into()));
        }
        Ok(())
    }
}

async fn stores(State(app): State<Shared>) -> Result<Json<Vec<Store>>> {
    let stores = sqlx::query_as("SELECT id, code, name, locale FROM store ORDER BY name")
        .fetch_all(&app.pool)
        .await?;
    Ok(Json(stores))
}

async fn create_store(
    State(app): State<Shared>,
    Json(input): Json<StoreInput>,
) -> Result<Json<Store>> {
    input.check()?;
    let store = sqlx::query_as(
        "INSERT INTO store (code, name, locale) VALUES (?, ?, ?) RETURNING id, code, name, locale",
    )
    .bind(input.code.trim())
    .bind(input.name.trim())
    .bind(input.locale)
    .fetch_one(&app.pool)
    .await?;
    Ok(Json(store))
}

async fn update_store(
    State(app): State<Shared>,
    Path(id): Path<i64>,
    Json(input): Json<StoreInput>,
) -> Result<Json<Store>> {
    input.check()?;
    let store = sqlx::query_as(
        "UPDATE store SET code = ?, name = ?, locale = ? WHERE id = ?
         RETURNING id, code, name, locale",
    )
    .bind(input.code.trim())
    .bind(input.name.trim())
    .bind(input.locale)
    .bind(id)
    .fetch_one(&app.pool)
    .await?;
    app.notify();
    Ok(Json(store))
}

#[derive(Deserialize)]
struct StoreQuery {
    store: i64,
}

#[derive(Serialize, sqlx::FromRow)]
struct Category {
    name: String,
    products: i64,
}

async fn categories(
    State(app): State<Shared>,
    Query(query): Query<StoreQuery>,
) -> Result<Json<Vec<Category>>> {
    let categories = sqlx::query_as(
        "SELECT p.category AS name, COUNT(*) AS products
           FROM offer o JOIN product p ON p.ean = o.ean
          WHERE o.store_id = ? AND o.active = 1 AND p.category <> ''
          GROUP BY p.category ORDER BY p.category",
    )
    .bind(query.store)
    .fetch_all(&app.pool)
    .await?;
    Ok(Json(categories))
}

// ---------------------------------------------------------------------------------------------
// Products

#[derive(Deserialize)]
struct ProductQuery {
    store: i64,
    #[serde(default)]
    q: String,
    #[serde(default)]
    category: String,
    #[serde(default)]
    on_sale: bool,
    #[serde(default)]
    queued: bool,
    #[serde(default = "default_limit")]
    limit: i64,
    #[serde(default)]
    offset: i64,
}

fn default_limit() -> i64 {
    50
}

#[derive(Serialize)]
struct Page<T> {
    items: Vec<T>,
    total: i64,
}

async fn products(
    State(app): State<Shared>,
    Query(query): Query<ProductQuery>,
) -> Result<Json<Page<ShelfItem>>> {
    let filter = Filter {
        store_id: query.store,
        search: query.q,
        category: query.category,
        only_on_sale: query.on_sale,
        only_queued: query.queued,
        eans: Vec::new(),
        limit: query.limit.clamp(1, 1000),
        offset: query.offset.max(0),
    };
    let (items, total) = shelf::list(&app.pool, &filter).await?;
    Ok(Json(Page { items, total }))
}

#[derive(Deserialize)]
struct ProductInput {
    /// The code of the store; without it the price is for all of them.
    store: Option<String>,
    category: String,
    brand: String,
    model: String,
    description: String,
    energy_class: String,
    attributes: Map<String, Value>,
    list_cents: i64,
    sale_cents: Option<i64>,
}

async fn save_product(
    State(app): State<Shared>,
    Path(ean): Path<String>,
    Json(input): Json<ProductInput>,
) -> Result<Json<Report>> {
    let ean = ean::normalize(&ean).map_err(|problem| Error::Invalid(problem.to_string()))?;
    if input.list_cents <= 0 || input.sale_cents.is_some_and(|sale| sale <= 0) {
        return Err(Error::Invalid("a price must be higher than zero".into()));
    }
    if input.sale_cents.is_some_and(|sale| sale >= input.list_cents) {
        return Err(Error::Invalid("the sale price must be lower than the list price".into()));
    }
    if !input.attributes.values().all(Value::is_string) {
        return Err(Error::Invalid("attributes must be text".into()));
    }
    let item = Incoming {
        ean,
        store: input.store,
        category: Some(input.category.trim().to_owned()),
        brand: Some(input.brand.trim().to_owned()),
        model: Some(input.model.trim().to_owned()),
        description: Some(input.description.trim().to_owned()),
        energy_class: Some(input.energy_class.trim().to_owned()),
        list_cents: Some(input.list_cents),
        sale_cents: Some(input.sale_cents),
        attributes: input.attributes,
        replace_attributes: true,
    };
    let report = ingest::apply(&app.pool, vec![Ok(item)], Options::new(Mode::Delta)).await?;
    if let Some(rejected) = report.rejected.first() {
        return Err(Error::Invalid(rejected.reason.clone()));
    }
    app.notify();
    Ok(Json(report))
}

#[derive(Serialize, sqlx::FromRow)]
struct PricePeriod {
    list_cents: i64,
    sale_cents: Option<i64>,
    valid_from: String,
    valid_to: Option<String>,
}

async fn history(
    State(app): State<Shared>,
    Path(ean): Path<String>,
    Query(query): Query<StoreQuery>,
) -> Result<Json<Vec<PricePeriod>>> {
    let periods = sqlx::query_as(
        "SELECT list_cents, sale_cents, valid_from, valid_to
           FROM price_period WHERE store_id = ? AND ean = ?
          ORDER BY valid_from DESC LIMIT 100",
    )
    .bind(query.store)
    .bind(ean)
    .fetch_all(&app.pool)
    .await?;
    Ok(Json(periods))
}

// ---------------------------------------------------------------------------------------------
// Tags to print

#[derive(Deserialize)]
struct QueueInput {
    store: i64,
    eans: Vec<String>,
}

async fn queue_tags(
    State(app): State<Shared>,
    Json(input): Json<QueueInput>,
) -> Result<StatusCode> {
    let now = timestamp(Utc::now());
    let mut tx = app.pool.begin_with("BEGIN IMMEDIATE").await?;
    for ean in &input.eans {
        ingest::queue_tag(&mut tx, input.store, ean, "manual", &now).await?;
    }
    tx.commit().await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PrintedInput {
    store: i64,
    tags: Vec<PrintedTag>,
}

#[derive(Deserialize)]
struct PrintedTag {
    ean: String,
    /// The price that went on paper.
    price_cents: i64,
}

/// A price that changed between the print and this call keeps its tag in the queue.
async fn tags_printed(
    State(app): State<Shared>,
    Json(input): Json<PrintedInput>,
) -> Result<Json<Value>> {
    let mut done = 0;
    let mut tx = app.pool.begin_with("BEGIN IMMEDIATE").await?;
    for tag in &input.tags {
        done += sqlx::query(
            "DELETE FROM print_queue
              WHERE store_id = ?1 AND ean = ?2
                AND ?3 = (SELECT COALESCE(sale_cents, list_cents) FROM offer
                           WHERE store_id = ?1 AND ean = ?2)",
        )
        .bind(input.store)
        .bind(&tag.ean)
        .bind(tag.price_cents)
        .execute(&mut *tx)
        .await?
        .rows_affected();
    }
    tx.commit().await?;
    Ok(Json(json!({ "done": done, "changed": input.tags.len() as u64 - done })))
}

// ---------------------------------------------------------------------------------------------
// Displays

#[derive(Serialize, Deserialize, sqlx::FromRow)]
struct Display {
    #[serde(default)]
    id: String,
    store_id: i64,
    name: String,
    category: String,
    only_on_sale: bool,
    picked: SqlJson<Vec<String>>,
    per_page: i64,
    rotate_seconds: i64,
}

#[derive(Serialize)]
struct DisplayStatus {
    #[serde(flatten)]
    display: Display,
    connected: usize,
}

async fn displays(
    State(app): State<Shared>,
    Query(query): Query<StoreQuery>,
) -> Result<Json<Vec<DisplayStatus>>> {
    let displays: Vec<Display> =
        sqlx::query_as("SELECT * FROM display WHERE store_id = ? ORDER BY name")
            .bind(query.store)
            .fetch_all(&app.pool)
            .await?;
    let with_status =
        |display: Display| DisplayStatus { connected: app.connected_screens(&display.id), display };
    Ok(Json(displays.into_iter().map(with_status).collect()))
}

async fn create_display(
    State(app): State<Shared>,
    Json(mut display): Json<Display>,
) -> Result<Json<Display>> {
    display.id = random_id()?;
    store_display(&app, display).await
}

async fn update_display(
    State(app): State<Shared>,
    Path(id): Path<String>,
    Json(mut display): Json<Display>,
) -> Result<Json<Display>> {
    sqlx::query("SELECT 1 FROM display WHERE id = ?").bind(&id).fetch_one(&app.pool).await?;
    display.id = id;
    store_display(&app, display).await
}

async fn store_display(app: &Shared, display: Display) -> Result<Json<Display>> {
    if display.name.trim().is_empty() {
        return Err(Error::Invalid("a display needs a name".into()));
    }
    let saved = sqlx::query_as(
        "INSERT INTO display
             (id, store_id, name, category, only_on_sale, picked, per_page, rotate_seconds)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO UPDATE SET
             store_id = excluded.store_id, name = excluded.name, category = excluded.category,
             only_on_sale = excluded.only_on_sale, picked = excluded.picked,
             per_page = excluded.per_page, rotate_seconds = excluded.rotate_seconds
         RETURNING *",
    )
    .bind(display.id)
    .bind(display.store_id)
    .bind(display.name.trim())
    .bind(display.category)
    .bind(display.only_on_sale)
    .bind(display.picked)
    .bind(display.per_page)
    .bind(display.rotate_seconds)
    .fetch_one(&app.pool)
    .await?;
    app.notify();
    Ok(Json(saved))
}

async fn delete_display(State(app): State<Shared>, Path(id): Path<String>) -> Result<StatusCode> {
    sqlx::query("DELETE FROM display WHERE id = ?").bind(id).execute(&app.pool).await?;
    app.notify();
    Ok(StatusCode::NO_CONTENT)
}

const MAX_ON_SCREEN: i64 = 200;
/// Catches changes made by another process, such as `shelfcast import`.
const RECHECK: Duration = Duration::from_secs(60);

/// What a screen shows, as JSON; `None` once the display has been deleted.
async fn screen_content(app: &Shared, id: &str) -> Result<Option<String>> {
    let display: Option<Display> = sqlx::query_as("SELECT * FROM display WHERE id = ?")
        .bind(id)
        .fetch_optional(&app.pool)
        .await?;
    let Some(display) = display else { return Ok(None) };
    let (store, locale): (String, String) =
        sqlx::query_as("SELECT name, locale FROM store WHERE id = ?")
            .bind(display.store_id)
            .fetch_one(&app.pool)
            .await?;
    let picked = display.picked.0;
    let filter = Filter {
        store_id: display.store_id,
        // Hand-picked products replace the filters.
        category: if picked.is_empty() { display.category } else { String::new() },
        only_on_sale: picked.is_empty() && display.only_on_sale,
        eans: picked,
        limit: MAX_ON_SCREEN,
        ..Filter::default()
    };
    let (items, _) = shelf::list(&app.pool, &filter).await?;
    let content = json!({
        "name": display.name,
        "store": store,
        "locale": locale,
        "per_page": display.per_page,
        "rotate_seconds": display.rotate_seconds,
        "items": items,
    });
    Ok(Some(content.to_string()))
}

/// The live feed of a screen: its content now, and again whenever it changes.
async fn display_events(
    State(app): State<Shared>,
    Path(id): Path<String>,
) -> Result<Sse<impl Stream<Item = Result<Event, Infallible>>>> {
    // Subscribed before the first read, so a change in between is not lost.
    let mut changes = app.changes();
    let mut content = screen_content(&app, &id).await?.ok_or(Error::NotFound)?;

    let stream = async_stream::stream! {
        let _connected = app.connect_screen(&id);
        yield Ok(Event::default().event("content").data(&content));
        loop {
            tokio::select! {
                () = app.shutdown.cancelled() => break,
                // A receiver that fell behind only needs to look again, as for any change.
                _ = changes.recv() => {}
                () = tokio::time::sleep(RECHECK) => {}
            }
            match screen_content(&app, &id).await {
                Ok(Some(new)) if new != content => {
                    content = new;
                    yield Ok(Event::default().event("content").data(&content));
                }
                Ok(Some(_)) => {}
                Ok(None) => {
                    yield Ok(Event::default().event("deleted").data(""));
                    break;
                }
                Err(error) => tracing::error!("display {id}: {error:?}"),
            }
        }
    };
    // A named event and not a comment: the page must hear it, to notice a dead connection.
    let ping = KeepAlive::new()
        .interval(Duration::from_secs(15))
        .event(Event::default().event("ping").data(""));
    Ok(Sse::new(stream).keep_alive(ping))
}

// ---------------------------------------------------------------------------------------------
// Imports

#[derive(Serialize, sqlx::FromRow)]
struct ImportRun {
    id: i64,
    source: String,
    started_at: String,
    status: String,
    message: String,
    report: SqlJson<Value>,
}

async fn imports(State(app): State<Shared>) -> Result<Json<Vec<ImportRun>>> {
    let runs = sqlx::query_as("SELECT * FROM import_run ORDER BY id DESC LIMIT 50")
        .fetch_all(&app.pool)
        .await?;
    Ok(Json(runs))
}

#[derive(Deserialize)]
struct CsvQuery {
    /// The category of every row, for exports that have one file per category.
    #[serde(default)]
    category: String,
    #[serde(default)]
    store: String,
    #[serde(default)]
    mode: Mode,
    #[serde(default)]
    decimal: Decimal,
    /// Columns to keep as attributes, as a JSON array.
    #[serde(default)]
    attributes: String,
    #[serde(default)]
    dry_run: bool,
}

async fn import_csv(
    State(app): State<Shared>,
    Query(query): Query<CsvQuery>,
    body: Bytes,
) -> Result<Json<Value>> {
    let columns: Vec<String> = match query.attributes.as_str() {
        "" => Vec::new(),
        json => serde_json::from_str(json)
            .map_err(|_| Error::Invalid("attributes must be a list of columns".into()))?,
    };
    let mapping = Mapping { decimal: query.decimal, ..Mapping::default() }.with_attributes(columns);
    let (header, mut rows) =
        parse_csv(&body, None).map_err(|error| Error::Invalid(format!("{error:#}")))?;
    fill_missing(&mut rows, "category", &query.category);
    fill_missing(&mut rows, "store", &query.store);

    let started = Utc::now();
    let options = Options { dry_run: query.dry_run, ..Options::new(query.mode) };
    let outcome = ingest::apply_rows(&app.pool, &mapping, &rows, options).await;
    if !query.dry_run {
        app.finish_run("csv", started, &outcome).await;
    }
    let report = outcome.map_err(|error| Error::Invalid(format!("{error:#}")))?;
    let ignored: Vec<&String> = header.iter().filter(|c| !mapping.uses_column(c)).collect();
    Ok(Json(json!({ "report": report, "ignored_columns": ignored })))
}

/// Gives every row a value that the file does not have.
pub fn fill_missing(rows: &mut [Value], column: &str, value: &str) {
    if value.is_empty() {
        return;
    }
    for row in rows.iter_mut().filter_map(Value::as_object_mut) {
        if !row.keys().any(|name| Mapping::is_alias(name, column)) {
            row.insert(column.to_owned(), Value::from(value));
        }
    }
}

#[derive(Deserialize)]
struct PushInput {
    #[serde(default)]
    mode: Mode,
    items: Vec<Value>,
}

/// For an ERP, or a middleware such as SAP Integration Suite, that sends its changes.
async fn push(State(app): State<Shared>, Json(input): Json<PushInput>) -> Result<Json<Report>> {
    let mapping = app.erp.as_ref().map(|erp| erp.mapping.clone()).unwrap_or_default();
    let started = Utc::now();
    let outcome =
        ingest::apply_rows(&app.pool, &mapping, &input.items, Options::new(input.mode)).await;
    app.finish_run("push", started, &outcome).await;
    outcome.map(Json).map_err(|error| Error::Invalid(format!("{error:#}")))
}

async fn erp_status(State(app): State<Shared>) -> Json<Value> {
    let erp = app.erp.as_ref();
    let kind = erp.and_then(|erp| erp.source.as_ref()).map(Source::kind);
    Json(json!({ "kind": kind, "every_seconds": erp.map(|erp| erp.every_seconds) }))
}

async fn erp_sync(State(app): State<Shared>) -> Result<Json<Report>> {
    match app.sync_erp(false).await {
        None => Err(Error::Invalid("no ERP is configured".into())),
        Some(Ok(report)) => Ok(Json(report)),
        Some(Err(error)) => Err(Error::Invalid(format!("{error:#}"))),
    }
}
