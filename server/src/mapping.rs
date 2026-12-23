//! Turns one row of an ERP, whatever its shape, into an [`Incoming`] product.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    ean,
    ingest::Incoming,
    money::{self, Decimal},
    path,
};

/// The columns Shelfcast understands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Field {
    Ean,
    Store,
    Category,
    Brand,
    Model,
    Description,
    EnergyClass,
    ListPrice,
    SalePrice,
    VatRate,
}

/// Names recognised without configuration, compared without case, spaces or punctuation.
const ALIASES: &[(Field, &[&str])] = &[
    (Field::Ean, &["ean", "ean13", "gtin", "barcode", "codiceabarre", "codbarre"]),
    (Field::Store, &["store", "storecode", "negozio", "puntovendita", "filiale"]),
    (Field::Category, &["category", "categoria", "reparto"]),
    (Field::Brand, &["brand", "marca", "marchio"]),
    (Field::Model, &["model", "modello"]),
    (Field::Description, &["description", "descrizione"]),
    (Field::EnergyClass, &["energyclass", "classeenergetica"]),
    (Field::ListPrice, &["listprice", "price", "prezzo", "prezzolistino", "prezzovendita"]),
    (Field::SalePrice, &["saleprice", "prezzoofferta", "offerta", "prezzopromo", "promo"]),
    (Field::VatRate, &["vatrate", "vat", "iva", "aliquotaiva"]),
];

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Mapping {
    /// Where each field is, when its name is not one of the aliases.
    pub fields: BTreeMap<Field, String>,
    /// Extra facts for the tag: label → path. Nothing else is imported, because an ERP row also
    /// holds things that must not reach a screen, such as the purchase cost.
    pub attributes: Map<String, Value>,
    pub decimal: Decimal,
    pub prices_include_vat: bool,
    /// Used when prices are net and the row has no rate of its own.
    pub default_vat_rate: Option<f64>,
}

impl Default for Mapping {
    fn default() -> Self {
        Self {
            fields: BTreeMap::new(),
            attributes: Map::new(),
            decimal: Decimal::Auto,
            prices_include_vat: true,
            default_vat_rate: None,
        }
    }
}

fn squash(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn aliases(field: Field) -> &'static [&'static str] {
    ALIASES.iter().find(|(f, _)| *f == field).map_or(&[], |(_, names)| names)
}

impl Mapping {
    pub fn with_attributes(mut self, columns: impl IntoIterator<Item = String>) -> Self {
        for column in columns {
            self.attributes.insert(column.clone(), Value::String(column));
        }
        self
    }

    /// Is this column of a table used by the mapping?
    pub fn uses_column(&self, column: &str) -> bool {
        let name = squash(column);
        self.fields.values().any(|path| path == column)
            || self.attributes.values().any(|path| path == column)
            || ALIASES.iter().any(|(field, names)| {
                !self.fields.contains_key(field) && names.contains(&name.as_str())
            })
    }

    /// Is this column another name for a field, given by its main name?
    pub fn is_alias(column: &str, field: &str) -> bool {
        let (column, field) = (squash(column), squash(field));
        ALIASES
            .iter()
            .any(|(_, names)| names.contains(&column.as_str()) && names.contains(&field.as_str()))
    }

