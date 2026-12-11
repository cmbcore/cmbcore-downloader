//! Site Grabber: crawl a web site to a given depth and collect links to files.

use crate::error::{Error, Result};
use crate::http::ReqParams;
use crate::settings::glob_match;
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::collections::{HashSet, VecDeque};
use tokio_util::sync::CancellationToken;
use url::Url;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct GrabOptions {
    pub start_url: String,
    /// 0 = only the start page, 1 = also the pages it links to, ...
    pub depth: u32,
    /// Follow pages on the start host only.
    pub same_host: bool,
    /// Follow pages below the start folder only.
    pub stay_in_folder: bool,
    /// File extensions to collect (lower-case, no dot). Empty = every non-HTML link.
    pub exts: Vec<String>,
    /// Also collect images referenced by <img>.
    pub include_images: bool,
    /// Only collect files whose URL matches one of these `*` patterns (empty = all).
    pub include: Vec<String>,
    /// Never collect / follow URLs matching these patterns.
    pub exclude: Vec<String>,
    pub max_pages: u32,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
}

impl Default for GrabOptions {
    fn default() -> Self {
        Self {
            start_url: String::new(),
            depth: 1,
            same_host: true,
            stay_in_folder: false,
            exts: vec![],
            include_images: false,
            include: vec![],
            exclude: vec![],
            max_pages: 300,
            cookies: None,
            user_agent: None,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct FoundFile {
    pub url: String,
    pub name: String,
    pub ext: String,
    /// Page the link was found on.
    pub referer: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum GrabEvent {
    Page { url: String, scanned: u32, queued: u32 },
    Found { file: FoundFile },
    PageError { url: String, error: String },
}

const PAGE_EXTS: &[&str] = &["", "htm", "html", "php", "asp", "aspx", "jsp", "shtml", "cgi", "pl", "cfm"];
const IMAGE_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "svg", "avif", "ico", "tif", "tiff"];

fn ext_of(u: &Url) -> String {
    let last = u.path_segments().and_then(|mut s| s.next_back()).unwrap_or("");
    match last.rsplit_once('.') {
        Some((_, e)) if !e.is_empty() && e.len() <= 8 => e.to_ascii_lowercase(),
        _ => String::new(),
    }
}

/// Every link found in an HTML document: (url, is_image).
pub fn extract_links(html: &str, base: &Url) -> Vec<(Url, bool)> {
    let mut base = base.clone();
    let lower = html.to_ascii_lowercase();
    // <base href="...">
    if let Some(i) = lower.find("<base") {
        if let Some(v) = attr_value(&html[i..], &lower[i..], "href") {
            if let Ok(b) = base.join(&v) {
                base = b;
            }
        }
    }
    let mut out = vec![];
    let mut pos = 0;
    while let Some(off) = lower[pos..].find('<') {
        let start = pos + off;
        let end = lower[start..].find('>').map_or(lower.len(), |e| start + e);
        let tag_l = &lower[start..end];
        let tag = &html[start..end];
        let name: String = tag_l[1..].chars().take_while(|c| c.is_ascii_alphanumeric()).collect();
        let attrs: &[&str] = match name.as_str() {
            "a" | "area" | "link" => &["href"],
            "img" => &["src", "data-src"],
            "source" | "video" | "audio" | "embed" | "iframe" | "frame" | "track" => &["src"],
            "object" => &["data"],
            _ => &[],
        };
        for a in attrs {
            if let Some(v) = attr_value(tag, tag_l, a) {
                let v = html_unescape(v.trim());
                if v.starts_with('#') || v.starts_with("javascript:") || v.starts_with("mailto:") || v.starts_with("data:") {
                    continue;
                }
                if let Ok(mut u) = base.join(&v) {
                    if matches!(u.scheme(), "http" | "https" | "ftp") {
                        u.set_fragment(None);
                        out.push((u, name == "img"));
                    }
                }
            }
        }
        pos = end.max(start + 1);
        // skip <script> / <style> bodies
        if name == "script" || name == "style" {
            if let Some(close) = lower[pos..].find(&format!("</{name}")) {
                pos += close;
            }
        }
    }
    out
}

fn attr_value(tag: &str, tag_l: &str, attr: &str) -> Option<String> {
    let mut from = 0;
    while let Some(i) = tag_l[from..].find(attr) {
        let i = from + i;
        from = i + attr.len();
        let before_ok = i > 0 && tag_l.as_bytes()[i - 1].is_ascii_whitespace();
        let rest = tag_l[from..].trim_start();
        if !before_ok || !rest.starts_with('=') {
            continue;
        }
        let vstart = tag_l.len() - rest.len() + 1;
        let raw = &tag[vstart..];
        let raw_t = raw.trim_start();
        let q = raw_t.chars().next()?;
        return Some(if q == '"' || q == '\'' {
            raw_t[1..].split(q).next().unwrap_or("").to_string()
        } else {
            raw_t.split(|c: char| c.is_whitespace() || c == '>').next().unwrap_or("").to_string()
        });
    }
    None
}

fn html_unescape(s: &str) -> String {
    s.replace("&amp;", "&").replace("&#38;", "&").replace("&quot;", "\"").replace("&#39;", "'").replace("&lt;", "<").replace("&gt;", ">")
}

pub struct Grabber {
    pub opts: GrabOptions,
    client: Client,
    params: ReqParams,
}

impl Grabber {
    pub fn new(client: Client, opts: GrabOptions, default_ua: &str) -> Self {
        let params = ReqParams {
            referer: None,
            cookies: opts.cookies.clone(),
            user_agent: opts.user_agent.clone().filter(|u| !u.is_empty()).unwrap_or_else(|| default_ua.to_string()),
            headers: vec![],
            auth: None,
        };
        Self { opts, client, params }
    }

    fn excluded(&self, u: &Url) -> bool {
        self.opts.exclude.iter().any(|p| !p.trim().is_empty() && glob_match(p.trim(), u.as_str()))
    }

    fn wanted_file(&self, u: &Url, is_img: bool) -> bool {
        let ext = ext_of(u);
        if self.excluded(u) {
            return false;
        }
        if !self.opts.include.is_empty() && !self.opts.include.iter().any(|p| glob_match(p.trim(), u.as_str())) {
            return false;
        }
        if IMAGE_EXTS.contains(&ext.as_str()) || is_img {
            return self.opts.include_images || self.opts.exts.contains(&ext);
        }
        if self.opts.exts.is_empty() {
            !PAGE_EXTS.contains(&ext.as_str())
        } else {
            self.opts.exts.iter().any(|p| p.strip_suffix('*').map_or(*p == ext, |pre| ext.starts_with(pre)))
        }
    }

    fn followable(&self, u: &Url, start: &Url) -> bool {
        if !matches!(u.scheme(), "http" | "https") || self.excluded(u) || !PAGE_EXTS.contains(&ext_of(u).as_str()) {
            return false;
        }
        if self.opts.same_host && u.host_str() != start.host_str() {
            return false;
        }
        if self.opts.stay_in_folder {
            let folder = &start.path()[..start.path().rfind('/').map_or(0, |i| i + 1)];
            if u.host_str() != start.host_str() || !u.path().starts_with(folder) {
                return false;
            }
        }
        true
    }

    /// Crawl; `on_event` receives progress. Returns every file found.
    pub async fn run(&self, cancel: CancellationToken, mut on_event: impl FnMut(GrabEvent)) -> Result<Vec<FoundFile>> {
        let start = Url::parse(self.opts.start_url.trim()).map_err(|e| Error::BadUrl(e.to_string()))?;
        let mut queue: VecDeque<(Url, u32)> = VecDeque::from([(start.clone(), 0)]);
        let mut seen_pages: HashSet<String> = HashSet::from([start.to_string()]);
        let mut seen_files: HashSet<String> = HashSet::new();
        let mut found = vec![];
        let mut scanned = 0u32;
        while let Some((page, depth)) = queue.pop_front() {
            if cancel.is_cancelled() || scanned >= self.opts.max_pages.max(1) {
                break;
            }
            scanned += 1;
            on_event(GrabEvent::Page { url: page.to_string(), scanned, queued: queue.len() as u32 });
            let resp = tokio::select! {
                _ = cancel.cancelled() => break,
                r = self.params.get(&self.client, page.as_str()).send() => r,
            };
            let resp = match resp {
                Ok(r) if r.status().is_success() => r,
                Ok(r) => {
                    on_event(GrabEvent::PageError { url: page.to_string(), error: format!("HTTP {}", r.status().as_u16()) });
                    continue;
                }
                Err(e) => {
                    on_event(GrabEvent::PageError { url: page.to_string(), error: e.to_string() });
                    continue;
                }
            };
            let final_url = resp.url().clone();
            let is_html = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
                .is_none_or(|c| c.contains("html"));
            if !is_html {
                // The "page" is really a file (e.g. a link without extension).
                if seen_files.insert(final_url.to_string()) && page != start {
                    let f = file_entry(&final_url, &start);
                    on_event(GrabEvent::Found { file: f.clone() });
                    found.push(f);
                }
                continue;
            }
            let body = match resp.text().await {
                Ok(b) => b,
                Err(e) => {
                    on_event(GrabEvent::PageError { url: page.to_string(), error: e.to_string() });
                    continue;
                }
            };
            for (link, is_img) in extract_links(&body, &final_url) {
                let key = link.to_string();
                if self.wanted_file(&link, is_img) {
                    if seen_files.insert(key) {
                        let f = file_entry(&link, &final_url);
                        on_event(GrabEvent::Found { file: f.clone() });
                        found.push(f);
                    }
                } else if depth < self.opts.depth && !is_img && self.followable(&link, &start) && seen_pages.insert(key) {
                    queue.push_back((link, depth + 1));
                }
            }
        }
        Ok(found)
    }
}

fn file_entry(u: &Url, referer: &Url) -> FoundFile {
    FoundFile {
        url: u.to_string(),
        name: crate::util::filename_from_url(u.as_str()).unwrap_or_else(|| u.host_str().unwrap_or("file").to_string()),
        ext: ext_of(u),
        referer: referer.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn extracts_links() {
        let html = r##"<html><head><base href="https://x.com/d/"></head><body>
            <a href="a.zip">A</a> <A HREF='/top/b.PDF?x=1&amp;y=2#f'>B</A>
            <img src="i.png"> <a href="#top">t</a> <a href="javascript:void(0)">j</a>
            <script>var s = '<a href=no.zip>';</script><a href=sub/page.html>p</a></body></html>"##;
        let links: Vec<String> = extract_links(html, &Url::parse("https://x.com/").unwrap()).into_iter().map(|(u, _)| u.to_string()).collect();
        assert_eq!(links, ["https://x.com/d/a.zip", "https://x.com/top/b.PDF?x=1&y=2", "https://x.com/d/i.png", "https://x.com/d/sub/page.html"]);
    }

    #[test]
    fn filters() {
        let g = Grabber::new(Client::new(), GrabOptions { exts: vec!["zip".into(), "r0*".into()], ..Default::default() }, "ua");
        let u = |s: &str| Url::parse(s).unwrap();
        assert!(g.wanted_file(&u("https://a/x.zip"), false));
        assert!(g.wanted_file(&u("https://a/x.r01"), false));
        assert!(!g.wanted_file(&u("https://a/x.png"), true));
        assert!(!g.wanted_file(&u("https://a/x.html"), false));
        assert!(g.followable(&u("https://a/sub/"), &u("https://a/")));
        assert!(!g.followable(&u("https://b/sub/"), &u("https://a/")));
    }
}
