//! The HTTP API from the outside: access, a price reaching a screen, and the print queue.

mod common;

use std::time::Duration;

use axum::{
    Router,
    body::Body,
    http::{Method, Request, StatusCode, header},
    response::Response,
};
use common::{EAN, OTHER, TestDb, database};
use futures_util::StreamExt;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use shelfcast::{api, app::App, config::Config};
use tower::ServiceExt;

struct Api {
    router: Router,
    db: TestDb,
}

async fn start() -> Api {
    start_with("").await
}

async fn start_with(config: &str) -> Api {
    let config: Config = toml::from_str(config).unwrap();
    let db = database().await;
    let app = App::new(db.pool.clone(), config.erp, "admin".into(), Some("erp".into()));
    Api { router: api::router(app), db }
}

impl Api {
    async fn send(&self, token: &str, method: Method, path: &str, body: Body) -> Response {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        self.router.clone().oneshot(request).await.unwrap()
    }

    async fn call(&self, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
        let response = self.send("admin", method, path, body.to_string().into()).await;
        let status = response.status();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        (status, serde_json::from_slice(&bytes).unwrap_or(Value::Null))
    }

    async fn display(&self, change: Value) -> String {
        let mut display = json!({ "store_id": 1, "name": "Window", "category": "",
            "only_on_sale": false, "picked": [], "per_page": 4, "rotate_seconds": 10 });
        display.as_object_mut().unwrap().extend(change.as_object().unwrap().clone());
        let (status, saved) = self.call(Method::POST, "/api/displays", display).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        saved["id"].as_str().unwrap().to_owned()
    }
}

/// The next event of a screen, as (name, data).
async fn next_event(feed: &mut (impl StreamExt<Item = String> + Unpin)) -> (String, Value) {
    let text = tokio::time::timeout(Duration::from_secs(5), feed.next()).await.unwrap().unwrap();
    let field = |name: &str| {
        text.lines().find_map(|l| l.strip_prefix(name)).unwrap_or_default().trim().to_owned()
    };
    (field("event:"), serde_json::from_str(&field("data:")).unwrap_or(Value::Null))
}

fn feed(response: Response) -> impl StreamExt<Item = String> + Unpin {
    assert_eq!(response.status(), StatusCode::OK);
    response
        .into_body()
        .into_data_stream()
        .map(|chunk| String::from_utf8(chunk.unwrap().to_vec()).unwrap())
}

