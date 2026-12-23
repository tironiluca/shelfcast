//! The connector every ERP has: a file exported on a schedule.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, bail};
use serde::Deserialize;
use serde_json::{Map, Value};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CsvFileSource {
    pub path: PathBuf,
    /// Found from the header when missing.
    pub delimiter: Option<char>,
}

/// A file touched more recently than this may still be being written.
const SETTLE: Duration = Duration::from_secs(3);

impl CsvFileSource {
    pub async fn fetch(&self) -> anyhow::Result<Vec<Value>> {
        let name = self.path.display();
        for _ in 0..10 {
            let modified = tokio::fs::metadata(&self.path)
                .await
                .with_context(|| format!("cannot read {name}"))?
                .modified()?;
            if modified.elapsed().is_ok_and(|age| age < SETTLE) {
                tokio::time::sleep(SETTLE).await;
                continue;
            }
            let bytes = tokio::fs::read(&self.path).await?;
            return Ok(parse_csv(&bytes, self.delimiter)?.1);
        }
        bail!("{name} keeps changing: the export did not finish")
    }
}

/// Returns the header and one JSON object of strings per row.
pub fn parse_csv(
    bytes: &[u8],
    delimiter: Option<char>,
) -> anyhow::Result<(Vec<String>, Vec<Value>)> {
    // Windows programs still export in the ANSI code page. UTF-8 is strict enough that ANSI text
    // with an accented letter practically never passes for it.
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => text.trim_start_matches('\u{feff}').to_owned(),
        Err(_) => encoding_rs::WINDOWS_1252.decode(bytes).0.into_owned(),
    };
    let first_line = text.lines().next().unwrap_or_default();
    let delimiter = delimiter.unwrap_or_else(|| {
        // `max_by_key` keeps the last of equals, so with no delimiter at all this is ';'.
        [',', '\t', '|', ';'].into_iter().max_by_key(|d| first_line.matches(*d).count()).unwrap()
    });
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(u8::try_from(delimiter).context("the delimiter must be an ASCII character")?)
        .trim(csv::Trim::All)
        .from_reader(text.as_bytes());

    let header: Vec<String> = reader.headers()?.iter().map(str::to_owned).collect();
    if header.iter().all(String::is_empty) {
        bail!("the file is empty");
    }
    let mut rows = Vec::new();
    for record in reader.records() {
        let record = record.context("the file is not valid CSV")?;
        let row: Map<String, Value> =
            header.iter().cloned().zip(record.iter().map(Value::from)).collect();
        rows.push(Value::Object(row));
    }
    Ok((header, rows))
}

#[cfg(test)]
mod tests {
    use super::parse_csv;

    #[test]
    fn reads_a_windows_export_with_semicolons() {
        let bytes = b"BARCODE;Capacit\xe0;Prezzo\r\n4006381333931;8 kg;\"1.299,00\"\r\n";
        let (header, rows) = parse_csv(bytes, None).unwrap();
        assert_eq!(header, ["BARCODE", "Capacità", "Prezzo"]);
        assert_eq!(rows[0]["Prezzo"], "1.299,00");
    }

    #[test]
    fn reads_utf8_with_a_byte_order_mark() {
        let (header, rows) = parse_csv("\u{feff}ean,brand\n1,Società\n".as_bytes(), None).unwrap();
        assert_eq!(header[0], "ean");
        assert_eq!(rows[0]["brand"], "Società");
    }

    #[test]
    fn a_broken_row_fails_the_file() {
        assert!(parse_csv(b"ean;price\n1;2;3\n", None).is_err());
        assert!(parse_csv(b"", None).is_err());
    }
}
