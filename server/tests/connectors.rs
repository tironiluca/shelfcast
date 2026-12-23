//! Runs the example configurations against servers that answer like each ERP does.

mod common;

use std::sync::{Arc, Mutex};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::{HeaderMap, StatusCode, header},
    response::IntoResponse,
    routing::{get, post},
};
use common::{EAN, OTHER, database};
use serde_json::{Value, json};
use shelfcast::{config::Config, ingest, ingest::Options};

/// Cargo sets this variable to "shelfcast" for every test: a secret without touching the
/// environment, which other tests are reading.
const SECRET_ENV: &str = "CARGO_PKG_NAME";
const SECRET: &str = "shelfcast";

fn example(name: &str) -> toml::Table {
    let file = format!("{}/../examples/{name}.toml", env!("CARGO_MANIFEST_DIR"));
    std::fs::read_to_string(file).unwrap().parse().unwrap()
}

/// The example, pointed at a server on this computer.
async fn example_against(name: &str, erp: Router) -> Config {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, erp).await });

    let mut config = example(name);
    let source = config["erp"]["source"].as_table_mut().unwrap();
    let mut url: url::Url = source["url"].as_str().unwrap().parse().unwrap();
    url.set_scheme("http").unwrap();
    url.set_host(Some("127.0.0.1")).unwrap();
    url.set_port(Some(address.port())).unwrap();
    source.insert("url".into(), url.to_string().into());
    source["auth"].as_table_mut().unwrap().insert("secret_env".into(), SECRET_ENV.into());
    config.try_into().unwrap()
}

fn is_basic(headers: &HeaderMap, user: &str) -> bool {
    let request = reqwest::Client::new()
        .get("http://localhost")
        .basic_auth(user, Some(SECRET))
        .build()
        .unwrap();
    headers.get(header::AUTHORIZATION) == request.headers().get(header::AUTHORIZATION)
}

type Params = Query<std::collections::HashMap<String, String>>;

#[test]
fn every_example_is_valid() {
    let folder = format!("{}/../examples", env!("CARGO_MANIFEST_DIR"));
    let mut count = 0;
    for file in std::fs::read_dir(folder).unwrap() {
        let path = file.unwrap().path();
        let config = Config::load(Some(path.clone())).unwrap_or_else(|e| panic!("{e:#}"));
        assert!(config.erp.is_some(), "{}", path.display());
        count += 1;
    }
    assert_eq!(count, 6);
}

#[tokio::test]
async fn fatture_in_cloud_page_by_page() {
    async fn products(headers: HeaderMap, Query(params): Params) -> axum::response::Response {
        if headers[header::AUTHORIZATION] != format!("Bearer {SECRET}") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert_eq!(params["fieldset"], "detailed", "the query of the URL is kept");
        assert_eq!(params["per_page"], "50");
        let product = |code: &str, name: &str, price: f64| {
            json!({ "id": 1, "code": code, "name": name, "net_price": 1.0, "gross_price": price,
                    "net_cost": 0.5, "category": "TV", "description": null,
                    "default_vat": { "id": 0, "value": 22 } })
        };
        let data = match params["page"].as_str() {
            "1" => vec![product(EAN, "Vista 55", 699.9)],
            "2" => vec![product(OTHER, "Vista 65", 1099.0), product("SERVIZIO", "Consegna", 30.0)],
            page => panic!("page {page} does not exist"),
        };
        Json(json!({ "current_page": 1, "last_page": 2, "per_page": 50, "data": data }))
            .into_response()
    }
    let erp = Router::new().route("/c/COMPANY_ID/products", get(products));
    let config = example_against("fatture-in-cloud", erp).await.erp.unwrap();
    let rows = config.source.unwrap().fetch().await.unwrap();

    let db = database().await;
    let options = Options::new(config.mode);
    let report = ingest::apply_rows(&db.pool, &config.mapping, &rows, options).await.unwrap();
    assert_eq!((report.received, report.created, report.rejected_count), (3, 2, 1));
    let item = db.item(EAN).await;
    assert_eq!((item.model.as_str(), item.price_cents), ("Vista 55", 69_990));
    assert!(item.attributes.is_empty(), "the purchase cost must not get in");
}

