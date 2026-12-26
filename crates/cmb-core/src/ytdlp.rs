//! YouTube (and other video pages) through yt-dlp.
//!
//! YouTube no longer exposes plain stream URLs to the browser (SABR streaming), so a
//! video page is handed to yt-dlp. CMBCore keeps its own copy in `<data>\tools`,
//! downloads it on first use and updates it in the background (`yt-dlp -U`).

use crate::error::{Error, Result};
use crate::settings::data_dir;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::{Duration, SystemTime};
use tokio::io::{AsyncBufReadExt, BufReader};
use tokio_util::sync::CancellationToken;

const RELEASE_URL: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp.exe";
/// Run `yt-dlp -U` at most this often.
const UPDATE_EVERY: Duration = Duration::from_secs(24 * 3600);
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Serialises downloads/updates of the managed copy.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn tools_dir() -> PathBuf {
    data_dir().join("tools")
}

pub fn managed_path() -> PathBuf {
    tools_dir().join("yt-dlp.exe")
}

fn stamp_path() -> PathBuf {
    tools_dir().join("yt-dlp.checked")
}

fn on_path(exe: &str) -> Option<PathBuf> {
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join(exe)).find(|p| p.exists()))
}

fn configured(path: &str) -> Option<PathBuf> {
    (!path.trim().is_empty() && Path::new(path.trim()).exists()).then(|| PathBuf::from(path.trim()))
}

/// Locate yt-dlp without downloading: setting, managed copy, next to our exe, PATH.
pub fn find(configured_path: &str) -> Option<PathBuf> {
    if let Some(p) = configured(configured_path) {
        return Some(p);
    }
    let m = managed_path();
    if m.exists() {
        return Some(m);
    }
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.with_file_name("yt-dlp.exe");
        if p.exists() {
            return Some(p);
        }
    }
    on_path("yt-dlp.exe")
}

fn command(exe: &Path) -> tokio::process::Command {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.env("PYTHONIOENCODING", "utf-8").env("PYTHONUTF8", "1").stdin(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

async fn download_managed(client: &reqwest::Client) -> Result<PathBuf> {
    let dir = tools_dir();
    std::fs::create_dir_all(&dir)?;
    tracing::info!("yt-dlp: downloading {RELEASE_URL}");
    let resp = client.get(RELEASE_URL).send().await?;
    if !resp.status().is_success() {
        return Err(Error::Status(resp.status().as_u16()));
    }
    let bytes = resp.bytes().await?;
    if bytes.len() < 1_000_000 || &bytes[..2] != b"MZ" {
        return Err(Error::Other("Tải yt-dlp không thành công (tập tin không hợp lệ)".into()));
    }
    let tmp = dir.join("yt-dlp.exe.download");
    std::fs::write(&tmp, &bytes)?;
    let dest = managed_path();
    std::fs::rename(&tmp, &dest)?;
    let _ = std::fs::write(stamp_path(), b"");
    Ok(dest)
}

async fn self_update(exe: &Path) -> Result<()> {
    tracing::info!("yt-dlp: checking for updates");
    let out = command(exe).args(["-U", "--no-color"]).output().await?;
    let text = String::from_utf8_lossy(&out.stdout).trim().to_string();
    let _ = std::fs::write(stamp_path(), b"");
    if out.status.success() {
        tracing::info!("yt-dlp: {}", text.lines().last().unwrap_or(""));
        Ok(())
    } else {
        Err(Error::Other(format!("yt-dlp -U: {} {}", text, String::from_utf8_lossy(&out.stderr).trim())))
    }
}

fn update_due() -> bool {
    std::fs::metadata(stamp_path())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .map_or(true, |age| age >= UPDATE_EVERY)
}

/// The yt-dlp to use. With no path configured, the managed copy is downloaded when
/// missing and updated when `force_update` is set or the last check is a day old.
pub async fn ensure(client: &reqwest::Client, configured_path: &str, force_update: bool) -> Result<PathBuf> {
    if let Some(p) = configured(configured_path) {
        return Ok(p);
    }
    let _guard = LOCK.lock().await;
    let managed = managed_path();
    if !managed.exists() {
        return match download_managed(client).await {
            Ok(p) => Ok(p),
            Err(e) => {
                tracing::warn!("yt-dlp: {e}");
                find(configured_path).ok_or_else(|| Error::Other(format!("Không tải được yt-dlp (cần để tải video YouTube): {e}")))
            }
        };
    }
    if force_update || update_due() {
        if let Err(e) = self_update(&managed).await {
            tracing::warn!("{e}");
        }
    }
    Ok(managed)
}

/// Progress line printed through `--progress-template`.
#[derive(Debug, Clone, PartialEq)]
pub struct Progress {
    pub format_id: String,
    pub downloaded: u64,
    pub total: Option<u64>,
    pub speed: f64,
}

const TEMPLATE: &str = "download:CMB|%(progress.downloaded_bytes)s|%(progress.total_bytes)s|%(progress.total_bytes_estimate)s|%(progress.speed)s|%(info.format_id)s";

pub fn parse_progress(line: &str) -> Option<Progress> {
    let rest = line.trim().strip_prefix("CMB|")?;
    let f: Vec<&str> = rest.split('|').collect();
    if f.len() < 5 {
        return None;
    }
    let num = |s: &str| s.parse::<f64>().ok().filter(|v| v.is_finite() && *v >= 0.0);
    Some(Progress {
        downloaded: num(f[0])? as u64,
        total: num(f[1]).or_else(|| num(f[2])).map(|v| v as u64),
        speed: num(f[3]).unwrap_or(0.0),
        format_id: f[4].to_string(),
    })
}

/// What a yt-dlp run should do.
pub struct Job<'a> {
    pub exe: &'a Path,
    pub url: &'a str,
    pub format: &'a str,
    /// Final file path; its extension decides between a merged video and audio only.
    pub output: &'a Path,
    pub ffmpeg: Option<&'a Path>,
    /// Bytes per second, 0 = unlimited.
    pub rate_limit: u64,
    pub opts: Opts,
}

pub enum Event {
    Progress(Progress),
    /// Reading the video page / solving challenges.
    Extracting,
    /// The site asks to wait this many seconds before downloading.
    Waiting(u64),
    /// A new stream starts: (index from 1, number of streams).
    Stream(usize, usize),
    /// Merging / fixing the container.
    Postprocessing,
}

/// "[info] id: Downloading 1 format(s): 401+140" -> 2
fn stream_count(line: &str) -> Option<usize> {
    let rest = line.split("format(s):").nth(1)?;
    Some(rest.trim().split('+').count())
}

/// "[download] Sleeping 6.00 seconds as required by the site..." -> 6
fn sleep_secs(line: &str) -> Option<u64> {
    let rest = line.split("Sleeping ").nth(1)?;
    rest.split_whitespace().next()?.parse::<f64>().ok().map(|s| s.ceil() as u64)
}

fn audio_only(path: &Path) -> bool {
    matches!(
        path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase).as_deref(),
        Some("m4a" | "mp3" | "opus" | "ogg" | "aac" | "wav" | "flac")
    )
}

