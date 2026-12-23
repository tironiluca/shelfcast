//! Any service that answers with JSON over HTTP: REST, OData and the like.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use anyhow::{Context, bail};
use reqwest::{Client, Method, RequestBuilder, Response, Url};
use serde::Deserialize;
use serde_json::{Map, Value};

use super::secret;
use crate::{mapping::scalar, path};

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
    /// A request that signs in, before the others. Its answer sets a cookie or has a token; this
    /// is also how OAuth 2 client credentials work.
    Login {
        /// Relative to the address of the products, or complete.
        url: String,
        /// `{secret}` in a value stands for the secret.
        body: Map<String, Value>,
        /// Send the body as a form and not as JSON.
        #[serde(default)]
        form: bool,
        /// Where the token is in the answer. Without it, the cookies are enough.
        #[serde(default)]
        token: Option<String>,
        /// The header for the token, when it is not `Authorization: Bearer`.
        #[serde(default)]
        token_header: Option<String>,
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
        #[serde(default = "one")]
        first: usize,
        #[serde(default)]
        last_page: Option<String>,
    },
    /// `?$skip=0&$top=100`, until a page that is not full.
    Offset { param: String, size_param: String, size: usize },
    /// The answer has a mark to send back for the next page, until there is none.
    Cursor { param: String, path: String },
}

fn one() -> usize {
    1
}

/// Added to every request after a login that gave a token.
type Token = Option<(String, String)>;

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
        let token = self.log_in(&client).await?;

        let mut rows = Vec::new();
        let mut next = Some(self.url.clone());
        let mut mark: Option<String> = None;
        for page in 0..MAX_PAGES {
            let Some(url) = next.take() else { return Ok(rows) };
            let mut request = self.request(&client, url.clone(), &token)?;
            match &self.paging {
                Paging::Page { param, size_param, size, first, .. } => {
                    request = request.query(&[(param, page + first), (size_param, *size)]);
                }
                Paging::Offset { param, size_param, size } => {
                    request = request.query(&[(param, page * size), (size_param, *size)]);
                }
                Paging::Cursor { param, .. } => {
                    request = request.query(&mark.as_ref().map(|mark| [(param, mark)]));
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
                Paging::Page { size, first, last_page, .. } => {
                    let last = last_page
                        .as_ref()
                        .and_then(|p| path::lookup(&answer, p))
                        .and_then(Value::as_u64);
                    let more = match last {
                        Some(last) => ((page + first) as u64) < last,
                        None => count >= *size,
                    };
                    more.then_some(url)
                }
                Paging::Offset { size, .. } => (count >= *size).then_some(url),
                Paging::Cursor { path, .. } => {
                    let new = path::lookup(&answer, path).map(scalar).filter(|m| !m.is_empty());
                    if new.is_some() && new == mark {
                        bail!("the mark for the next page is always the same");
                    }
                    mark = new;
                    mark.is_some().then_some(url)
                }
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

    fn request(&self, client: &Client, url: Url, token: &Token) -> anyhow::Result<RequestBuilder> {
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
            Auth::None => request,
            Auth::Login { .. } => match token {
                Some((name, value)) => request.header(name, value),
                None => request,
            },
            Auth::Bearer { secret_env } => request.bearer_auth(secret(secret_env)?),
            Auth::Header { name, secret_env } => request.header(name, secret(secret_env)?),
            Auth::Basic { user, secret_env } => request.basic_auth(user, Some(secret(secret_env)?)),
        })
    }

    async fn log_in(&self, client: &Client) -> anyhow::Result<Token> {
        let Auth::Login { url, body, form, token, token_header, secret_env } = &self.auth else {
            return Ok(None);
        };
        let secret = secret(secret_env)?;
        let mut body = body.clone();
        for value in body.values_mut() {
            if let Value::String(text) = value {
                *text = text.replace("{secret}", &secret);
            }
        }
        let request = client.post(self.url.join(url)?).header("Accept", "application/json");
        let request = if *form { request.form(&body) } else { request.json(&body) };
        let Some(token) = token else {
            answer(request).await.context("the login failed")?;
            return Ok(None);
        };
        let answer = send(request).await.context("the login failed")?;
        let token = path::lookup(&answer, token)
            .map(scalar)
            .filter(|token| !token.is_empty())
            .with_context(|| format!("the login has no token at '{token}'"))?;
        Ok(Some(match token_header {
            Some(name) => (name.clone(), token),
            None => ("Authorization".into(), format!("Bearer {token}")),
        }))
    }
}

async fn send(request: RequestBuilder) -> anyhow::Result<Value> {
    answer(request).await?.json().await.context("the answer is not JSON")
}

async fn answer(request: RequestBuilder) -> anyhow::Result<Response> {
    let response = request.send().await.context("the ERP did not answer")?;
    let status = response.status();
    if !status.is_success() {
        // The body of an error can hold anything, so it goes to the log and not to the UI.
        let body = response.text().await.unwrap_or_default();
        tracing::warn!(%status, body = body.chars().take(500).collect::<String>(), "ERP error");
        bail!("the ERP answered {status}");
    }
    Ok(response)
}