#[tokio::test]
async fn sap_business_one_with_session_and_next_link() {
    async fn login(Json(body): Json<Value>) -> impl IntoResponse {
        assert_eq!(body["CompanyDB"], "SBODEMOIT");
        assert_eq!(body["Password"], SECRET);
        ([(header::SET_COOKIE, "B1SESSION=abc; path=/b1s; HttpOnly")], Json(json!({})))
    }
    async fn items(headers: HeaderMap, Query(params): Params) -> axum::response::Response {
        if headers.get(header::COOKIE).is_none_or(|c| c != "B1SESSION=abc") {
            return StatusCode::UNAUTHORIZED.into_response();
        }
        assert_eq!(headers["prefer"], "odata.maxpagesize=500");
        let item = |ean: &str, list: f64, promo: f64| {
            json!({ "ItemCode": "A", "ItemName": "Lavatrice", "BarCode": ean, "ItemPrices": [
                { "PriceList": 1, "Price": list, "Currency": "EUR" },
                { "PriceList": 2, "Price": promo, "Currency": "EUR" },
            ]})
        };
        if params.contains_key("$skip") {
            return Json(json!({ "value": [item(OTHER, 100.0, 0.0)] })).into_response();
        }
        assert!(params["$filter"].contains("SalesItem eq 'tYES'"));
        let link = "Items?$select=ItemCode&$skip=1";
        Json(json!({ "value": [item(EAN, 81.8852, 73.7705)], "odata.nextLink": link }))
            .into_response()
    }
    let erp = Router::new().route("/b1s/v1/Login", post(login)).route("/b1s/v1/Items", get(items));
    let config = example_against("sap-business-one", erp).await.erp.unwrap();
    let rows = config.source.unwrap().fetch().await.unwrap();

    let first = config.mapping.map(&rows[0]).unwrap();
    assert_eq!((first.list_cents, first.sale_cents), (Some(9_990), Some(Some(9_000))));
    let second = config.mapping.map(&rows[1]).unwrap();
    assert_eq!((second.list_cents, second.sale_cents), (Some(12_200), Some(None)));
}

#[tokio::test]
async fn sap_s4hana_with_skip_and_top() {
    async fn prices(
        State(calls): State<Calls>,
        headers: HeaderMap,
        Query(p): Params,
    ) -> Json<Value> {
        assert!(is_basic(&headers, "SHELFCAST"));
        assert_eq!((p["$top"].as_str(), p["$format"].as_str()), ("1000", "json"));
        calls.lock().unwrap().push(p["$skip"].clone());
        // OData v2 sends decimals as text.
        let row = json!({ "ProductStandardID": EAN, "Brand": "Bosch", "ProductGroup": "WM",
                          "ProductName": "Serie 6", "Plant": "MAIN",
                          "RetailPrice": "799.00", "PromotionPrice": "0.00" });
        let count = if p["$skip"] == "0" { 1000 } else { 3 };
        Json(json!({ "d": { "results": vec![row; count] } }))
    }
    type Calls = Arc<Mutex<Vec<String>>>;
    let calls = Calls::default();
    let erp = Router::new()
        .route("/sap/opu/odata/sap/ZSHELFCAST_SRV/ShelfPrices", get(prices))
        .with_state(calls.clone());
    let config = example_against("sap-s4hana", erp).await.erp.unwrap();
    let rows = config.source.unwrap().fetch().await.unwrap();

    assert_eq!(rows.len(), 1003);
    assert_eq!(*calls.lock().unwrap(), ["0", "1000"]);
    let item = config.mapping.map(&rows[0]).unwrap();
    assert_eq!((item.list_cents, item.sale_cents), (Some(79_900), Some(None)));
    assert_eq!(item.store.as_deref(), Some("MAIN"));
}

#[tokio::test]
async fn jd_edwards_orchestration() {
    async fn run(headers: HeaderMap, Json(input): Json<Value>) -> Json<Value> {
        // The AIS server never asks for the credentials: they must be there the first time.
        assert!(is_basic(&headers, "SHELFCAST"));
        assert_eq!(input, json!({ "Branch": "30" }));
        Json(json!({ "jde__status": "SUCCESS", "items": [
            { "Barcode": EAN, "Description": "Forno", "Category": "OVN", "Branch": "        30",
              "UnitPrice": 327.8689, "PromotionPrice": null },
        ]}))
    }
    let erp = Router::new().route("/jderest/v3/orchestrator/ShelfPrices", post(run));
    let config = example_against("jd-edwards", erp).await.erp.unwrap();
    let rows = config.source.unwrap().fetch().await.unwrap();
    let item = config.mapping.map(&rows[0]).unwrap();
    assert_eq!(item.list_cents, Some(40_000));
    assert_eq!(item.store.as_deref(), Some("30"), "JDE pads the branch with spaces");
}