/// Options shared by every yt-dlp call of a download.
#[derive(Debug, Clone, Default)]
pub struct Opts {
    pub proxy: Option<String>,
    /// Netscape cookie file with the page's cookies (sites that need a login).
    pub cookies: Option<PathBuf>,
}

/// Write the browser's `Cookie` header for `page_url` as a Netscape cookie file.
pub fn write_cookie_file(page_url: &str, header: &str, path: &Path) -> Result<()> {
    let host = url::Url::parse(page_url).ok().and_then(|u| u.host_str().map(str::to_string)).unwrap_or_default();
    let domain = host.strip_prefix("www.").unwrap_or(&host);
    let expires = chrono::Utc::now().timestamp() + 86400;
    let mut out = String::from("# Netscape HTTP Cookie File\n");
    for pair in header.split(';') {
        if let Some((k, v)) = pair.trim().split_once('=') {
            if !k.is_empty() {
                out.push_str(&format!(".{domain}\tTRUE\t/\tTRUE\t{expires}\t{k}\t{v}\n"));
            }
        }
    }
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d)?;
    }
    std::fs::write(path, out)?;
    Ok(())
}

fn common_args(opts: &Opts) -> Vec<String> {
    let mut a: Vec<String> = ["--no-color", "--no-playlist", "--no-warnings", "--no-update"].iter().map(|s| s.to_string()).collect();
    if let Some(p) = &opts.proxy {
        a.extend(["--proxy".into(), p.clone()]);
    }
    if let Some(c) = &opts.cookies {
        a.extend(["--cookies".into(), c.to_string_lossy().into_owned()]);
    }
    // yt-dlp only enables deno by default; node works as well.
    if on_path("deno.exe").is_none() {
        if let Some(node) = on_path("node.exe") {
            a.extend(["--js-runtimes".into(), format!("node:{}", node.display())]);
        }
    }
    a
}

