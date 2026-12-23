//! ERPs on premises with a SQL Server database: the columns of a query become the row.

use std::{path::PathBuf, time::Duration};

use anyhow::{Context, bail};
use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime};
use serde::Deserialize;
use serde_json::{Map, Number, Value};
use tiberius::{AuthMethod, Client, ColumnData, Config, EncryptionLevel, FromSql};
use tokio::net::TcpStream;
use tokio_util::compat::TokioAsyncWriteCompatExt;

use super::secret;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SqlServerSource {
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    pub database: String,
    pub user: String,
    pub secret_env: String,
    /// Turn off only for a server too old for TLS 1.2, on a network you trust.
    #[serde(default = "yes")]
    pub encrypt: bool,
    /// The certificate of the server, in PEM. SQL Server makes one for itself when it has none,
    /// and that one nobody can verify: see `trust_server_certificate`.
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
    #[serde(default)]
    pub trust_server_certificate: bool,
    pub query: String,
}

fn default_port() -> u16 {
    1433
}

fn yes() -> bool {
    true
}

const TIMEOUT: Duration = Duration::from_secs(120);

impl SqlServerSource {
    pub async fn fetch(&self) -> anyhow::Result<Vec<Value>> {
        tokio::time::timeout(TIMEOUT, self.run())
            .await
            .with_context(|| format!("no answer from SQL Server in {} s", TIMEOUT.as_secs()))?
    }

    async fn run(&self) -> anyhow::Result<Vec<Value>> {
        let mut config = Config::new();
        config.host(&self.host);
        config.port(self.port);
        config.database(&self.database);
        config.application_name("shelfcast");
        config.readonly(true);
        config.authentication(AuthMethod::sql_server(&self.user, secret(&self.secret_env)?));
        config.encryption(match self.encrypt {
            true => EncryptionLevel::Required,
            false => EncryptionLevel::NotSupported,
        });
        if self.trust_server_certificate {
            config.trust_cert();
        } else if let Some(file) = &self.ca_file {
            config.trust_cert_ca(file.display().to_string());
        }

        let tcp = TcpStream::connect(config.get_addr())
            .await
            .with_context(|| format!("cannot reach SQL Server at {}", config.get_addr()))?;
        tcp.set_nodelay(true)?;
        let mut client = Client::connect(config, tcp.compat_write())
            .await
            .context("SQL Server refused the connection")?;
        let rows = client
            .simple_query(self.query.as_str())
            .await
            .context("the query failed")?
            .into_first_result()
            .await
            .context("the query failed")?;
        rows.into_iter()
            .map(|row| {
                row.cells()
                    .map(|(column, data)| Ok((column.name().to_owned(), to_json(data)?)))
                    .collect::<anyhow::Result<Map<_, _>>>()
                    .map(Value::Object)
            })
            .collect()
    }
}

fn to_json(data: &ColumnData<'static>) -> anyhow::Result<Value> {
    let float = |f: Option<f64>| f.and_then(Number::from_f64).map_or(Value::Null, Value::Number);
    Ok(match data {
        ColumnData::U8(v) => Value::from(*v),
        ColumnData::I16(v) => Value::from(*v),
        ColumnData::I32(v) => Value::from(*v),
        ColumnData::I64(v) => Value::from(*v),
        ColumnData::Bit(v) => Value::from(*v),
        ColumnData::F32(v) => float(v.map(f64::from)),
        ColumnData::F64(v) => float(*v),
        // `money` and `decimal`. f64 keeps 15 digits: exact for any price.
        ColumnData::Numeric(v) => float(v.map(f64::from)),
        // `char` columns come padded with spaces.
        ColumnData::String(v) => Value::from(v.as_deref().map(str::trim_end)),
        ColumnData::Guid(v) => Value::from(v.map(|g| g.to_string())),
        ColumnData::Date(_) => text(NaiveDate::from_sql(data)?),
        ColumnData::Time(_) => text(NaiveTime::from_sql(data)?),
        ColumnData::DateTimeOffset(_) => text(DateTime::<FixedOffset>::from_sql(data)?),
        ColumnData::DateTime(_) | ColumnData::SmallDateTime(_) | ColumnData::DateTime2(_) => {
            text(NaiveDateTime::from_sql(data)?)
        }
        _ => bail!("a column has a type that is not supported: CAST it in the query"),
    })
}

fn text(value: Option<impl ToString>) -> Value {
    Value::from(value.map(|v| v.to_string()))
}
