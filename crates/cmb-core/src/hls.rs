//! HLS (m3u8) downloader: picks the best variant, downloads media segments in parallel
//! (written in order), decrypts AES-128 and optionally remuxes with ffmpeg.

use crate::engine::Outcome;
use crate::error::{Error, Result};
use crate::http::ReqParams;
use crate::limiter::Limiter;
use crate::util::write_at;
use aes::cipher::{block_padding::Pkcs7, BlockDecryptMut, KeyIvInit};
use futures_util::{stream, StreamExt};
use reqwest::Client;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::Mutex;
use tokio_util::sync::CancellationToken;
use url::Url;

type Aes128CbcDec = cbc::Decryptor<aes::Aes128>;

#[derive(Debug, Clone, PartialEq)]
pub struct Variant {
    pub url: String,
    pub bandwidth: u64,
    pub resolution: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Key {
    pub uri: String,
    pub iv: Option<[u8; 16]>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaSegment {
    pub url: String,
    pub seq: u64,
    pub key: Option<Key>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct MediaPlaylist {
    pub init: Option<String>,
    pub segments: Vec<MediaSegment>,
    pub ended: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Playlist {
    Master(Vec<Variant>),
    Media(MediaPlaylist),
}

/// Parse `KEY=VALUE,KEY="quoted, value"` attribute lists.
fn attrs(s: &str) -> HashMap<String, String> {
    let mut out = HashMap::new();
    let mut rest = s;
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else { break };
        let key = rest[..eq].trim().to_ascii_uppercase();
        rest = &rest[eq + 1..];
        let value;
        if let Some(r) = rest.strip_prefix('"') {
            let close = r.find('"').unwrap_or(r.len());
            value = r[..close].to_string();
            rest = r.get(close + 1..).unwrap_or("");
            rest = rest.strip_prefix(',').unwrap_or(rest);
        } else {
            let comma = rest.find(',').unwrap_or(rest.len());
            value = rest[..comma].trim().to_string();
            rest = rest.get(comma + 1..).unwrap_or("");
        }
        out.insert(key, value);
    }
    out
}

fn parse_iv(s: &str) -> Option<[u8; 16]> {
    let hex = s.trim().trim_start_matches("0x").trim_start_matches("0X");
    if hex.len() != 32 {
        return None;
    }
    let mut iv = [0u8; 16];
    for (i, b) in iv.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(iv)
}

fn resolve(base: &Url, uri: &str) -> Result<String> {
    base.join(uri.trim()).map(|u| u.to_string()).map_err(|e| Error::BadUrl(e.to_string()))
}

pub fn parse(text: &str, base: &Url) -> Result<Playlist> {
    let text = text.trim_start_matches('\u{feff}');
    if !text.trim_start().starts_with("#EXTM3U") {
        return Err(Error::Playlist("thiếu #EXTM3U".into()));
    }
    let mut variants = vec![];
    let mut media = MediaPlaylist::default();
    let mut seq = 0u64;
    let mut key: Option<Key> = None;
    let mut pending_variant: Option<(u64, Option<String>)> = None;
    let mut expect_segment = false;
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let a = attrs(v);
            let bw = a.get("BANDWIDTH").or(a.get("AVERAGE-BANDWIDTH")).and_then(|b| b.parse().ok()).unwrap_or(0);
            pending_variant = Some((bw, a.get("RESOLUTION").cloned()));
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA-SEQUENCE:") {
            seq = v.trim().parse().unwrap_or(0);
        } else if let Some(v) = line.strip_prefix("#EXT-X-KEY:") {
            let a = attrs(v);
            key = match a.get("METHOD").map(String::as_str) {
                Some("NONE") | None => None,
                Some("AES-128") => Some(Key {
                    uri: resolve(base, a.get("URI").ok_or_else(|| Error::Playlist("KEY thiếu URI".into()))?)?,
                    iv: a.get("IV").and_then(|s| parse_iv(s)),
                }),
                Some(m) => return Err(Error::Playlist(format!("mã hóa {m} không được hỗ trợ (DRM)"))),
            };
        } else if let Some(v) = line.strip_prefix("#EXT-X-MAP:") {
            if let Some(u) = attrs(v).get("URI") {
                media.init = Some(resolve(base, u)?);
            }
        } else if line.starts_with("#EXT-X-BYTERANGE") {
            return Err(Error::Playlist("EXT-X-BYTERANGE chưa được hỗ trợ".into()));
        } else if line.starts_with("#EXTINF") {
            expect_segment = true;
        } else if line.starts_with("#EXT-X-ENDLIST") {
            media.ended = true;
        } else if line.starts_with('#') {
            continue;
        } else if let Some((bandwidth, resolution)) = pending_variant.take() {
            variants.push(Variant { url: resolve(base, line)?, bandwidth, resolution });
        } else if expect_segment {
            media.segments.push(MediaSegment { url: resolve(base, line)?, seq, key: key.clone() });
            seq += 1;
            expect_segment = false;
        }
    }
    if !variants.is_empty() {
        Ok(Playlist::Master(variants))
    } else if !media.segments.is_empty() {
        Ok(Playlist::Media(media))
    } else {
        Err(Error::Playlist("playlist rỗng".into()))
    }
}

pub struct HlsShared {
    pub done: AtomicUsize,
    pub total: AtomicUsize,
    pub written: AtomicU64,
    pub received: AtomicU64,
}

pub struct HlsCtx {
    pub client: Client,
    pub params: ReqParams,
    pub url: String,
    pub part_path: PathBuf,
    pub global_limit: Arc<Limiter>,
    pub cancel: CancellationToken,
    pub connections: usize,
    pub max_retries: u32,
    pub read_timeout: Duration,
    /// Segments already written and their byte length (resume).
    pub resume_done: usize,
    pub resume_bytes: u64,
}

async fn get_bytes(ctx: &HlsCtx, url: &str) -> Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        let r: Result<Vec<u8>> = async {
            let resp = tokio::time::timeout(ctx.read_timeout * 4, ctx.params.get(&ctx.client, url).send())
                .await
                .map_err(|_| Error::Timeout)??;
            if !resp.status().is_success() {
                return Err(Error::Status(resp.status().as_u16()));
            }
            let body = tokio::time::timeout(ctx.read_timeout * 4, resp.bytes()).await.map_err(|_| Error::Timeout)??;
            Ok(body.to_vec())
        }
        .await;
        match r {
            Err(e) if e.is_transient() && attempt < ctx.max_retries && !ctx.cancel.is_cancelled() => {
                attempt += 1;
                tokio::time::sleep(Duration::from_secs((1u64 << attempt.min(4)).min(15))).await;
            }
            other => return other,
        }
    }
}