/// A stream picked by the format selector, with a direct address.
#[derive(Debug, Clone, PartialEq)]
pub struct Stream {
    pub format_id: String,
    pub url: String,
    /// "https", "http", "m3u8_native", "http_dash_segments", ...
    pub protocol: String,
    pub headers: Vec<(String, String)>,
    pub audio_only: bool,
    /// Container of the stream ("mp4", "webm", "m4a"...).
    pub ext: String,
    /// Unix time from which the address is valid (YouTube answers 403 before that).
    pub available_at: Option<i64>,
    /// Request size yt-dlp itself would use (`downloader_options.http_chunk_size`).
    pub chunk_size: Option<u64>,
}

impl Stream {
    /// Plain HTTP(S) file: CMBCore's own multi-connection engine can fetch it.
    pub fn is_direct(&self) -> bool {
        matches!(self.protocol.as_str(), "https" | "http") && !self.url.is_empty()
    }
}

/// Streams of `yt-dlp -J` output: `requested_formats` (video + audio) or the single format.
pub fn parse_streams(info: &serde_json::Value) -> Vec<Stream> {
    let one = |f: &serde_json::Value| Stream {
        format_id: f["format_id"].as_str().unwrap_or_default().to_string(),
        url: f["url"].as_str().unwrap_or_default().to_string(),
        protocol: f["protocol"].as_str().unwrap_or_default().to_string(),
        headers: f["http_headers"]
            .as_object()
            .map(|h| h.iter().filter_map(|(k, v)| Some((k.clone(), v.as_str()?.to_string()))).collect())
            .unwrap_or_default(),
        audio_only: f["vcodec"].as_str() == Some("none"),
        ext: f["ext"].as_str().unwrap_or_default().to_string(),
        available_at: f["available_at"].as_i64().or_else(|| f["available_at"].as_f64().map(|v| v.ceil() as i64)),
        chunk_size: f["downloader_options"]["http_chunk_size"].as_u64().filter(|v| *v > 0),
    };
    match info["requested_formats"].as_array() {
        Some(list) if !list.is_empty() => list.iter().map(one).collect(),
        _ if info["url"].is_string() => vec![one(info)],
        _ => vec![],
    }
}

/// Ask yt-dlp which streams the format selector picks (no download). `Ok(None)` = cancelled.
pub async fn resolve(exe: &Path, url: &str, format: &str, opts: &Opts, cancel: &CancellationToken) -> Result<Option<Vec<Stream>>> {
    let mut cmd = command(exe);
    cmd.args(common_args(opts)).args(["-J", "-f", format, "--", url]).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    let child = cmd.spawn()?;
    let pid = child.id();
    let out = tokio::select! {
        _ = cancel.cancelled() => {
            if let Some(pid) = pid { kill_pid(pid).await; }
            return Ok(None);
        }
        o = child.wait_with_output() => o?,
    };
    if !out.status.success() {
        let err = String::from_utf8_lossy(&out.stderr);
        let msg = err.lines().filter(|l| l.starts_with("ERROR:")).last().unwrap_or(err.trim()).trim_start_matches("ERROR:").trim().to_string();
        return Err(Error::Other(format!("yt-dlp: {msg}")));
    }
    let info: serde_json::Value = serde_json::from_slice(&out.stdout).map_err(|e| Error::Other(format!("yt-dlp: {e}")))?;
    Ok(Some(parse_streams(&info)))
}

pub fn args(job: &Job) -> Vec<String> {
    let mut a = common_args(&job.opts);
    a.extend(["--newline", "--no-mtime", "--continue", "--concurrent-fragments", "4"].iter().map(|s| s.to_string()));
    a.extend(["--progress-template".into(), TEMPLATE.into()]);
    a.extend(["-f".into(), job.format.to_string()]);
    if !audio_only(job.output) {
        let ext = job.output.extension().and_then(|e| e.to_str()).unwrap_or("mp4").to_ascii_lowercase();
        let ext = if ["mp4", "mkv", "webm", "mov"].contains(&ext.as_str()) { ext } else { "mp4".into() };
        a.extend(["--merge-output-format".into(), ext]);
    }
    if let Some(ff) = job.ffmpeg {
        a.extend(["--ffmpeg-location".into(), ff.to_string_lossy().into_owned()]);
    }
    if job.rate_limit > 0 {
        a.extend(["--limit-rate".into(), job.rate_limit.to_string()]);
    }
    // `-o` is a template: escape `%`.
    a.extend(["-o".into(), job.output.to_string_lossy().replace('%', "%%")]);
    a.push("--".into());
    a.push(job.url.to_string());
    a
}

