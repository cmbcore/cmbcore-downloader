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
    /// Separate audio rendition (`#EXT-X-MEDIA:TYPE=AUDIO`) to play with this variant.
    pub audio: Option<String>,
}

impl Variant {
    /// Picture height from RESOLUTION=WxH (0 when unknown).
    pub fn height(&self) -> u32 {
        self.resolution.as_deref().and_then(|r| r.split(['x', 'X']).nth(1)).and_then(|h| h.trim().parse().ok()).unwrap_or(0)
    }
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
    /// `#EXTINF` duration in seconds.
    pub duration: f64,
    /// Number of `#EXT-X-DISCONTINUITY` tags seen before this segment.
    pub disc: u32,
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
    let mut pending_variant: Option<(u64, Option<String>, Option<String>)> = None;
    // Audio renditions: (group, uri, default).
    let mut audio: Vec<(String, String, bool)> = vec![];
    let mut expect_segment = false;
    let (mut duration, mut disc) = (0f64, 0u32);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if let Some(v) = line.strip_prefix("#EXT-X-STREAM-INF:") {
            let a = attrs(v);
            let bw = a.get("BANDWIDTH").or(a.get("AVERAGE-BANDWIDTH")).and_then(|b| b.parse().ok()).unwrap_or(0);
            pending_variant = Some((bw, a.get("RESOLUTION").cloned(), a.get("AUDIO").cloned()));
        } else if let Some(v) = line.strip_prefix("#EXT-X-MEDIA:") {
            let a = attrs(v);
            if a.get("TYPE").map(String::as_str) == Some("AUDIO") {
                if let (Some(g), Some(u)) = (a.get("GROUP-ID"), a.get("URI")) {
                    audio.push((g.clone(), resolve(base, u)?, a.get("DEFAULT").map(String::as_str) == Some("YES")));
                }
            }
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
        } else if let Some(v) = line.strip_prefix("#EXTINF:") {
            duration = v.split(',').next().and_then(|d| d.trim().parse().ok()).unwrap_or(0.0);
            expect_segment = true;
        } else if line.starts_with("#EXT-X-DISCONTINUITY") && !line.starts_with("#EXT-X-DISCONTINUITY-SEQUENCE") {
            disc += 1;
        } else if line.starts_with("#EXT-X-ENDLIST") {
            media.ended = true;
        } else if line.starts_with('#') {
            continue;
        } else if let Some((bandwidth, resolution, group)) = pending_variant.take() {
            // The group's default rendition, else its first one.
            let audio = group.and_then(|g| {
                let mut of_group = audio.iter().filter(|r| r.0 == g);
                let first = of_group.clone().next();
                of_group.find(|r| r.2).or(first).map(|r| r.1.clone())
            });
            variants.push(Variant { url: resolve(base, line)?, bandwidth, resolution, audio });
        } else if expect_segment {
            media.segments.push(MediaSegment { url: resolve(base, line)?, seq, key: key.clone(), duration, disc });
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
    /// Per track: (parts written, bytes written) – saved for resume.
    pub tracks: std::sync::Mutex<Vec<(usize, u64)>>,
}

impl HlsShared {
    pub fn new(resume: &[(usize, u64)]) -> Self {
        Self {
            done: AtomicUsize::new(resume.iter().map(|r| r.0).sum()),
            total: AtomicUsize::new(0),
            written: AtomicU64::new(resume.iter().map(|r| r.1).sum()),
            received: AtomicU64::new(0),
            tracks: std::sync::Mutex::new(resume.to_vec()),
        }
    }
}

pub struct HlsCtx {
    pub client: Client,
    pub params: ReqParams,
    pub url: String,
    /// Media playlist handed over by the browser; used instead of fetching `url`.
    pub playlist: Option<String>,
    pub global_limit: Arc<Limiter>,
    pub cancel: CancellationToken,
    pub connections: usize,
    pub max_retries: u32,
    pub read_timeout: Duration,
}

/// One piece of a segmented stream.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub url: String,
    pub key: Option<Key>,
    pub seq: u64,
    /// Inclusive byte range inside `url`.
    pub range: Option<(u64, u64)>,
}

/// A stream written to its own file (HLS: one track; DASH: video + audio).
#[derive(Debug, Clone)]
pub struct Track {
    pub parts: Vec<Part>,
    pub path: PathBuf,
}

