//! Message definitions shared by the browser extension, the native host and the app.
//!
//! Transport:
//! * extension <-> `cmb-host`: Chrome native messaging (u32 LE length + UTF-8 JSON)
//! * `cmb-host` <-> app: named pipe, one JSON object per line

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const HOST_NAME: &str = "com.cmbcore.downloader";
pub const PIPE_NAME: &str = r"\\.\pipe\com.cmbcore.downloader";
pub const PROTOCOL_VERSION: u32 = 1;

/// A download handed over from the browser.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct DownloadRequest {
    pub url: String,
    /// "file" (default), "hls", "dash" or "ytdlp" (video page downloaded with yt-dlp)
    pub kind: Option<String>,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub filename: Option<String>,
    pub size: Option<u64>,
    pub mime: Option<String>,
    pub page_title: Option<String>,
    pub headers: BTreeMap<String, String>,
    /// yt-dlp format selector for kind "ytdlp".
    pub format: Option<String>,
    /// kind "hls": the media playlist as the page's player parsed it, for sites that
    /// encrypt or obfuscate the playlist they serve.
    pub playlist: Option<String>,
    /// Add and start without showing the "Download File Info" dialog.
    pub silent: bool,
}

/// Messages travelling towards the app.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ToApp {
    Hello {
        browser: String,
        ext_version: String,
    },
    Download(DownloadRequest),
    DownloadMany {
        items: Vec<DownloadRequest>,
        referer: Option<String>,
    },
    /// Open the Site Grabber on a page (with the page's cookies).
    Grab {
        url: String,
        cookies: Option<String>,
    },
    Ping,
}

/// Settings the extension needs to decide what to capture.
#[derive(Debug, Clone, Serialize, Deserialize, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct ExtConfig {
    pub enabled: bool,
    pub capture_exts: Vec<String>,
    pub min_size: u64,
    pub blacklist: Vec<String>,
    pub skip_key: String,
    pub app_version: String,
    pub show_video_button: bool,
    /// The app waits for a fresh link of an expired download: capture every download.
    pub capture_all: bool,
    /// URL patterns (`*` wildcard) never captured, e.g. `*.update.microsoft.com/*`.
    #[serde(default)]
    pub skip_urls: Vec<String>,
    /// Hand over the YouTube cookies with YouTube downloads (used if YouTube suspects a bot).
    pub youtube_session: bool,
}

/// Messages travelling towards the extension.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum ToExt {
    Config(ExtConfig),
    Ack { accepted: bool },
    Pong,
    Error { message: String },
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn download_roundtrip() {
        let json = r#"{"type":"download","url":"https://x/a.zip","userAgent":"UA","size":10}"#;
        let msg: ToApp = serde_json::from_str(json).unwrap();
        match &msg {
            ToApp::Download(r) => {
                assert_eq!(r.url, "https://x/a.zip");
                assert_eq!(r.user_agent.as_deref(), Some("UA"));
                assert_eq!(r.size, Some(10));
            }
            _ => panic!("wrong variant"),
        }
        let back = serde_json::to_string(&msg).unwrap();
        assert!(back.contains(r#""type":"download""#));
    }

    #[test]
    fn hello_and_config() {
        let msg: ToApp =
            serde_json::from_str(r#"{"type":"hello","browser":"chrome","extVersion":"1.0"}"#)
                .unwrap();
        assert!(matches!(msg, ToApp::Hello { .. }));
        let cfg = ToExt::Config(ExtConfig { enabled: true, min_size: 5, ..Default::default() });
        let s = serde_json::to_string(&cfg).unwrap();
        assert!(s.contains(r#""type":"config""#) && s.contains(r#""minSize":5"#));
    }
}
