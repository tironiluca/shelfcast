//! Reading prices. A wrong price on the shelf is worse than a rejected row, so anything ambiguous
//! is an error and never a guess.
//!
//! Amounts are read in millionths, because ERPs keep net prices with 4 or 5 decimals, and become
//! cents exactly once: after VAT.

use serde::Deserialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Decimal {
    /// Work it out from the text, and refuse what can be read in two ways (`1.299`).
    #[default]
    Auto,
    Comma,
    Point,
}

const MICROS_PER_CENT: i64 = 10_000;

/// Parses `1.299,00`, `1299.00`, `€ 1.299,9`, `1299` into millionths.
pub fn parse_micros(raw: &str, decimal: Decimal) -> Result<i64, String> {
    let text: String = raw
        .trim()
        .trim_start_matches("EUR")
        .trim_end_matches("EUR")
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '€' && *c != '\'')
        .collect();
    let bad = || format!("'{}' is not a price", raw.trim());

    if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit() || c == '.' || c == ',') {
        return Err(bad());
    }
    let separator = match decimal {
        Decimal::Comma => Some(','),
        Decimal::Point => Some('.'),
        Decimal::Auto => guess_separator(&text)
            .map_err(|()| format!("'{}' can be read in two ways: set `decimal`", raw.trim()))?,
    };
    let (whole, fraction) = match separator.and_then(|s| text.rsplit_once(s)) {
        Some((whole, fraction)) => (whole, fraction),
        None => (text.as_str(), ""),
    };
    let whole = join_thousands(whole, separator).ok_or_else(bad)?;
    if !fraction.chars().all(|c| c.is_ascii_digit()) {
        return Err(bad());
    }
    let fraction = fraction.trim_end_matches('0');
    if fraction.len() > 6 {
        return Err(format!("'{}' has too many decimals", raw.trim()));
    }
    let fraction: i64 = format!("{fraction:0<6}").parse().map_err(|_| bad())?;
    let whole: i64 = if whole.is_empty() { 0 } else { whole.parse().map_err(|_| bad())? };
    whole.checked_mul(1_000_000).and_then(|w| w.checked_add(fraction)).ok_or_else(bad)
}

/// A JSON or SQL number. Rounding to a millionth drops the noise of binary floats (99.9 is stored
/// as 99.900000000000006).
pub fn micros_from_f64(value: f64) -> Result<i64, String> {
    let micros = (value * 1_000_000.0).round();
    if !(0.0..9e15).contains(&micros) {
        return Err(format!("'{value}' is not a price"));
    }
    Ok(micros as i64)
}

/// A price that already includes VAT must be a whole number of cents.
pub fn to_cents(micros: i64) -> Result<i64, String> {
    if micros % MICROS_PER_CENT != 0 {
        let price = micros as f64 / 1_000_000.0;
        return Err(format!("{price} has fractions of a cent"));
    }
    Ok(micros / MICROS_PER_CENT)
}

/// Adds VAT to a net price, rounding half up to the cent. `rate` is in millionths of a percent,
/// so 22% is 22_000_000.
pub fn add_vat(net_micros: i64, rate: i64) -> i64 {
    let hundred = 100_000_000_i128;
    let scaled = i128::from(net_micros) * (hundred + i128::from(rate));
    let divisor = hundred * i128::from(MICROS_PER_CENT);
    ((scaled + divisor / 2) / divisor) as i64
}

/// `Ok(None)` means there are only thousands separators, or none at all.
fn guess_separator(text: &str) -> Result<Option<char>, ()> {
    let (dots, commas) = (text.matches('.').count(), text.matches(',').count());
    match (dots, commas) {
        (0, 0) => Ok(None),
        // Both are there: the last one is the decimal separator.
        (d, c) if d > 0 && c > 0 => Ok(text.chars().rev().find(|ch| !ch.is_ascii_digit())),
        // One kind, repeated: 1.299.000
        (d, c) if d > 1 || c > 1 => Ok(None),
        _ => {
            let separator = if dots == 1 { '.' } else { ',' };
            let digits_after = text.rsplit(separator).next().map_or(0, str::len);
            if digits_after == 3 { Err(()) } else { Ok(Some(separator)) }
        }
    }
}

/// Removes thousands separators, checking that they really group by three.
fn join_thousands(whole: &str, decimal: Option<char>) -> Option<String> {
    if whole.chars().all(|c| c.is_ascii_digit()) {
        return Some(whole.to_owned());
    }
    let separator = whole.chars().find(|c| !c.is_ascii_digit())?;
    if Some(separator) == decimal {
        return None;
    }
    let groups: Vec<&str> = whole.split(separator).collect();
    let valid = (1..=3).contains(&groups[0].len())
        && groups[1..].iter().all(|g| g.len() == 3)
        && groups.iter().all(|g| g.chars().all(|c| c.is_ascii_digit()));
    valid.then(|| groups.concat())
}

#[cfg(test)]
mod tests {
    use super::{Decimal::*, *};

    fn cents(raw: &str, decimal: Decimal) -> Result<i64, String> {
        parse_micros(raw, decimal).and_then(to_cents)
    }

    #[test]
    fn reads_italian_and_international_prices() {
        for (text, expected) in [
            ("1.299,00", 129_900),
            ("1,299.00", 129_900),
            ("1299", 129_900),
            ("1299.9", 129_990),
            ("€ 49,90", 4_990),
            ("49,90 EUR", 4_990),
            ("1.299.000", 129_900_000),
            ("0,99", 99),
            (",99", 99),
            ("1299.0000", 129_900),
        ] {
            assert_eq!(cents(text, Auto), Ok(expected), "{text}");
        }
    }

    #[test]
    fn refuses_to_guess() {
        assert!(cents("1.299", Auto).is_err());
        assert_eq!(cents("1.299", Comma), Ok(129_900));
        assert_eq!(cents("1.290", Point), Ok(129));
    }

    #[test]
    fn rejects_what_is_not_a_price() {
        for bad in ["", "-5", "n/a", "12,34,5", "1.29.00", "10,999", "99999999999999999999"] {
            assert!(cents(bad, Comma).is_err(), "{bad}");
        }
    }

    #[test]
    fn reads_floats_without_their_noise() {
        assert_eq!(micros_from_f64(99.9).and_then(to_cents), Ok(9_990));
        assert_eq!(micros_from_f64(0.1 + 0.2).and_then(to_cents), Ok(30));
        assert!(micros_from_f64(-1.0).is_err());
        assert!(micros_from_f64(f64::NAN).is_err());
    }

    #[test]
    fn rounds_once_after_vat() {
        let vat = 22_000_000;
        assert_eq!(add_vat(parse_micros("100", Auto).unwrap(), vat), 12_200);
        // 81.8852 net is 99.90 gross; rounding the net to 81.89 first would give 99.91.
        assert_eq!(add_vat(parse_micros("81.8852", Auto).unwrap(), vat), 9_990);
        assert_eq!(add_vat(parse_micros("0.10", Auto).unwrap(), 25_000_000), 13);
    }
}