/// Resolve a (master or media) playlist URL to a media playlist.
pub async fn load_media_playlist(ctx: &HlsCtx) -> Result<MediaPlaylist> {
    let mut url = ctx.url.clone();
    for _ in 0..3 {
        let text = String::from_utf8_lossy(&get_bytes(ctx, &url).await?).to_string();
        let base = Url::parse(&url).map_err(|e| Error::BadUrl(e.to_string()))?;
        match parse(&text, &base)? {
            Playlist::Media(m) => return Ok(m),
            Playlist::Master(vs) => {
                url = vs.into_iter().max_by_key(|v| v.bandwidth).map(|v| v.url).unwrap();
            }
        }
    }
    Err(Error::Playlist("lồng playlist quá sâu".into()))
}

pub async fn run(ctx: Arc<HlsCtx>, shared: Arc<HlsShared>) -> Result<Outcome> {
    let playlist = load_media_playlist(&ctx).await?;
    let mut jobs: Vec<(String, Option<Key>, u64)> = vec![];
    if let Some(init) = &playlist.init {
        jobs.push((init.clone(), None, 0));
    }
    jobs.extend(playlist.segments.iter().map(|s| (s.url.clone(), s.key.clone(), s.seq)));
    shared.total.store(jobs.len(), Ordering::Relaxed);

    let file = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&ctx.part_path)?;
    let (mut done, mut offset) = (ctx.resume_done.min(jobs.len()), ctx.resume_bytes);
    if done == 0 {
        offset = 0;
    }
    file.set_len(offset)?;
    shared.done.store(done, Ordering::Relaxed);
    shared.written.store(offset, Ordering::Relaxed);

    let keys: Arc<Mutex<HashMap<String, [u8; 16]>>> = Default::default();
    let mut results = stream::iter(jobs.into_iter().skip(done))
        .map(|(url, key, seq)| {
            let (ctx, keys) = (ctx.clone(), keys.clone());
            async move {
                let mut data = get_bytes(&ctx, &url).await?;
                ctx.global_limit.acquire(data.len()).await;
                if let Some(k) = key {
                    let kb = {
                        let mut cache = keys.lock().await;
                        match cache.get(&k.uri) {
                            Some(v) => *v,
                            None => {
                                let raw = get_bytes(&ctx, &k.uri).await?;
                                let v: [u8; 16] = raw.as_slice().try_into().map_err(|_| Error::Playlist("khóa AES sai độ dài".into()))?;
                                cache.insert(k.uri.clone(), v);
                                v
                            }
                        }
                    };
                    let iv = k.iv.unwrap_or_else(|| (seq as u128).to_be_bytes());
                    data = Aes128CbcDec::new(&kb.into(), &iv.into())
                        .decrypt_padded_vec_mut::<Pkcs7>(&data)
                        .map_err(|_| Error::Playlist("giải mã AES thất bại".into()))?;
                }
                Ok::<_, Error>(data)
            }
        })
        .buffered(ctx.connections.max(1));

    loop {
        let next = tokio::select! {
            _ = ctx.cancel.cancelled() => return Ok(Outcome::Cancelled),
            n = results.next() => n,
        };
        let Some(data) = next else { break };
        let data = data?;
        write_at(&file, &data, offset)?;
        offset += data.len() as u64;
        done += 1;
        shared.received.fetch_add(data.len() as u64, Ordering::Relaxed);
        shared.written.store(offset, Ordering::Relaxed);
        shared.done.store(done, Ordering::Relaxed);
    }
    file.sync_all()?;
    Ok(Outcome::Completed)
}

