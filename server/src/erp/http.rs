//! ERPs with a REST or OData API: SAP, JD Edwards Orchestrator, Fatture in Cloud and the like.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use anyhow::{Context, bail};
use reqwest::{Client, Method, RequestBuilder, Url};
use serde::Deserialize;
use serde_json::{Value, json};

use super::secret;
use crate::path;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HttpSource {
    pub url: Url,
    #[serde(default)]
    pub method: Verb,
    /// Sent as JSON, with POST.
    #[serde(default)]
    pub body: Option<Value>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    #[serde(default)]
    pub auth: Auth,
    /// Where the array of products is in the answer; empty when the answer is the array.
    #[serde(default)]
    pub items: String,
    #[serde(default)]
    pub paging: Paging,
    /// A PEM certificate to trust, for a server inside the company with its own authority.
    #[serde(default)]
    pub ca_file: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verb {
    #[default]
    Get,
    Post,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Auth {
    #[default]
    None,
    Bearer {
        secret_env: String,
    },
    Header {
        name: String,
        secret_env: String,
    },
    Basic {
        user: String,
        secret_env: String,
    },
    /// SAP Business One Service Layer: a login that answers with a session cookie.
    SapB1 {
        company: String,
        user: String,
        secret_env: String,
    },
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case", deny_unknown_fields)]
pub enum Paging {
    #[default]
    None,
    /// The answer says where the next page is.
    NextLink { path: String },
    /// `?page=1&per_page=100`, until `last_page` or a page that is not full.
    Page {
        param: String,
        size_param: String,
        size: usize,
        #[serde(default)]
        last_page: Option<String>,
    },
    /// `?$skip=0&$top=100`, until a page that is not full.
    Offset { param: String, size_param: String, size: usize },
}

const TIMEOUT: Duration = Duration::from_secs(60);
const MAX_PAGES: usize = 10_000;

impl HttpSource {
    pub async fn fetch(&self) -> anyhow::Result<Vec<Value>> {
        let mut client = Client::builder()
            .timeout(TIMEOUT)
            .cookie_store(true)
            // A redirect could carry the credentials to another server.
            .redirect(reqwest::redirect::Policy::none())
            .user_agent("shelfcast");
        if let Some(file) = &self.ca_file {
            let pem = tokio::fs::read(file)
                .await
                .with_context(|| format!("cannot read {}", file.display()))?;
            client = client.add_root_certificate(reqwest::Certificate::from_pem(&pem)?);
        }
        let client = client.build()?;
        self.log_in(&client).await?;

        let mut rows = Vec::new();
        let mut next = Some(self.url.clone());
        for page in 0..MAX_PAGES {
            let Some(url) = next.take() else { return Ok(rows) };
            let mut request = self.request(&client, url.clone())?;
            match &self.paging {
                Paging::Page { param, size_param, size, .. } => {
                    request = request.query(&[(param, page + 1), (size_param, *size)]);
                }
                Paging::Offset { param, size_param, size } => {
                    request = request.query(&[(param, page * size), (size_param, *size)]);
                }
                Paging::None | Paging::NextLink { .. } => {}
            }
            let answer = send(request).await?;
            let items = path::lookup(&answer, &self.items)
                .and_then(Value::as_array)
                .with_context(|| format!("the answer has no array at '{}'", self.items))?;
            let count = items.len();
            rows.extend(items.iter().cloned());

            next = match &self.paging {
                Paging::None => None,
                Paging::NextLink { path } => self.next_link(&url, path::lookup(&answer, path))?,
                Paging::Page { size, last_page, .. } => {
                    let last = last_page
                        .as_ref()
                        .and_then(|p| path::lookup(&answer, p))
                        .and_then(Value::as_u64);
                    let more = match last {
                        Some(last) => ((page + 1) as u64) < last,
                        None => count >= *size,
                    };
                    more.then_some(url)
                }
                Paging::Offset { size, .. } => (count >= *size).then_some(url),
            };
        }
        bail!("more than {MAX_PAGES} pages: the paging configuration is probably wrong")
    }

    fn next_link(&self, current: &Url, link: Option<&Value>) -> anyhow::Result<Option<Url>> {
        let Some(link) = link.and_then(Value::as_str).filter(|l| !l.is_empty()) else {
            return Ok(None);
        };
        let next = current.join(link).context("the link to the next page is not valid")?;
        if next.origin() != self.url.origin() {
            bail!("the link to the next page points to another server");
        }
        Ok(Some(next))
    }

    fn request(&self, client: &Client, url: Url) -> anyhow::Result<RequestBuilder> {
        let method = match self.method {
            Verb::Get => Method::GET,
            Verb::Post => Method::POST,
        };
        let mut request = client.request(method, url).header("Accept", "application/json");
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        if let Some(body) = &self.body {
            request = request.json(body);
        }
        Ok(match &self.auth {
            Auth::None | Auth::SapB1 { .. } => request,
            Auth::Bearer { secret_env } => request.bearer_auth(secret(secret_env)?),
            Auth::Header { name, secret_env } => request.header(name, secret(secret_env)?),
            Auth::Basic { user, secret_env } => request.basic_auth(user, Some(secret(secret_env)?)),
        })
    }

    async fn log_in(&self, client: &Client) -> anyhow::Result<()> {
        if let Auth::SapB1 { company, user, secret_env } = &self.auth {
            let login = self.url.join("Login")?; // .../b1s/v1/Items → .../b1s/v1/Login
            let body = json!({
                "CompanyDB": company, "UserName": user, "Password": secret(secret_env)?,
            });
            send(client.post(login).json(&body)).await.context("the login failed")?;
        }
        Ok(())
    }
}

async fn send(request: RequestBuilder) -> anyhow::Result<Value> {
    let response = request.send().await.context("the ERP did not answer")?;
    let status = response.status();
    if !status.is_success() {
        // The body of an error can hold anything, so it goes to the log and not to the UI.
        let body = response.text().await.unwrap_or_default();
        tracing::warn!(%status, body = body.chars().take(500).collect::<String>(), "ERP error");
        bail!("the ERP answered {status}");
    }
    response.json().await.context("the answer is not JSON")
}
