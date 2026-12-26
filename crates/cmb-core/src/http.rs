use crate::error::{Error, Result};
use crate::task::Task;
use crate::util;
use reqwest::header::{self, HeaderMap, HeaderName, HeaderValue};
use reqwest::{Client, RequestBuilder, Response, StatusCode};
use serde::Serialize;
use std::time::Duration;

/// HTTP client honouring the proxy and timeout settings.
pub fn build_client(s: &crate::Settings) -> Client {
    let mut b = Client::builder()
        .connect_timeout(Duration::from_secs(s.timeout_secs.max(5)))
        .redirect(reqwest::redirect::Policy::limited(15))
        .tcp_keepalive(Duration::from_secs(30))
        .pool_max_idle_per_host(32);
    match s.proxy_mode.as_str() {
        "none" => b = b.no_proxy(),
        "manual" if !s.proxy_url.trim().is_empty() => match reqwest::Proxy::all(s.proxy_url.trim()) {
            Ok(mut p) => {
                if !s.proxy_user.is_empty() {
                    p = p.basic_auth(&s.proxy_user, &s.proxy_pass);
                }
                b = b.proxy(p);
            }
            Err(e) => tracing::error!("proxy {}: {e}", s.proxy_url),
        },
        _ => {} // system proxy (environment + Windows settings)
    }
    b.build().unwrap_or_else(|e| {
        tracing::error!("http client: {e}");
        Client::new()
    })
}

/// Request parameters taken from a task (cookies, referer, user agent...).
#[derive(Debug, Clone, Default)]
pub struct ReqParams {
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: String,
    pub headers: Vec<(String, String)>,
    /// HTTP basic auth (from "Site logins").
    pub auth: Option<(String, String)>,
}

impl ReqParams {
    pub fn from_task(t: &Task, s: &crate::Settings) -> Self {
        Self {
            referer: t.referer.clone(),
            cookies: t.cookies.clone(),
            user_agent: t.user_agent.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| s.user_agent.clone()),
            headers: t.headers.clone(),
            auth: s.login_for(&t.url),
        }
    }

    pub fn get(&self, client: &Client, url: &str) -> RequestBuilder {
        let mut h = HeaderMap::new();
        if let Ok(v) = HeaderValue::from_str(&self.user_agent) {
            h.insert(header::USER_AGENT, v);
        }
        h.insert(header::ACCEPT, HeaderValue::from_static("*/*"));
        h.insert(header::ACCEPT_ENCODING, HeaderValue::from_static("identity"));
        if let Some(r) = self.referer.as_deref().filter(|s| !s.is_empty()) {
            if let Ok(v) = HeaderValue::from_str(r) {
                h.insert(header::REFERER, v);
            }
        }
        if let Some(c) = self.cookies.as_deref().filter(|s| !s.is_empty()) {
            if let Ok(v) = HeaderValue::from_str(c) {
                h.insert(header::COOKIE, v);
            }
        }
        for (k, v) in &self.headers {
            if let (Ok(k), Ok(v)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
                h.insert(k, v);
            }
        }
        let rb = client.get(url).headers(h);
        match &self.auth {
            Some((u, p)) => rb.basic_auth(u, Some(p)),
            None => rb,
        }
    }

    pub fn get_range(&self, client: &Client, url: &str, start: u64, end_inclusive: Option<u64>) -> RequestBuilder {
        let range = match end_inclusive {
            Some(e) => format!("bytes={start}-{e}"),
            None => format!("bytes={start}-"),
        };
        self.get(client, url).header(header::RANGE, range)
    }
}

#[derive(Debug, Clone, Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct ProbeInfo {
    pub final_url: String,
    pub size: Option<u64>,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    pub file_name: Option<String>,
    pub mime: Option<String>,
}

fn header_str(resp: &Response, name: header::HeaderName) -> Option<String> {
    resp.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
}

/// Parse `bytes 0-0/12345` -> 12345
pub fn total_from_content_range(v: &str) -> Option<u64> {
    v.rsplit('/').next()?.trim().parse().ok()
}

/// Sent when a server hangs up on the normal User-Agent: some cut off clients that claim to
/// be a browser without behaving like one.
pub const PLAIN_USER_AGENT: &str = concat!("CMBCoreDownloader/", env!("CARGO_PKG_VERSION"));

/// [`probe`], retried once with [`PLAIN_USER_AGENT`] if the server closed the connection
/// instead of answering. `params` keeps the user agent that worked.
pub async fn probe_any_agent(client: &Client, url: &str, params: &mut ReqParams) -> Result<ProbeInfo> {
    match probe(client, url, params).await {
        // Connected and sent, but no answer: not a connect error, not a timeout.
        Err(Error::Http(e)) if e.is_request() && !e.is_connect() && !e.is_timeout() => {
            let plain = ReqParams { user_agent: PLAIN_USER_AGENT.into(), ..params.clone() };
            match probe(client, url, &plain).await {
                Ok(info) => {
                    tracing::info!("server hangs up on the browser user agent; using {PLAIN_USER_AGENT}");
                    *params = plain;
                    Ok(info)
                }
                Err(_) => Err(Error::Http(e)),
            }
        }
        r => r,
    }
}

/// Ask the server about the file with a `Range: bytes=0-` GET and drop the body.
pub async fn probe(client: &Client, url: &str, params: &ReqParams) -> Result<ProbeInfo> {
    let resp = params.get_range(client, url, 0, None).send().await?;
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::Status(status.as_u16()));
    }
    let resumable = status == StatusCode::PARTIAL_CONTENT;
    let size = if resumable {
        header_str(&resp, header::CONTENT_RANGE).and_then(|v| total_from_content_range(&v))
    } else {
        resp.content_length()
    };
    let final_url = resp.url().to_string();
    let file_name = header_str(&resp, header::CONTENT_DISPOSITION)
        .and_then(|v| util::filename_from_content_disposition(&v))
        .or_else(|| util::filename_from_url(&final_url))
        .or_else(|| util::filename_from_url(url));
    let mime = header_str(&resp, header::CONTENT_TYPE).map(|m| m.split(';').next().unwrap_or("").trim().to_string());
    // Links such as `/download?id=5` carry no extension: take it from Content-Type.
    let file_name = file_name.map(|n| util::with_mime_ext(n, mime.as_deref()));
    let info = ProbeInfo {
        final_url,
        size,
        resumable: resumable && size.is_some(),
        etag: header_str(&resp, header::ETAG),
        last_modified: header_str(&resp, header::LAST_MODIFIED),
        file_name,
        mime,
    };
    drop(resp);
    Ok(info)
}