/// Kill a process and its children (the onefile yt-dlp.exe runs Python in a child process).
async fn kill_pid(pid: u32) {
    let mut k = tokio::process::Command::new("taskkill");
    k.args(["/T", "/F", "/PID", &pid.to_string()]).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    k.creation_flags(CREATE_NO_WINDOW);
    let _ = k.status().await;
}

async fn kill_tree(child: &mut tokio::process::Child) {
    if let Some(pid) = child.id() {
        kill_pid(pid).await;
    }
    let _ = child.kill().await;
}

/// Run yt-dlp. `Ok(false)` = cancelled (partial files are kept for resuming).
pub async fn run(job: &Job<'_>, cancel: &CancellationToken, mut on_event: impl FnMut(Event)) -> Result<bool> {
    let mut child = command(job.exe).args(args(job)).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true).spawn()?;
    let mut out = BufReader::new(child.stdout.take().unwrap()).lines();
    let mut err = BufReader::new(child.stderr.take().unwrap()).lines();
    let mut errors: Vec<String> = vec![];
    let (mut out_open, mut err_open) = (true, true);
    let (mut streams, mut current) = (1usize, 0usize);
    on_event(Event::Extracting);
    while out_open || err_open {
        tokio::select! {
            _ = cancel.cancelled() => {
                kill_tree(&mut child).await;
                return Ok(false);
            }
            l = out.next_line(), if out_open => match l {
                Ok(Some(l)) => {
                    if let Some(p) = parse_progress(&l) {
                        on_event(Event::Progress(p));
                    } else if let Some(n) = l.starts_with("[info]").then(|| stream_count(&l)).flatten() {
                        streams = n;
                    } else if let Some(s) = sleep_secs(&l) {
                        on_event(Event::Waiting(s));
                    } else if l.starts_with("[download] Destination:") || l.contains("has already been downloaded") {
                        current += 1;
                        on_event(Event::Stream(current.min(streams), streams));
                    } else if l.starts_with("[Merger]") || l.starts_with("[Fixup") || l.starts_with("[ExtractAudio]") || l.starts_with("[VideoConvertor]") {
                        on_event(Event::Postprocessing);
                    }
                }
                _ => out_open = false,
            },
            l = err.next_line(), if err_open => match l {
                Ok(Some(l)) => {
                    if l.starts_with("ERROR:") {
                        errors.push(l.trim_start_matches("ERROR:").trim().to_string());
                    }
                }
                _ => err_open = false,
            },
        }
    }
    let status = tokio::select! {
        _ = cancel.cancelled() => { kill_tree(&mut child).await; return Ok(false); }
        s = child.wait() => s?,
    };
    if status.success() && job.output.exists() {
        return Ok(true);
    }
    let msg = errors.pop().unwrap_or_else(|| format!("yt-dlp kết thúc với mã {}", status.code().unwrap_or(-1)));
    Err(Error::Other(format!("yt-dlp: {msg}")))
}

pub fn is_youtube(url: &str) -> bool {
    let host = url::Url::parse(url).ok().and_then(|u| u.host_str().map(str::to_ascii_lowercase)).unwrap_or_default();
    ["youtube.com", "youtube-nocookie.com", "youtu.be"].iter().any(|d| host == *d || host.strip_suffix(d).is_some_and(|h| h.ends_with('.')))
}

/// "Sign in to confirm you're not a bot": the anonymous visitor is refused, not the video.
/// (The apostrophe is left out: yt-dlp prints it in the console's code page.)
pub fn is_bot_check(err: &Error) -> bool {
    err.to_string().to_ascii_lowercase().contains("not a bot")
}

pub const BOT_CHECK_OFF: &str = "YouTube đang chặn tải vì nghi là bot. Hãy thử lại sau, hoặc bật tùy chọn dùng phiên YouTube của trình duyệt trong Tùy chọn → Chung, xóa lượt tải này rồi tải lại từ trình duyệt.";
pub const BOT_CHECK_NO_SESSION: &str = "YouTube đang chặn tải vì nghi là bot và lượt tải này không có phiên YouTube. Hãy xóa lượt tải này rồi tải lại từ trình duyệt.";
pub const BOT_CHECK_REFUSED: &str = "YouTube vẫn chặn tải dù đã dùng phiên của trình duyệt. Hãy kiểm tra video có phát được trên trình duyệt không, rồi thử lại sau.";

