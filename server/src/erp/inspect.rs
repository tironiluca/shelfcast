//! What a source sends, written as the paths a mapping can use. It is how an ERP nobody has
//! connected before gets its configuration.

use std::collections::HashMap;

use serde_json::Value;

use crate::{
    mapping::{Mapping, scalar},
    path,
};

/// Enough rows to find a value for the columns that are often empty.
const ROWS: usize = 200;
/// Of a list inside a row, such as its price lists.
const ITEMS: usize = 10;

#[derive(Debug, PartialEq)]
pub struct Column {
    pub path: String,
    /// The first value that is not empty.
    pub sample: String,
    /// The fields and attributes that read it; empty when it is ignored.
    pub used_for: Vec<String>,
}

/// The columns of the rows, and the paths of the mapping that are in none of them.
pub fn inspect(rows: &[Value], mapping: &Mapping) -> (Vec<Column>, Vec<(String, String)>) {
    let mut columns: Vec<Column> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let mut uses: Vec<(String, String)> = Vec::new();
    for row in rows.iter().take(ROWS) {
        let mut found = Vec::new();
        walk(row, "", &mut found);
        for (path, value) in found {
            // A name with a dot inside, further down, cannot be written as a path.
            if path::lookup(row, &path) != Some(value) {
                continue;
            }
            let sample = scalar(value);
            match index.get(&path) {
                Some(&at) if columns[at].sample.is_empty() => columns[at].sample = sample,
                Some(_) => {}
                None => {
                    index.insert(path.clone(), columns.len());
                    columns.push(Column { path, sample, used_for: Vec::new() });
                }
            }
        }
        for used in mapping.uses(row) {
            if !uses.contains(&used) {
                uses.push(used);
            }
        }
    }
    let mut missing = Vec::new();
    for (path, field) in uses {
        if let Some(&at) = index.get(&path) {
            columns[at].used_for.push(field);
            continue;
        }
        // It can be written in another way than ours, such as by position.
        match rows.iter().find_map(|row| path::lookup(row, &path)) {
            Some(value) => {
                columns.push(Column { path, sample: scalar(value), used_for: vec![field] });
            }
            None => missing.push((path, field)),
        }
    }
    (columns, missing)
}

fn walk<'a>(value: &'a Value, path: &str, found: &mut Vec<(String, &'a Value)>) {
    match value {
        Value::Object(fields) => {
            for (name, value) in fields {
                let dot = if path.is_empty() { "" } else { "." };
                walk(value, &format!("{path}{dot}{name}"), found);
            }
        }
        Value::Array(items) => {
            let key = key_of(items);
            for (position, item) in items.iter().take(ITEMS).enumerate() {
                let selector = match key {
                    Some(key) => format!("{key}={}", scalar(&item[key])),
                    None => position.to_string(),
                };
                let start = found.len();
                let item_path = format!("{path}[{selector}]");
                walk(item, &item_path, found);
                if let Some(key) = key {
                    // Its value is already in the path.
                    let key_path = format!("{item_path}.{key}");
                    let own = found.drain(start..).filter(|(path, _)| *path != key_path);
                    let own: Vec<_> = own.collect();
                    found.extend(own);
                }
            }
        }
        _ => found.push((path.to_owned(), value)),
    }
}

/// The first field that tells the items apart. `ItemPrices[PriceList=2]` stays right when the ERP
/// changes the order; `ItemPrices[1]` does not.
fn key_of(items: &[Value]) -> Option<&str> {
    let first = items.first()?.as_object()?;
    first.keys().map(String::as_str).find(|key| {
        let mut values: Vec<String> =
            items.iter().map(|item| item.get(key).map(scalar).unwrap_or_default()).collect();
        let usable = |value: &String| !value.is_empty() && !value.contains([']', '[', '=']);
        let all_usable = values.iter().all(usable);
        values.sort();
        values.dedup();
        all_usable && values.len() == items.len()
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn shows_every_value_with_the_path_that_reads_it() {
        let rows = [
            json!({ "BarCode": "4006381333931", "Name": null, "Cost": 1.5, "Prices": [
                { "List": 1, "Price": 10 }, { "List": 2, "Price": 8 } ] }),
            json!({ "BarCode": "0036000291452", "Name": "Oven", "Cost": 2, "Prices": [
                { "List": 1, "Price": 20 }, { "List": 2, "Price": 0 } ] }),
        ];
        let mapping: Mapping = toml::from_str(
            "fields = { list_price = 'Prices[List=1].Price', sale_price = 'Prices[1].Price',
                        brand = 'Maker' }
             attributes = { Nome = 'Name' }",
        )
        .unwrap();
        let (columns, missing) = inspect(&rows, &mapping);
        let shown: Vec<_> = columns
            .iter()
            .map(|c| (c.path.as_str(), c.sample.as_str(), c.used_for.join(", ")))
            .collect();
        assert_eq!(
            shown,
            [
                ("BarCode", "4006381333931", "ean".into()),
                ("Name", "Oven", "attribute \"Nome\"".into()),
                ("Cost", "1.5", String::new()),
                ("Prices[List=1].Price", "10", "list_price".into()),
                ("Prices[List=2].Price", "8", String::new()),
                ("Prices[1].Price", "8", "sale_price".into()),
            ]
        );
        assert_eq!(missing, [("Maker".to_owned(), "brand".to_owned())]);
    }

    #[test]
    fn a_list_without_a_key_goes_by_position() {
        let rows = [json!({ "names": ["Oven", "Forno"], "odata.etag": "x" })];
        let (columns, _) = inspect(&rows, &Mapping::default());
        let paths: Vec<_> = columns.iter().map(|c| c.path.as_str()).collect();
        assert_eq!(paths, ["names[0]", "names[1]", "odata.etag"]);
    }
}
