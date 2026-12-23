//! Finds a value inside a JSON document: `gross_price`, `default_vat.value`, `rows[0].Price`,
//! `ItemPrices[PriceList=2].Price`.

use serde_json::Value;

/// Keys are tried literally before being split, so OData's `odata.nextLink` works as it is.
pub fn lookup<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    if path.is_empty() {
        return Some(value);
    }
    if let Some(found) = value.get(path) {
        return Some(found);
    }
    if let Some(rest) = path.strip_prefix('[') {
        let (selector, rest) = rest.split_once(']')?;
        return lookup(select(value.as_array()?, selector)?, rest.trim_start_matches('.'));
    }
    let end = path.find(['.', '['])?;
    lookup(value.get(&path[..end])?, path[end..].trim_start_matches('.'))
}

fn select<'a>(items: &'a [Value], selector: &str) -> Option<&'a Value> {
    match selector.split_once('=') {
        None => items.get(selector.trim().parse::<usize>().ok()?),
        Some((key, wanted)) => items.iter().find(|item| match item.get(key.trim()) {
            Some(Value::String(s)) => s == wanted.trim(),
            Some(other) => *other.to_string() == *wanted.trim(),
            None => false,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::lookup;
    use serde_json::json;

    #[test]
    fn walks_objects_arrays_and_dotted_keys() {
        let doc = json!({
            "code": "A1",
            "default_vat": { "value": 22 },
            "odata.nextLink": "Items?$skip=20",
            "ItemPrices": [
                { "PriceList": 1, "Price": 100.0 },
                { "PriceList": 2, "Price": 129.9 },
            ],
        });
        assert_eq!(lookup(&doc, "code"), Some(&json!("A1")));
        assert_eq!(lookup(&doc, "default_vat.value"), Some(&json!(22)));
        assert_eq!(lookup(&doc, "odata.nextLink"), Some(&json!("Items?$skip=20")));
        assert_eq!(lookup(&doc, "ItemPrices[PriceList=2].Price"), Some(&json!(129.9)));
        assert_eq!(lookup(&doc, "ItemPrices[0].Price"), Some(&json!(100.0)));
        assert_eq!(lookup(&doc, "ItemPrices[PriceList=9].Price"), None);
        assert_eq!(lookup(&doc, "missing.value"), None);
    }
}