/// Errors that a newer yt-dlp is likely to fix (YouTube changed something).
pub fn needs_update(err: &Error) -> bool {
    if is_bot_check(err) {
        return false;
    }
    let m = err.to_string().to_ascii_lowercase();
    ["403", "unable to extract", "sign in to confirm", "precondition", "nsig", "signature", "no video formats", "requested format is not available", "player"]
        .iter()
        .any(|k| m.contains(k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_progress_lines() {
        let p = parse_progress("CMB|30660858|30767611|NA|6145701.36|258").unwrap();
        assert_eq!(p, Progress { format_id: "258".into(), downloaded: 30660858, total: Some(30767611), speed: 6145701.36 });
        let p = parse_progress("CMB|1024|NA|2048.0|NA|137").unwrap();
        assert_eq!((p.total, p.speed), (Some(2048), 0.0));
        assert!(parse_progress("[download] 10%").is_none());
    }

    #[test]
    fn cookie_file_format() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("c.txt");
        write_cookie_file("https://www.facebook.com/watch/?v=1", "c_user=42; xs=a=b", &p).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "# Netscape HTTP Cookie File");
        assert!(lines[1].starts_with(".facebook.com\tTRUE\t/\tTRUE\t") && lines[1].ends_with("\tc_user\t42"));
        assert!(lines[2].ends_with("\txs\ta=b"));
    }

    #[test]
    fn recognises_youtube_and_its_bot_check() {
        for u in ["https://www.youtube.com/watch?v=x", "https://youtu.be/x", "https://music.youtube.com/x", "https://www.youtube-nocookie.com/embed/x"] {
            assert!(is_youtube(u), "{u}");
        }
        for u in ["https://notyoutube.com/x", "https://youtube.com.evil.test/x", "https://vimeo.com/youtube.com"] {
            assert!(!is_youtube(u), "{u}");
        }
        let bot = Error::Other("yt-dlp: [youtube] x: Sign in to confirm you\u{fffd}re not a bot.".into());
        assert!(is_bot_check(&bot) && !needs_update(&bot));
        let age = Error::Other("yt-dlp: [youtube] x: Sign in to confirm your age.".into());
        assert!(!is_bot_check(&age) && needs_update(&age));
    }

    #[test]
    fn parses_stage_lines() {
        assert_eq!(stream_count("[info] la2oJJo90UU: Downloading 1 format(s): 401+140"), Some(2));
        assert_eq!(stream_count("[info] x: Downloading 1 format(s): 18"), Some(1));
        assert_eq!(sleep_secs("[download] Sleeping 6.00 seconds as required by the site..."), Some(6));
    }

    #[test]
    fn parses_resolved_streams() {
        let j: serde_json::Value = serde_json::from_str(r#"{"requested_formats":[
            {"format_id":"401","url":"https://g/v","protocol":"https","vcodec":"av01","http_headers":{"User-Agent":"UA"},
             "available_at":1797049434,"downloader_options":{"http_chunk_size":10485760}},
            {"format_id":"140","url":"https://g/a","protocol":"https","vcodec":"none","http_headers":{}}]}"#).unwrap();
        let s = parse_streams(&j);
        assert_eq!(s.len(), 2);
        assert!(s[0].is_direct() && !s[0].audio_only && s[1].audio_only);
        assert_eq!(s[0].headers, vec![("User-Agent".to_string(), "UA".to_string())]);
        assert_eq!((s[0].available_at, s[0].chunk_size), (Some(1797049434), Some(10485760)));
        assert_eq!((s[1].available_at, s[1].chunk_size), (None, None));
        let one: serde_json::Value = serde_json::from_str(r#"{"format_id":"96","url":"https://m/x.m3u8","protocol":"m3u8_native","vcodec":"avc1"}"#).unwrap();
        let s = parse_streams(&one);
        assert_eq!(s.len(), 1);
        assert!(!s[0].is_direct());
    }

    #[test]
    fn builds_arguments() {
        let job = Job {
            exe: Path::new("yt-dlp.exe"),
            url: "https://www.youtube.com/watch?v=x",
            format: "bv*[height<=720]+ba",
            output: Path::new("C:\\d\\100% video.mp4"),
            ffmpeg: None,
            rate_limit: 0,
            opts: Opts { proxy: None, cookies: Some("C:\\t\\c.txt".into()) },
        };
        let a = args(&job);
        assert!(a.windows(2).any(|w| w[0] == "--merge-output-format" && w[1] == "mp4"));
        assert!(a.windows(2).any(|w| w[0] == "-o" && w[1] == "C:\\d\\100%% video.mp4"));
        assert_eq!(a.last().unwrap(), "https://www.youtube.com/watch?v=x");
        assert!(a.windows(2).any(|w| w[0] == "--cookies" && w[1] == "C:\\t\\c.txt"));
        let audio = Job { output: Path::new("C:\\d\\a.m4a"), ..job };
        assert!(!args(&audio).iter().any(|s| s == "--merge-output-format"));
    }
}