#[tokio::test]
async fn an_error_on_any_page_fails_the_whole_fetch() {
    async fn products(Query(params): Params) -> axum::response::Response {
        if params["page"] == "2" {
            return StatusCode::INTERNAL_SERVER_ERROR.into_response();
        }
        Json(json!({ "last_page": 2, "data": [{ "code": EAN, "gross_price": 1 }] })).into_response()
    }
    let erp = Router::new().route("/c/COMPANY_ID/products", get(products));
    let config = example_against("fatture-in-cloud", erp).await.erp.unwrap();
    let error = config.source.unwrap().fetch().await.unwrap_err();
    assert!(error.to_string().contains("500"), "{error}");
}

#[tokio::test]
async fn credentials_do_not_follow_a_link_to_another_server() {
    async fn items() -> Json<Value> {
        Json(json!({ "value": [], "odata.nextLink": "http://elsewhere.example/Items" }))
    }
    let erp = Router::new()
        .route("/b1s/v1/Login", post(|| async { Json(json!({})) }))
        .route("/b1s/v1/Items", get(items));
    let config = example_against("sap-business-one", erp).await.erp.unwrap();
    let error = config.source.unwrap().fetch().await.unwrap_err();
    assert!(error.to_string().contains("another server"), "{error}");
}

/// Needs a SQL Server on localhost with its password for `sa` in SHELFCAST_TEST_MSSQL_PASSWORD:
/// `cargo test -- --ignored`. CI runs it.
#[tokio::test]
#[ignore = "needs a SQL Server"]
async fn sql_server_with_the_zucchetti_example() {
    let mut config = example("zucchetti-sql-server");
    let source = config["erp"]["source"].as_table_mut().unwrap();
    for (key, value) in [
        ("host", "127.0.0.1"),
        ("database", "tempdb"),
        ("user", "sa"),
        ("secret_env", "SHELFCAST_TEST_MSSQL_PASSWORD"),
    ] {
        source.insert(key.into(), value.into());
    }
    // The types an ERP uses: padded char, decimal(18,5), money, float, and dates.
    let mut setup = config.clone();
    setup["erp"]["source"].as_table_mut().unwrap().insert(
        "query".into(),
        format!(
            "DROP TABLE IF EXISTS dbo.shelfcast_prices;
             CREATE TABLE dbo.shelfcast_prices (
                 ean char(20), category nvarchar(50), brand varchar(50), model nvarchar(50),
                 description nvarchar(max), vat_rate decimal(5,2), list_price decimal(18,5),
                 promo_price money, promo_from date, promo_to datetime);
             INSERT INTO dbo.shelfcast_prices VALUES
                 ('{EAN}', N'Città', 'Bosch', N'Serie 6', NULL, 22, 81.88520, 73.7705,
                  DATEADD(day, -1, GETDATE()), DATEADD(day, 1, GETDATE())),
                 ('{OTHER}', N'TV', 'Lumeo', N'Vista', N'4K', 4, 100, 50,
                  DATEADD(day, -9, GETDATE()), DATEADD(day, -5, GETDATE()));
             SELECT CAST(GETDATE() AS date) AS d, CAST(1.5 AS float) AS f, CAST(1 AS bit) AS b,
                    GETDATE() AS dt, SYSUTCDATETIME() AS dt2, CAST(7 AS bigint) AS n,
                    CAST(GETDATE() AS time) AS t, SYSDATETIMEOFFSET() AS dto, NEWID() AS id,
                    CAST(NULL AS date) AS nothing;"
        )
        .into(),
    );
    let setup: Config = setup.try_into().unwrap();
    let types = &setup.erp.unwrap().source.unwrap().fetch().await.unwrap()[0];
    assert_eq!((&types["f"], &types["b"], &types["n"]), (&json!(1.5), &json!(true), &json!(7)));
    for date in ["d", "dt", "dt2", "t", "dto", "id"] {
        assert!(types[date].is_string(), "{date}: {types}");
    }
    assert!(types["nothing"].is_null());

    let config: Config = config.try_into().unwrap();
    let erp = config.erp.unwrap();
    let rows = erp.source.unwrap().fetch().await.unwrap();
    let find = |ean: &str| {
        rows.iter().map(|r| erp.mapping.map(r).unwrap()).find(|item| item.ean == ean).unwrap()
    };
    let running = find(EAN);
    assert_eq!((running.list_cents, running.sale_cents), (Some(9_990), Some(Some(9_000))));
    assert_eq!(running.category.as_deref(), Some("Città"));
    let ended = find("0036000291452");
    assert_eq!((ended.list_cents, ended.sale_cents), (Some(10_400), Some(None)));
}
