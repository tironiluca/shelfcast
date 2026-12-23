use std::{fs, net::SocketAddr, path::PathBuf};

use anyhow::Context;
use serde::Deserialize;

use crate::{backup::BackupConfig, erp::ErpConfig};

#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    /// 127.0.0.1 is this computer only; 0.0.0.0 lets the screens of the shop connect.
    pub bind: SocketAddr,
    pub data_dir: PathBuf,
    pub erp: Option<ErpConfig>,
    /// One copy of the database a day.
    pub backup: Option<BackupConfig>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind: SocketAddr::from(([127, 0, 0, 1], 8080)),
            data_dir: PathBuf::from("data"),
            erp: None,
            backup: None,
        }
    }
}

impl Config {
    pub fn load(file: Option<PathBuf>) -> anyhow::Result<Self> {
        let Some(file) = file else { return Ok(Self::default()) };
        let text =
            fs::read_to_string(&file).with_context(|| format!("cannot read {}", file.display()))?;
        toml::from_str(&text).with_context(|| format!("{} is not valid", file.display()))
    }

    pub fn database_file(&self) -> PathBuf {
        self.data_dir.join("shelfcast.db")
    }

    /// The token of the back office: from the environment, or made once and kept in a file.
    pub fn admin_token(&self) -> anyhow::Result<String> {
        if let Ok(token) = std::env::var("SHELFCAST_ADMIN_TOKEN")
            && !token.trim().is_empty()
        {
            return Ok(token.trim().to_owned());
        }
        let file = self.data_dir.join("admin-token");
        if let Ok(token) = fs::read_to_string(&file)
            && !token.trim().is_empty()
        {
            return Ok(token.trim().to_owned());
        }
        let token = random_id()?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        std::io::Write::write_all(&mut options.open(&file)?, token.as_bytes())?;
        tracing::info!("the token to sign in is in {}", file.display());
        Ok(token)
    }
}

/// 128 random bits in hexadecimal.
pub fn random_id() -> anyhow::Result<String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| anyhow::anyhow!("no randomness: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}