/// Locate ffmpeg: explicit setting, next to our exe, then PATH.
pub fn find_ffmpeg(configured: &str) -> Option<PathBuf> {
    if !configured.is_empty() && Path::new(configured).exists() {
        return Some(configured.into());
    }
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.with_file_name("ffmpeg.exe");
        if p.exists() {
            return Some(p);
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths).map(|d| d.join("ffmpeg.exe")).find(|p| p.exists())
    })
}

/// Copy streams from the downloaded TS into an MP4 container.
pub async fn remux(ffmpeg: &Path, input: &Path, output: &Path) -> Result<()> {
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.args(["-y", "-loglevel", "error", "-i"]).arg(input).args(["-c", "copy", "-bsf:a", "aac_adtstoasc"]).arg(output);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    let out = cmd.output().await?;
    if out.status.success() {
        Ok(())
    } else {
        Err(Error::Other(format!("ffmpeg: {}", String::from_utf8_lossy(&out.stderr).trim())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn master_playlist() {
        let base = Url::parse("https://cdn.example/v/master.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=640x360\nlow/index.m3u8\n#EXT-X-STREAM-INF:BANDWIDTH=2400000,RESOLUTION=1280x720,CODECS=\"avc1,mp4a\"\nhigh/index.m3u8\n";
        let Playlist::Master(v) = parse(text, &base).unwrap() else { panic!() };
        assert_eq!(v.len(), 2);
        assert_eq!(v[1].url, "https://cdn.example/v/high/index.m3u8");
        assert_eq!(v[1].resolution.as_deref(), Some("1280x720"));
    }

    #[test]
    fn media_playlist_with_key() {
        let base = Url::parse("https://cdn.example/v/index.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-MEDIA-SEQUENCE:7\n#EXT-X-KEY:METHOD=AES-128,URI=\"k.bin\",IV=0x000000000000000000000000000000AA\n#EXTINF:4.0,\ns1.ts\n#EXTINF:4.0,\nhttps://other/s2.ts\n#EXT-X-ENDLIST\n";
        let Playlist::Media(m) = parse(text, &base).unwrap() else { panic!() };
        assert!(m.ended);
        assert_eq!(m.segments.len(), 2);
        assert_eq!(m.segments[0].seq, 7);
        assert_eq!(m.segments[1].url, "https://other/s2.ts");
        let k = m.segments[1].key.as_ref().unwrap();
        assert_eq!(k.uri, "https://cdn.example/v/k.bin");
        assert_eq!(k.iv.unwrap()[15], 0xAA);
    }

    #[test]
    fn rejects_drm() {
        let base = Url::parse("https://a/b.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n#EXTINF:4,\na.ts\n";
        assert!(parse(text, &base).is_err());
    }
}