async fn get_bytes(ctx: &HlsCtx, url: &str, range: Option<(u64, u64)>) -> Result<Vec<u8>> {
    let mut attempt = 0;
    loop {
        let r: Result<Vec<u8>> = async {
            let req = match range {
                Some((a, b)) => ctx.params.get_range(&ctx.client, url, a, Some(b)),
                None => ctx.params.get(&ctx.client, url),
            };
            let resp = tokio::time::timeout(ctx.read_timeout * 4, req.send()).await.map_err(|_| Error::Timeout)??;
            if !resp.status().is_success() {
                return Err(Error::Status(resp.status().as_u16()));
            }
            let body = tokio::time::timeout(ctx.read_timeout * 8, resp.bytes()).await.map_err(|_| Error::Timeout)??;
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

pub async fn fetch_text(ctx: &HlsCtx, url: &str) -> Result<String> {
    Ok(String::from_utf8_lossy(&get_bytes(ctx, url, None).await?).to_string())
}

/// Load and parse a media playlist (following nested master playlists).
async fn media_at(ctx: &HlsCtx, url: &str, max_height: Option<u32>) -> Result<(MediaPlaylist, Option<String>)> {
    let mut url = url.to_string();
    for _ in 0..3 {
        let text = fetch_text(ctx, &url).await?;
        match parse_at(&text, &url)? {
            Playlist::Media(m) => return Ok((m, None)),
            Playlist::Master(vs) => {
                let v = pick_variant(vs, max_height);
                if let Some(a) = v.audio.filter(|a| *a != v.url) {
                    return Ok((Box::pin(media_at(ctx, &v.url, max_height)).await?.0, Some(a)));
                }
                url = v.url;
            }
        }
    }
    Err(Error::Playlist("lồng playlist quá sâu".into()))
}

fn parse_at(text: &str, url: &str) -> Result<Playlist> {
    let base = Url::parse(url).map_err(|e| Error::BadUrl(e.to_string()))?;
    parse(text, &base)
}

/// The best variant, or the best one not taller than `max_height` (the quality picked in
/// the browser); the smallest one when every variant is taller.
pub fn pick_variant(mut vs: Vec<Variant>, max_height: Option<u32>) -> Variant {
    vs.sort_by_key(|v| (v.height(), v.bandwidth));
    if let Some(h) = max_height.filter(|h| *h > 0) {
        if let Some(i) = vs.iter().rposition(|v| v.height() <= h) {
            return vs.swap_remove(i);
        }
        return vs.swap_remove(0);
    }
    vs.pop().unwrap()
}

fn track_of(mut playlist: MediaPlaylist, path: PathBuf) -> Track {
    strip_ads(&mut playlist);
    let mut parts = vec![];
    if let Some(init) = &playlist.init {
        parts.push(Part { url: init.clone(), key: None, seq: 0, range: None });
    }
    parts.extend(playlist.segments.iter().map(|s| Part { url: s.url.clone(), key: s.key.clone(), seq: s.seq, range: None }));
    Track { parts, path }
}

/// HLS playlist -> one track, or video + audio when the master playlist keeps the sound
/// in a separate rendition (`#EXT-X-MEDIA:TYPE=AUDIO`).
pub async fn hls_tracks(ctx: &HlsCtx, part_path: &Path, max_height: Option<u32>) -> Result<Vec<Track>> {
    let (video, audio) = match &ctx.playlist {
        Some(text) => match parse_at(text, &ctx.url)? {
            Playlist::Media(m) => (m, None),
            Playlist::Master(vs) => {
                let v = pick_variant(vs, max_height);
                let (m, _) = media_at(ctx, &v.url, max_height).await?;
                (m, v.audio.filter(|a| *a != v.url))
            }
        },
        None => media_at(ctx, &ctx.url, max_height).await?,
    };
    let Some(audio_url) = audio else {
        return Ok(vec![track_of(video, part_path.to_path_buf())]);
    };
    let (audio, _) = media_at(ctx, &audio_url, None).await?;
    let with = |suffix: &str| {
        let mut p = part_path.as_os_str().to_owned();
        p.push(suffix);
        PathBuf::from(p)
    };
    Ok(vec![track_of(video, with(".v")), track_of(audio, with(".a"))])
}

/// Where a segment comes from: host and directory, without the file name or query.
fn source_of(url: &str) -> String {
    let u = url.split(['?', '#']).next().unwrap_or(url);
    match u.rfind('/') {
        Some(i) => u[..i].to_string(),
        None => u.to_string(),
    }
}

/// Remove ads spliced into the playlist. Ad breaks sit between `#EXT-X-DISCONTINUITY`
/// tags and come from another server or folder than the programme, so a short
/// discontinuity block whose segments all come from elsewhere is dropped.
pub fn strip_ads(p: &mut MediaPlaylist) {
    let mut blocks: Vec<(u32, f64, Vec<String>)> = vec![];
    for s in &p.segments {
        match blocks.last_mut() {
            Some(b) if b.0 == s.disc => {
                b.1 += s.duration;
                b.2.push(source_of(&s.url));
            }
            _ => blocks.push((s.disc, s.duration, vec![source_of(&s.url)])),
        }
    }
    if blocks.len() < 2 {
        return;
    }
    // The programme's source: the one carrying the most playing time.
    let mut by_source: HashMap<String, f64> = HashMap::new();
    for s in &p.segments {
        *by_source.entry(source_of(&s.url)).or_default() += s.duration.max(0.001);
    }
    let Some(main) = by_source.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(k, _)| k.clone()) else { return };
    let total: f64 = by_source.values().sum();
    let ads: Vec<u32> = blocks
        .iter()
        .filter(|(_, dur, srcs)| *dur <= 180.0 && *dur < total * 0.3 && srcs.iter().all(|s| *s != main))
        .map(|b| b.0)
        .collect();
    if !ads.is_empty() {
        p.segments.retain(|s| !ads.contains(&s.disc));
    }
}

/// Some sites disguise MPEG-TS segments as images (a real PNG/JPEG/GIF header in front,
/// or the stream stored in a private PNG chunk, sometimes XOR-ed with a one-byte key)
/// so that free image CDNs host them. Return the transport stream inside, or the data
/// unchanged when it is not such a segment.
pub fn unwrap_segment(data: Vec<u8>) -> Vec<u8> {
    const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
    let is_image = data.starts_with(PNG) || data.starts_with(&[0xFF, 0xD8, 0xFF]) || data.starts_with(b"GIF8") || data.starts_with(b"BM");
    if !is_image {
        return data;
    }
    let ts_at = |d: &[u8], at: usize| -> bool {
        let packets = ((d.len() - at) / 188).min(8);
        packets >= 2 && (0..packets).all(|k| d[at + k * 188] == 0x47)
    };
    // A private PNG chunk holding the stream (plain, or key byte + XOR-ed data).
    if data.starts_with(PNG) {
        let mut p = 8usize;
        while p + 12 <= data.len() {
            let n = u32::from_be_bytes(data[p..p + 4].try_into().unwrap()) as usize;
            let kind = &data[p + 4..p + 8];
            let Some(body) = data.get(p + 8..p + 8 + n) else { break };
            let standard = matches!(kind, b"IHDR" | b"PLTE" | b"IDAT" | b"IEND" | b"iCCP" | b"cICP" | b"eXIf" | b"pHYs" | b"iTXt" | b"tEXt" | b"zTXt" | b"gAMA" | b"cHRM" | b"sRGB" | b"sBIT" | b"bKGD" | b"hIST" | b"tRNS" | b"tIME" | b"sPLT" | b"iDOT");
            if !standard && n >= 188 * 2 {
                if ts_at(body, 0) {
                    return body.to_vec();
                }
                for (skip, key) in [(1usize, body[0]), (0, body[0] ^ 0x47)] {
                    let out: Vec<u8> = body[skip..].iter().map(|b| b ^ key).collect();
                    if ts_at(&out, 0) {
                        return out;
                    }
                }
            }
            p += 12 + n;
        }
    }
    // Stream appended after (or hidden behind) the image header.
    if let Some(at) = (1..data.len().saturating_sub(188 * 2)).find(|&i| data[i] == 0x47 && ts_at(&data, i)) {
        return data[at..].to_vec();
    }
    data
}

/// Stream a whole (possibly big) file into `file` starting at `offset`.
async fn stream_whole(ctx: &HlsCtx, url: &str, file: &std::fs::File, mut offset: u64, shared: &HlsShared) -> Result<u64> {
    let req = if offset > 0 { ctx.params.get_range(&ctx.client, url, offset, None) } else { ctx.params.get(&ctx.client, url) };
    let resp = req.send().await?;
    if !resp.status().is_success() {
        return Err(Error::Status(resp.status().as_u16()));
    }
    if offset > 0 && resp.status() != reqwest::StatusCode::PARTIAL_CONTENT {
        offset = 0;
        file.set_len(0)?;
    }
    let mut s = resp.bytes_stream();
    loop {
        let next = tokio::select! {
            _ = ctx.cancel.cancelled() => return Ok(offset),
            n = tokio::time::timeout(ctx.read_timeout, s.next()) => n.map_err(|_| Error::Timeout)?,
        };
        let Some(chunk) = next else { break };
        let chunk = chunk?;
        ctx.global_limit.acquire(chunk.len()).await;
        write_at(file, &chunk, offset)?;
        offset += chunk.len() as u64;
        shared.received.fetch_add(chunk.len() as u64, Ordering::Relaxed);
        shared.written.fetch_add(chunk.len() as u64, Ordering::Relaxed);
    }
    Ok(offset)
}

/// Download all tracks; parts of a track are fetched in parallel and written in order.
pub async fn run_tracks(ctx: Arc<HlsCtx>, tracks: Vec<Track>, shared: Arc<HlsShared>) -> Result<Outcome> {
    shared.total.store(tracks.iter().map(|t| t.parts.len()).sum(), Ordering::Relaxed);
    {
        let mut st = shared.tracks.lock().unwrap();
        st.resize(tracks.len(), (0, 0));
    }
    let keys: Arc<Mutex<HashMap<String, [u8; 16]>>> = Default::default();
    for (ti, track) in tracks.iter().enumerate() {
        let (mut done, mut offset) = shared.tracks.lock().unwrap()[ti];
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(false).open(&track.path)?;
        if done == 0 {
            offset = 0;
        }
        if done >= track.parts.len() {
            continue;
        }
        // Single unencrypted file (DASH BaseURL): stream it instead of buffering in memory.
        if track.parts.len() == 1 && track.parts[0].key.is_none() && track.parts[0].range.is_none() {
            let resume_at = std::fs::metadata(&track.path).map(|m| m.len()).unwrap_or(0);
            let end = stream_whole(&ctx, &track.parts[0].url, &file, resume_at, &shared).await?;
            shared.tracks.lock().unwrap()[ti] = (0, end);
            if ctx.cancel.is_cancelled() {
                return Ok(Outcome::Cancelled);
            }
            shared.tracks.lock().unwrap()[ti] = (1, end);
            shared.done.fetch_add(1, Ordering::Relaxed);
            continue;
        }
        file.set_len(offset)?;
        let mut results = stream::iter(track.parts.clone().into_iter().skip(done))
            .map(|part| {
                let (ctx, keys) = (ctx.clone(), keys.clone());
                async move {
                    let mut data = unwrap_segment(get_bytes(&ctx, &part.url, part.range).await?);
                    ctx.global_limit.acquire(data.len()).await;
                    if let Some(k) = part.key {
                        let kb = {
                            let mut cache = keys.lock().await;
                            match cache.get(&k.uri) {
                                Some(v) => *v,
                                None => {
                                    let raw = get_bytes(&ctx, &k.uri, None).await?;
                                    let v: [u8; 16] = raw.as_slice().try_into().map_err(|_| Error::Playlist("khóa AES sai độ dài".into()))?;
                                    cache.insert(k.uri.clone(), v);
                                    v
                                }
                            }
                        };
                        let iv = k.iv.unwrap_or_else(|| (part.seq as u128).to_be_bytes());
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
            shared.tracks.lock().unwrap()[ti] = (done, offset);
            shared.received.fetch_add(data.len() as u64, Ordering::Relaxed);
            shared.written.fetch_add(data.len() as u64, Ordering::Relaxed);
            shared.done.fetch_add(1, Ordering::Relaxed);
        }
        file.sync_all()?;
    }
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
    remux_many(ffmpeg, &[input], output).await
}

/// Mux one or more inputs (e.g. DASH video + audio) into `output` without re-encoding.
pub async fn remux_many(ffmpeg: &Path, inputs: &[&Path], output: &Path) -> Result<()> {
    let mut cmd = tokio::process::Command::new(ffmpeg);
    cmd.args(["-y", "-loglevel", "error"]);
    for i in inputs {
        cmd.arg("-i").arg(i);
    }
    // Only picture and sound: subtitle/data streams (WebVTT, ID3, KLV) do not fit in MP4.
    // With several inputs the first gives the picture and the others the sound.
    for n in 0..inputs.len() {
        let only_one = inputs.len() == 1;
        if n == 0 {
            cmd.args(["-map", "0:v?"]);
        }
        if only_one || n > 0 {
            cmd.args(["-map", &format!("{n}:a?")]);
        }
    }
    cmd.args(["-c", "copy"]);
    cmd.arg(output);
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
        assert_eq!(v[1].height(), 720);
        assert_eq!(v[1].audio, None);
    }

    #[test]
    fn master_with_separate_audio() {
        // FPT Play style: audio rendition, subtitles, I-frame playlists.
        let base = Url::parse("https://cdn.example/H264/master.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID=\"audio\",LANGUAGE=\"und\",DEFAULT=YES,URI=\"audio/und/media.m3u8\"\n#EXT-X-MEDIA:TYPE=SUBTITLES,GROUP-ID=\"subs\",LANGUAGE=\"vi\",URI=\"subtitles/vi/media.m3u8\"\n#EXT-X-STREAM-INF:AUDIO=\"audio\",SUBTITLES=\"subs\",BANDWIDTH=513012,RESOLUTION=640x360\nvideo/1/media.m3u8\n#EXT-X-STREAM-INF:AUDIO=\"audio\",BANDWIDTH=3489626,RESOLUTION=1280x720\nvideo/3/media.m3u8\n#EXT-X-STREAM-INF:AUDIO=\"audio\",BANDWIDTH=5538400,RESOLUTION=1920x1080\nvideo/4/media.m3u8\n#EXT-X-I-FRAME-STREAM-INF:BANDWIDTH=64793,RESOLUTION=640x360,URI=\"video/1/iframes.m3u8\"\n";
        let Playlist::Master(v) = parse(text, &base).unwrap() else { panic!() };
        assert_eq!(v.len(), 3);
        assert!(v.iter().all(|x| x.audio.as_deref() == Some("https://cdn.example/H264/audio/und/media.m3u8")));
        assert_eq!(pick_variant(v.clone(), None).url, "https://cdn.example/H264/video/4/media.m3u8");
        assert_eq!(pick_variant(v.clone(), Some(720)).url, "https://cdn.example/H264/video/3/media.m3u8");
        assert_eq!(pick_variant(v.clone(), Some(480)).url, "https://cdn.example/H264/video/1/media.m3u8");
        assert_eq!(pick_variant(v, Some(144)).url, "https://cdn.example/H264/video/1/media.m3u8");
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
    fn strips_spliced_ads() {
        let text = "#EXTM3U\n#EXTINF:5,\nhttps://ads.example/x/ad0.ts\n#EXTINF:5,\nhttps://ads.example/x/ad1.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:10,\nhttps://cdn.example/v/s0.ts\n#EXTINF:10,\nhttps://cdn.example/v/s1.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:6,\nhttps://ads.example/x/ad2.ts\n#EXT-X-DISCONTINUITY\n#EXTINF:10,\nhttps://cdn.example/v/s2.ts\n#EXT-X-ENDLIST\n";
        let Playlist::Media(mut m) = parse(text, &Url::parse("https://cdn.example/v/index.m3u8").unwrap()).unwrap() else { panic!() };
        assert_eq!(m.segments[3].disc, 1);
        strip_ads(&mut m);
        let urls: Vec<&str> = m.segments.iter().map(|s| s.url.as_str()).collect();
        assert_eq!(urls, ["https://cdn.example/v/s0.ts", "https://cdn.example/v/s1.ts", "https://cdn.example/v/s2.ts"]);
        // A plain playlist (no discontinuities) is left alone.
        let Playlist::Media(mut m) = parse("#EXTM3U\n#EXTINF:4,\na.ts\n#EXTINF:4,\nb.ts\n", &Url::parse("https://x.example/p/i.m3u8").unwrap()).unwrap() else { panic!() };
        strip_ads(&mut m);
        assert_eq!(m.segments.len(), 2);
    }

    #[test]
    fn unwraps_image_disguised_segments() {
        let mut ts = vec![];
        for i in 0..4u8 {
            ts.push(0x47);
            ts.extend(std::iter::repeat(i).take(187));
        }
        let png_head = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x06\x00\x00\x00\x00\x00\x00\x00";
        // Raw stream after a fake header.
        let mut a = png_head.to_vec();
        a.extend(&ts);
        assert_eq!(unwrap_segment(a), ts);
        // Private chunk: key byte + XOR-ed stream (seen on hls.js sites hosting on image CDNs).
        let key = 0xf0u8;
        let mut body = vec![key];
        body.extend(ts.iter().map(|b| b ^ key));
        let mut b = png_head.to_vec();
        b.extend((body.len() as u32).to_be_bytes());
        b.extend(b"tsXd");
        b.extend(&body);
        b.extend([0, 0, 0, 0]);
        b.extend(b"IEND\xaeB`\x82");
        assert_eq!(unwrap_segment(b), ts);
        // Real transport streams and other data pass through untouched.
        assert_eq!(unwrap_segment(ts.clone()), ts);
        assert_eq!(unwrap_segment(b"hello".to_vec()), b"hello");
    }

    #[test]
    fn rejects_drm() {
        let base = Url::parse("https://a/b.m3u8").unwrap();
        let text = "#EXTM3U\n#EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"skd://x\"\n#EXTINF:4,\na.ts\n";
        assert!(parse(text, &base).is_err());
    }
}
