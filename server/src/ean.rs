//! Barcodes: EAN-8, UPC-A, EAN-13 and GTIN-14.

/// Returns the canonical form of a barcode, or why it is not one.
///
/// UPC-A gets its leading zero back, so the same product scanned or exported as 12 or 13 digits
/// is one row.
pub fn normalize(raw: &str) -> Result<String, String> {
    let digits = raw.trim();
    if digits.is_empty() {
        return Err("the barcode is empty".into());
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("'{digits}' is not a barcode: only digits are allowed"));
    }
    let code = match digits.len() {
        12 => format!("0{digits}"),
        8 | 13 | 14 => digits.to_owned(),
        n => return Err(format!("'{digits}' has {n} digits; a barcode has 8, 12, 13 or 14")),
    };
    if code.bytes().all(|b| b == b'0') {
        return Err("the barcode is all zeros".into());
    }
    if !has_valid_check_digit(&code) {
        return Err(format!("'{digits}' has a wrong check digit"));
    }
    Ok(code)
}

fn has_valid_check_digit(code: &str) -> bool {
    // From the right, the check digit weighs 1, then the weights alternate 3, 1, 3, ...
    let sum: u32 = code
        .bytes()
        .rev()
        .enumerate()
        .map(|(i, b)| u32::from(b - b'0') * if i % 2 == 0 { 1 } else { 3 })
        .sum();
    sum.is_multiple_of(10)
}

#[cfg(test)]
mod tests {
    use super::normalize;

    #[test]
    fn accepts_the_real_formats() {
        assert_eq!(normalize(" 4006381333931 ").unwrap(), "4006381333931");
        assert_eq!(normalize("96385074").unwrap(), "96385074");
        assert_eq!(normalize("036000291452").unwrap(), "0036000291452");
    }

    #[test]
    fn rejects_placeholders_typos_and_text() {
        for bad in ["", "0000000000000", "4006381333932", "12345", "ABC", "4,00638E+12"] {
            assert!(normalize(bad).is_err(), "{bad} should be rejected");
        }
    }
}