    fn get<'a>(&self, row: &'a Value, field: Field) -> Option<&'a Value> {
        if let Some(path) = self.fields.get(&field) {
            return path::lookup(row, path);
        }
        let row = row.as_object()?;
        // In the order of the aliases, not of the columns: `ean` wins over `barcode`.
        aliases(field)
            .iter()
            .find_map(|alias| row.iter().find(|(name, _)| squash(name) == *alias))
            .map(|(_, value)| value)
    }

    fn text(&self, row: &Value, field: Field) -> Option<String> {
        self.get(row, field).map(scalar)
    }

    /// The outer `None` means the ERP does not send this price; the inner one that it is empty or
    /// zero, which is how ERPs say "no price".
    fn price(&self, row: &Value, field: Field) -> Result<Option<Option<i64>>, String> {
        let Some(value) = self.get(row, field) else { return Ok(None) };
        let micros = match value {
            Value::Number(n) => money::micros_from_f64(n.as_f64().unwrap_or(f64::NAN))?,
            other => match scalar(other) {
                text if text.is_empty() => 0,
                text => money::parse_micros(&text, self.decimal)?,
            },
        };
        if micros == 0 {
            return Ok(Some(None));
        }
        let cents = if self.prices_include_vat {
            money::to_cents(micros)?
        } else {
            money::add_vat(micros, self.vat_rate(row)?)
        };
        Ok(Some(Some(cents)))
    }

    fn vat_rate(&self, row: &Value) -> Result<i64, String> {
        match self.get(row, Field::VatRate) {
            Some(Value::Number(n)) => money::micros_from_f64(n.as_f64().unwrap_or(f64::NAN)),
            Some(other) if !scalar(other).is_empty() => {
                money::parse_micros(scalar(other).trim_end_matches('%'), self.decimal)
            }
            _ => match self.default_vat_rate {
                Some(rate) => money::micros_from_f64(rate),
                None => Err("the price is net but there is no VAT rate".into()),
            },
        }
    }

    /// On error, the barcode is still returned when it could be read: a product whose price is
    /// broken today has not left the catalogue.
    pub fn map(&self, row: &Value) -> Result<Incoming, (Option<String>, String)> {
        let raw = self.text(row, Field::Ean).ok_or((None, "there is no barcode column".into()))?;
        let ean = ean::normalize(&raw).map_err(|e| (None, e))?;
        self.map_rest(row, ean.clone()).map_err(|e| (Some(ean), e))
    }

    fn map_rest(&self, row: &Value, ean: String) -> Result<Incoming, String> {
        let list_cents = match self.price(row, Field::ListPrice)? {
            Some(None) => return Err("the price is empty or zero".into()),
            Some(price) => price,
            None => None,
        };
        let sale_cents = self.price(row, Field::SalePrice)?;
        if let (Some(list), Some(Some(sale))) = (list_cents, sale_cents)
            && sale > list
        {
            return Err("the sale price is higher than the list price".into());
        }
        let mut attributes = Map::new();
        for (label, path) in &self.attributes {
            if let Some(value) = path.as_str().and_then(|p| path::lookup(row, p)) {
                attributes.insert(label.clone(), Value::String(scalar(value)));
            }
        }
        Ok(Incoming {
            ean,
            store: self.text(row, Field::Store).filter(|s| !s.is_empty()),
            category: self.text(row, Field::Category),
            brand: self.text(row, Field::Brand),
            model: self.text(row, Field::Model),
            description: self.text(row, Field::Description),
            energy_class: self.text(row, Field::EnergyClass),
            list_cents,
            sale_cents,
            attributes,
            replace_attributes: false,
        })
    }
}

fn scalar(value: &Value) -> String {
    match value {
        Value::Null | Value::Array(_) | Value::Object(_) => String::new(),
        Value::String(s) => s.trim().to_owned(),
        other => other.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const EAN: &str = "4006381333931";

    #[test]
    fn recognises_italian_columns() {
        let row = json!({
            "BARCODE": EAN, "Marca": " Bosch ", "Modello": "WAN28",
            "Prezzo": "1.299,00", "Prezzo offerta": "999,00",
        });
        let item = Mapping::default().map(&row).unwrap();
        assert_eq!(item.brand.as_deref(), Some("Bosch"));
        assert_eq!(item.list_cents, Some(129_900));
        assert_eq!(item.sale_cents, Some(Some(99_900)));
        assert_eq!(item.description, None, "a column that is not there changes nothing");
    }

    #[test]
    fn zero_or_empty_sale_price_means_no_sale() {
        for none in [json!(0), json!(""), json!("0,00"), json!(null)] {
            let row = json!({ "ean": EAN, "price": 10, "sale_price": none });
            assert_eq!(Mapping::default().map(&row).unwrap().sale_cents, Some(None));
        }
    }

    #[test]
    fn never_puts_a_free_product_on_the_shelf() {
        let (ean, error) = Mapping::default().map(&json!({ "ean": EAN, "price": 0 })).unwrap_err();
        assert_eq!(ean.as_deref(), Some(EAN));
        assert!(error.contains("zero"), "{error}");
    }

    #[test]
    fn unknown_columns_stay_out_unless_asked_for() {
        let row = json!({ "ean": EAN, "net_cost": 55.0, "Capacità": "8 kg" });
        assert!(Mapping::default().map(&row).unwrap().attributes.is_empty());

        let mapping = Mapping::default().with_attributes(["Capacità".to_owned()]);
        assert_eq!(mapping.map(&row).unwrap().attributes["Capacità"], "8 kg");
        assert!(!mapping.uses_column("net_cost"));
    }

    #[test]
    fn net_prices_get_the_vat_of_the_row() {
        let mapping = Mapping { prices_include_vat: false, ..Mapping::default() };
        let row = json!({ "ean": EAN, "price": 81.8852, "vat_rate": 22 });
        assert_eq!(mapping.map(&row).unwrap().list_cents, Some(9_990));
        assert!(mapping.map(&json!({ "ean": EAN, "price": 10 })).is_err());
    }
}
