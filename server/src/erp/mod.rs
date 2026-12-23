//! Where prices come from. A connector only fetches rows; [`crate::mapping`] gives them a meaning
//! and [`crate::ingest`] saves them. A new ERP is usually a new config file, not new code.

mod csv_file;
mod http;
pub mod inspect;
mod sql_server;

pub use csv_file::parse_csv;

use serde::Deserialize;
use serde_json::Value;

use crate::{ingest::Mode, mapping::Mapping};

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ErpConfig {
    /// Seconds between two syncs; 0 means only when asked.
    #[serde(default = "default_interval")]
    pub every_seconds: u64,
    #[serde(default)]
    pub mode: Mode,
    /// Missing when the ERP pushes: the mapping still tells what its fields mean.
    pub source: Option<Source>,
    #[serde(default)]
    pub mapping: Mapping,
}

fn default_interval() -> u64 {
    300
}

#[derive(Debug, Clone, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum Source {
    Http(Box<http::HttpSource>),
    SqlServer(sql_server::SqlServerSource),
    CsvFile(csv_file::CsvFileSource),
}

impl Source {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Http(_) => "http",
            Self::SqlServer(_) => "sql-server",
            Self::CsvFile(_) => "csv-file",
        }
    }

    /// All the rows, or an error: never a part of them, because a full import removes what is
    /// missing.
    pub async fn fetch(&self) -> anyhow::Result<Vec<Value>> {
        match self {
            Self::Http(source) => source.fetch().await,
            Self::SqlServer(source) => source.fetch().await,
            Self::CsvFile(source) => source.fetch().await,
        }
    }
}

/// Secrets are named in the config file and read from the environment, so the file can be shared.
fn secret(variable: &str) -> anyhow::Result<String> {
    std::env::var(variable)
        .map_err(|_| anyhow::anyhow!("the environment variable {variable} is not set"))
}