#[tokio::test]
async fn needs_the_right_token() {
    let api = start().await;
    let get = |token: &'static str, path: &'static str| {
        let api = &api;
        async move { api.send(token, Method::GET, path, Body::empty()).await.status() }
    };
    assert_eq!(get("admin", "/api/stores").await, StatusCode::OK);
    assert_eq!(get("wrong", "/api/stores").await, StatusCode::UNAUTHORIZED);
    assert_eq!(get("erp", "/api/stores").await, StatusCode::UNAUTHORIZED);
    assert_eq!(get("", "/api/health").await, StatusCode::OK);
    assert_eq!(get("admin", "/api/nothing").await, StatusCode::NOT_FOUND);

    let items = || Body::from(json!({ "items": [{ "ean": EAN, "price": 10 }] }).to_string());
    let push = |token| api.send(token, Method::POST, "/api/ingest", items());
    assert_eq!(push("wrong").await.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(push("erp").await.status(), StatusCode::OK);
    assert_eq!(api.db.item(EAN).await.price_cents, 1_000);
}

#[tokio::test]
async fn a_price_pushed_by_the_erp_reaches_the_screen() {
    let api = start().await;
    let id = api.display(json!({ "category": "TV" })).await;
    let url = format!("/api/public/displays/{id}/events");
    let mut screen = feed(api.send("", Method::GET, &url, Body::empty()).await);
    let (event, content) = next_event(&mut screen).await;
    assert_eq!((event.as_str(), content["items"].as_array().unwrap().len()), ("content", 0));

    let (_, displays) = api.call(Method::GET, "/api/displays?store=1", Value::Null).await;
    assert_eq!(displays[0]["connected"], 1);

    let push = json!({ "items": [
        { "ean": EAN, "category": "TV", "brand": "Lumeo", "price": 699.9 },
        { "ean": OTHER, "category": "Ovens", "price": 300 },
    ]});
    api.call(Method::POST, "/api/ingest", push).await;
    let (_, content) = next_event(&mut screen).await;
    assert_eq!(content["items"].as_array().unwrap().len(), 1, "only its category");
    assert_eq!(content["items"][0]["price_cents"], 69_990);

    // Something changed, but not here: the next thing this screen hears is its own deletion.
    let push = json!({ "items": [{ "ean": OTHER, "price": 250 }] });
    api.call(Method::POST, "/api/ingest", push).await;
    api.call(Method::DELETE, &format!("/api/displays/{id}"), Value::Null).await;
    assert_eq!(next_event(&mut screen).await.0, "deleted");
    assert!(screen.next().await.is_none());

    let again = api.send("", Method::GET, &url, Body::empty()).await;
    assert_eq!(again.status(), StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn an_erp_that_only_pushes_can_use_its_own_names_and_net_prices() {
    let api = start_with(
        "[erp.mapping]
         prices_include_vat = false
         default_vat_rate = 22.0
         fields = { ean = 'ProductStandardID', list_price = 'NetPrice' }",
    )
    .await;
    let push = json!({ "items": [{ "ProductStandardID": EAN, "NetPrice": 100 }] });
    let (status, report) = api.call(Method::POST, "/api/ingest", push).await;
    assert_eq!((status, &report["price_changes"]), (StatusCode::OK, &json!(1)), "{report}");
    assert_eq!(api.db.item(EAN).await.price_cents, 12_200);

    // There is nothing to read, and asking for it says so.
    let (_, erp) = api.call(Method::GET, "/api/erp", Value::Null).await;
    assert_eq!(erp["kind"], Value::Null);
    let (status, _) = api.call(Method::POST, "/api/erp/sync", Value::Null).await;
    assert_ne!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_screen_can_show_hand_picked_products_in_order() {
    let api = start().await;
    api.db
        .apply(0, &[json!({ "ean": EAN, "price": 1 }), json!({ "ean": OTHER, "price": 2 })])
        .await;
    let id = api.display(json!({ "picked": [EAN, OTHER], "only_on_sale": true })).await;
    let url = format!("/api/public/displays/{id}/events");
    let mut screen = feed(api.send("", Method::GET, &url, Body::empty()).await);
    let (_, content) = next_event(&mut screen).await;
    let shown: Vec<_> = content["items"].as_array().unwrap().iter().map(|i| &i["ean"]).collect();
    assert_eq!(shown, [EAN, OTHER]);
}

#[tokio::test]
async fn a_tag_printed_with_an_old_price_stays_in_the_queue() {
    let api = start().await;
    api.db
        .apply(0, &[json!({ "ean": EAN, "price": 10 }), json!({ "ean": OTHER, "price": 20 })])
        .await;
    let printed = json!({ "store": 1, "tags": [
        { "ean": EAN, "price_cents": 1_000 },
        { "ean": OTHER, "price_cents": 1_500 },
    ]});
    let (_, result) = api.call(Method::POST, "/api/print-queue/done", printed).await;
    assert_eq!(result, json!({ "done": 1, "changed": 1 }));
    let (_, queue) = api.call(Method::GET, "/api/products?store=1&queued=true", Value::Null).await;
    assert_eq!((&queue["total"], &queue["items"][0]["ean"]), (&json!(1), &json!(OTHER)));
}

#[tokio::test]
async fn edits_by_hand_are_checked() {
    let api = start().await;
    let product = |list: i64, sale: Value| {
        json!({ "category": "", "brand": "B", "model": "M", "description": "", "energy_class": "A",
                "attributes": { "Colour": "White" }, "list_cents": list, "sale_cents": sale })
    };
    let url = format!("/api/products/{EAN}");
    for (list, sale) in [(0, json!(null)), (100, json!(100)), (100, json!(-1))] {
        let (status, _) = api.call(Method::PUT, &url, product(list, sale)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    }
    let (status, _) = api.call(Method::PUT, &url, product(100, json!(null))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(api.db.item(EAN).await.attributes["Colour"], "White");
}

#[tokio::test]
async fn search_takes_words_in_any_order_and_no_wildcards() {
    let api = start().await;
    let rows = [
        json!({ "ean": EAN, "brand": "Nordvik", "model": "Fjord 9", "price": 1 }),
        json!({ "ean": OTHER, "brand": "Casalba", "model": "100% Eco", "price": 1 }),
    ];
    api.db.apply(0, &rows).await;
    for (search, expected) in
        [("fjord%20nord", 1), ("fjord%20casalba", 0), ("%25", 1), ("_", 0), ("400638", 1), ("", 2)]
    {
        let url = format!("/api/products?store=1&q={search}");
        let (_, page) = api.call(Method::GET, &url, Value::Null).await;
        assert_eq!(page["total"], expected, "{search}");
    }
}

#[tokio::test]
async fn csv_preview_lists_the_columns_it_would_ignore() {
    let api = start().await;
    let csv = "BARCODE;Marca;Capacità;Costo;Prezzo\n4006381333931;Bosch;8 kg;90;129,90\n";
    let import = |options: &'static str| {
        let url = format!("/api/imports/csv?category=Lavatrici{options}");
        let api = &api;
        async move {
            let response = api.send("admin", Method::POST, &url, csv.into()).await;
            let body = response.into_body().collect().await.unwrap().to_bytes();
            serde_json::from_slice::<Value>(&body).unwrap()
        }
    };
    let preview = import("&dry_run=true").await;
    assert_eq!(preview["ignored_columns"], json!(["Capacità", "Costo"]));
    assert!(api.db.items().await.is_empty());

    let done = import("&attributes=%5B%22Capacit%C3%A0%22%5D").await;
    assert_eq!(done["ignored_columns"], json!(["Costo"]));
    let item = api.db.item(EAN).await;
    assert_eq!((item.category.as_str(), item.price_cents), ("Lavatrici", 12_990));
    assert_eq!(item.attributes["Capacità"], "8 kg");
}

#[tokio::test]
async fn pages_carry_a_content_policy() {
    let api = start().await;
    let response = api.send("", Method::GET, "/displays", Body::empty()).await;
    let policy = response.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap();
    assert!(policy.contains("default-src 'self'") && !policy.contains("unsafe-eval"));
}
