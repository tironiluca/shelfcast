//! An invented shop, to look around without an ERP. Barcodes use the prefix 20, which GS1
//! reserves for use inside a store, so they are nobody's products.

use anyhow::ensure;
use chrono::{Duration, Utc};
use serde_json::json;
use sqlx::SqlitePool;

use crate::{
    config::random_id,
    ingest::{self, Mode, Options},
    mapping::Mapping,
};

type Line = (
    &'static str,
    &'static str,
    &'static str,
    &'static str,
    f64,
    [(&'static str, &'static str); 3],
);

const PRODUCTS: &[Line] = &[
    (
        "Lavatrici",
        "Nordvik",
        "Fjord 9",
        "A",
        649.0,
        [("Capacità", "9 kg"), ("Centrifuga", "1400 giri"), ("Rumorosità", "72 dB")],
    ),
    (
        "Lavatrici",
        "Nordvik",
        "Fjord 7 Slim",
        "B",
        479.0,
        [("Capacità", "7 kg"), ("Profondità", "45 cm"), ("Centrifuga", "1200 giri")],
    ),
    (
        "Lavatrici",
        "Casalba",
        "Brezza 8",
        "A",
        529.0,
        [("Capacità", "8 kg"), ("Vapore", "Sì"), ("Centrifuga", "1400 giri")],
    ),
    (
        "Lavatrici",
        "Ottavia",
        "Onda 10",
        "A",
        799.0,
        [("Capacità", "10 kg"), ("Motore", "Inverter"), ("Dosaggio", "Automatico")],
    ),
    (
        "Frigoriferi",
        "Casalba",
        "Alpe 340",
        "C",
        899.0,
        [("Capacità", "340 L"), ("No Frost", "Totale"), ("Altezza", "186 cm")],
    ),
    (
        "Frigoriferi",
        "Nordvik",
        "Isbre 400",
        "B",
        1249.0,
        [("Capacità", "400 L"), ("No Frost", "Totale"), ("Altezza", "203 cm")],
    ),
    (
        "Frigoriferi",
        "Ottavia",
        "Duo 250",
        "D",
        549.0,
        [("Capacità", "250 L"), ("No Frost", "Freezer"), ("Altezza", "161 cm")],
    ),
    (
        "Televisori",
        "Lumeo",
        "Vista 55",
        "F",
        699.0,
        [("Schermo", "55\" OLED"), ("Risoluzione", "4K"), ("HDMI", "4")],
    ),
    (
        "Televisori",
        "Lumeo",
        "Vista 65",
        "F",
        1099.0,
        [("Schermo", "65\" OLED"), ("Risoluzione", "4K"), ("HDMI", "4")],
    ),
    (
        "Televisori",
        "Zenaro",
        "Piazza 43",
        "E",
        349.0,
        [("Schermo", "43\" LED"), ("Risoluzione", "4K"), ("HDMI", "3")],
    ),
    (
        "Televisori",
        "Zenaro",
        "Piazza 75",
        "G",
        1390.0,
        [("Schermo", "75\" Mini LED"), ("Risoluzione", "4K"), ("HDMI", "4")],
    ),
    (
        "Piccoli elettrodomestici",
        "Ottavia",
        "Moka Pro",
        "",
        129.0,
        [("Pressione", "15 bar"), ("Serbatoio", "1,2 L"), ("Macinacaffè", "No")],
    ),
    (
        "Piccoli elettrodomestici",
        "Casalba",
        "Vento 2000",
        "",
        189.0,
        [("Autonomia", "60 min"), ("Peso", "2,4 kg"), ("Filtro", "HEPA")],
    ),
    (
        "Piccoli elettrodomestici",
        "Nordvik",
        "Damp S",
        "",
        79.0,
        [("Potenza", "2400 W"), ("Vapore", "50 g/min"), ("Serbatoio", "320 ml")],
    ),
];

fn barcode(index: usize) -> String {
    let body = format!("20{:010}", 1000 + index);
    let sum: u32 = body
        .bytes()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    format!("{body}{}", (10 - sum % 10) % 10)
}

pub async fn fill(pool: &SqlitePool) -> anyhow::Result<()> {
    let products: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM product").fetch_one(pool).await?;
    ensure!(products == 0, "the database already has products: the demo needs an empty one");

    sqlx::query("UPDATE store SET name = 'Negozio Centro' WHERE code = 'MAIN'")
        .execute(pool)
        .await?;
    sqlx::query("INSERT INTO store (code, name) VALUES ('NORD', 'Negozio Nord')")
        .execute(pool)
        .await?;

    // The last product arrives already on sale, so there is nothing to compare its price with.
    let (newcomer, known) = PRODUCTS.split_last().unwrap();
    let row = |index: usize, line: &Line| {
        let (category, brand, model, energy_class, price, facts) = line;
        let mut row = json!({
            "ean": barcode(index), "category": category, "brand": brand, "model": model,
            "energy_class": energy_class, "price": price,
        });
        for (name, value) in facts {
            row[*name] = json!(value);
        }
        row
    };
    let labels = PRODUCTS.iter().flat_map(|line| line.5.iter().map(|(name, _)| (*name).to_owned()));
    let mapping = Mapping::default().with_attributes(labels);
    let days_ago =
        |days: i64| Options { now: Utc::now() - Duration::days(days), ..Options::new(Mode::Delta) };

    let all: Vec<_> = known.iter().enumerate().map(|(i, line)| row(i, line)).collect();
    ingest::apply_rows(pool, &mapping, &all, days_ago(90)).await?;
    // Sold for less two weeks before its "sale": not a discount.
    let cheaper = json!({ "ean": barcode(9), "price": 299.0 });
    ingest::apply_rows(pool, &mapping, &[cheaper], days_ago(25)).await?;
    let back = json!({ "ean": barcode(9), "price": 349.0 });
    ingest::apply_rows(pool, &mapping, &[back], days_ago(15)).await?;

    let mut sales: Vec<_> =
        [(0, 549.0), (4, 749.0), (7, 599.0), (8, 899.0), (9, 319.0), (11, 99.0)]
            .iter()
            .map(|(index, sale)| json!({ "ean": barcode(*index), "sale_price": sale }))
            .collect();
    let mut new = row(PRODUCTS.len() - 1, newcomer);
    new["sale_price"] = json!(59.0);
    sales.push(new);
    ingest::apply_rows(pool, &mapping, &sales, days_ago(3)).await?;
    // One store runs its own price.
    let local = json!({ "ean": barcode(1), "store": "NORD", "sale_price": 429.0 });
    ingest::apply_rows(pool, &mapping, &[local], days_ago(1)).await?;

    sqlx::query("DELETE FROM print_queue WHERE queued_at < ?")
        .bind(ingest::timestamp(Utc::now() - Duration::days(30)))
        .execute(pool)
        .await?;
    for (name, category, on_sale, per_page) in
        [("Vetrina", "", true, 1), ("Corsia TV", "Televisori", false, 4)]
    {
        sqlx::query(
            "INSERT INTO display (id, store_id, name, category, only_on_sale, per_page)
             SELECT ?, id, ?, ?, ?, ? FROM store WHERE code = 'MAIN'",
        )
        .bind(random_id()?)
        .bind(name)
        .bind(category)
        .bind(on_sale)
        .bind(per_page)
        .execute(pool)
        .await?;
    }
    Ok(())
}
