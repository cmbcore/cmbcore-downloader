//! Background services: engine events -> UI, browser pipe, scheduler, clipboard monitor.

use crate::{windows, AppState};
use cmb_core::{AddRequest, DownloadKind, Event, FreshLink, Settings};
use cmb_proto::{DownloadRequest, ExtConfig, ToApp, ToExt};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast::error::RecvError;

pub fn start(app: &AppHandle) {
    app.state::<AppState>().mgr.remove_leftover_cookie_files();
    forward_events(app.clone());
    pipe_server(app.clone());
    scheduler(app.clone());
    clipboard_monitor(app.clone());
    // Fetch or update yt-dlp in the background (YouTube downloads).
    let mgr = app.state::<AppState>().mgr.clone();
    // Then ffmpeg (merging video + audio), when none is installed.
    tauri::async_runtime::spawn(async move {
        mgr.prepare_ytdlp().await;
        mgr.prepare_ffmpeg().await;
    });
}

pub fn ext_config(app: &AppHandle) -> ExtConfig {
    let state = app.state::<AppState>();
    let s = state.mgr.settings();
    ExtConfig {
        enabled: s.capture_enabled,
        capture_exts: s.ext_list(),
        min_size: s.min_capture_kb * 1024,
        blacklist: s.blacklist.clone(),
        skip_key: "alt".into(),
        app_version: env!("CARGO_PKG_VERSION").into(),
        show_video_button: s.show_video_button,
        capture_all: state.mgr.refresh_target().is_some(),
        skip_urls: s.skip_urls.clone(),
        youtube_session: s.youtube_session,
    }
}

/// Send the current capture settings to every connected browser.
pub fn push_config(app: &AppHandle) {
    let cfg = ext_config(app);
    let _ = app.state::<AppState>().push.send(ToExt::Config(cfg));
}

fn forward_events(app: AppHandle) {
    let mut rx = app.state::<AppState>().mgr.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            let ev = match rx.recv().await {
                Ok(ev) => ev,
                Err(RecvError::Lagged(_)) => continue,
                Err(RecvError::Closed) => break,
            };
            let _ = app.emit("dl", &ev);
            match ev {
                Event::Completed { id } => {
                    windows::on_completed(&app, id);
                    after_complete(&app, id);
                }
                Event::Failed { id, ref error } => {
                    let s = app.state::<AppState>().mgr.settings();
                    if s.sound_enabled {
                        crate::notify::sound(crate::notify::Sound::Failed);
                    }
                    if s.notify_enabled && !s.show_complete_dialog {
                        let name = app.state::<AppState>().mgr.task(id).map(|t| t.file_name).unwrap_or_default();
                        crate::notify::toast(&app, "Tải về bị lỗi", &format!("{name}\n{error}"));
                    }
                }
                Event::LinkExpired { id, .. } => windows::open_refresh(&app, id),
                Event::LinkRefreshed { .. } => push_config(&app),
                Event::Settings { ref settings } => {
                    push_config(&app);
                    if settings.language != crate::i18n::lang() {
                        crate::i18n::set_lang(&settings.language);
                        crate::menu::relabel(&app);
                    }
                }
                Event::QueueDone { id } => on_queue_done(&app, &id),
                _ => {}
            }
        }
    });
}

/// Sound, notification and virus scan after a download completes.
fn after_complete(app: &AppHandle, id: u64) {
    let state = app.state::<AppState>();
    let s = state.mgr.settings();
    let Some(t) = state.mgr.task(id) else { return };
    if s.sound_enabled {
        crate::notify::sound(crate::notify::Sound::Completed);
    }
    if s.notify_enabled && !s.show_complete_dialog {
        crate::notify::toast(app, "Đã tải xong", &t.file_name);
    }
    if s.scan_enabled && !s.scan_program.trim().is_empty() {
        let path = t.final_path().to_string_lossy().to_string();
        let args = split_args(&s.scan_args.replace("%f", &path));
        let mut cmd = std::process::Command::new(s.scan_program.trim());
        cmd.args(&args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        if let Err(e) = cmd.spawn() {
            tracing::error!("virus scan {}: {e}", s.scan_program);
        }
    }
}

/// Split a command line on spaces, keeping "quoted parts" together.
pub fn split_args(s: &str) -> Vec<String> {
    let (mut out, mut cur, mut quoted) = (vec![], String::new(), false);
    for c in s.chars() {
        match c {
            '"' => quoted = !quoted,
            ' ' if !quoted => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn on_queue_done(app: &AppHandle, id: &str) {
    let s = app.state::<AppState>().mgr.settings();
    let Some(q) = s.queue(id) else { return };
    if s.sound_enabled {
        crate::notify::sound(crate::notify::Sound::QueueDone);
    }
    if s.notify_enabled {
        crate::notify::toast(app, "Hàng đợi đã xong", &crate::i18n::tr(&format!("{} đã tải xong.", crate::i18n::tr(&q.name))));
    }
    let action = q.on_done.clone();
    match action.as_str() {
        "exit" => app.exit(0),
        "shutdown" => run_hidden("shutdown", &["/s", "/t", "60", "/c", &crate::i18n::tr("CMBCore Downloader: hàng đợi đã tải xong. Máy sẽ tắt sau 60 giây (shutdown /a để hủy).")]),
        "hibernate" => run_hidden("shutdown", &["/h"]),
        "sleep" => run_hidden("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        _ => {}
    }
}

pub fn run_hidden(program: &str, args: &[&str]) {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    if let Err(e) = cmd.spawn() {
        tracing::error!("{program}: {e}");
    }
}

/// Open a file or URL with its default program. ShellExecuteW keeps Unicode names
/// intact (`rundll32 url.dll,FileProtocolHandler` is ANSI and fails on "Sống ...").
pub fn shell_open(target: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        let wide = |s: &str| s.encode_utf16().chain(std::iter::once(0)).collect::<Vec<u16>>();
        let (verb, file) = (wide("open"), wide(target));
        let r = unsafe { ShellExecuteW(std::ptr::null_mut(), verb.as_ptr(), file.as_ptr(), std::ptr::null(), std::ptr::null(), SW_SHOWNORMAL) };
        // Values above 32 mean success.
        if r as isize <= 32 {
            return Err(format!("Không mở được {target} (mã {})", r as isize));
        }
    }
    Ok(())
}

/// Open a web page in the default browser.
pub fn open_url(url: &str) {
    if let Err(e) = shell_open(url) {
        tracing::error!("{e}");
    }
}

fn kind_of(req: &DownloadRequest) -> DownloadKind {
    match req.kind.as_deref() {
        Some("hls") => DownloadKind::Hls,
        Some("dash") => DownloadKind::Dash,
        Some("ytdlp") => DownloadKind::Ytdlp,
        _ => DownloadKind::File,
    }
}

pub fn add_request_from(req: &DownloadRequest, start: bool) -> AddRequest {
    AddRequest {
        url: req.url.clone(),
        kind: kind_of(req),
        file_name: req.filename.clone(),
        referer: req.referer.clone(),
        cookies: req.cookies.clone(),
        user_agent: req.user_agent.clone(),
        headers: req.headers.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        size: req.size,
        mime: req.mime.clone(),
        format: req.format.clone(),
        playlist: req.playlist.clone(),
        start,
        ..Default::default()
    }
}

/// A download arrived from the browser.
pub fn handle_browser_download(app: &AppHandle, req: DownloadRequest) -> bool {
    let state = app.state::<AppState>();
    // 1. An expired download is waiting for a fresh link: take it over.
    if state.mgr.refresh_target().is_some() && kind_of(&req) == DownloadKind::File {
        let link = FreshLink {
            url: req.url.clone(),
            file_name: req.filename.clone(),
            size: req.size,
            referer: req.referer.clone(),
            cookies: req.cookies.clone(),
            user_agent: req.user_agent.clone(),
        };
        if let Some(t) = state.mgr.apply_refresh(&link) {
            tracing::info!("refreshed address of {}", t.file_name);
            if state.mgr.settings().show_progress_dialog {
                windows::open_progress(app, t.id);
            }
            return true;
        }
    }
    // 2. Normal capture.
    if req.silent || !state.mgr.settings().show_start_dialog {
        match state.mgr.add(add_request_from(&req, true)) {
            Ok(t) => {
                if state.mgr.settings().show_progress_dialog {
                    windows::open_progress(app, t.id);
                }
            }
            Err(e) => tracing::error!("add: {e}"),
        }
    } else {
        windows::open_file_info(app, req);
    }
    true
}

fn pipe_server(app: AppHandle) {
    let push = app.state::<AppState>().push.clone();
    tauri::async_runtime::spawn(async move {
        let h = app.clone();
        let res = cmb_ipc::serve(
            move |msg| {
                let app = h.clone();
                async move {
                    match msg {
                        ToApp::Hello { browser, ext_version } => {
                            tracing::info!("browser connected: {browser} ext {ext_version}");
                            vec![ToExt::Config(ext_config(&app))]
                        }
                        ToApp::Ping => vec![ToExt::Pong],
                        ToApp::Download(req) => {
                            let ok = handle_browser_download(&app, req);
                            vec![ToExt::Ack { accepted: ok }]
                        }
                        ToApp::Grab { url, cookies } => {
                            windows::open_grabber_with(&app, &url, cookies.as_deref());
                            vec![ToExt::Ack { accepted: true }]
                        }
                        ToApp::DownloadMany { items, referer } => {
                            windows::open_batch(&app, items, referer, "links");
                            vec![ToExt::Ack { accepted: true }]
                        }
                    }
                }
            },
            push,
        )
        .await;
        if let Err(e) = res {
            tracing::error!("pipe server stopped: {e}");
        }
    });
}

/// Start/stop the main queue at the configured times.
fn scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        use chrono::{Datelike, Local, Timelike};
        let mut last_minute = String::new();
        loop {
            tokio::time::sleep(Duration::from_secs(15)).await;
            let now = Local::now();
            let hm = format!("{:02}:{:02}", now.hour(), now.minute());
            if hm == last_minute {
                continue;
            }
            last_minute = hm.clone();
            let state = app.state::<AppState>();
            let s: Settings = state.mgr.settings();
            let today = now.format("%Y-%m-%d").to_string();
            let weekday = now.weekday().num_days_from_sunday() as u8;
            for q in s.queues.iter().filter(|q| q.schedule_enabled) {
                let day_ok = if q.once_date.is_empty() { q.days.contains(&weekday) } else { q.once_date == today };
                if !day_ok {
                    continue;
                }
                if q.start_time == hm {
                    tracing::info!("scheduler: start queue {}", q.id);
                    state.mgr.start_queue(&q.id);
                } else if !q.stop_time.is_empty() && q.stop_time == hm {
                    tracing::info!("scheduler: stop queue {}", q.id);
                    state.mgr.stop_queue(&q.id);
                }
            }
        }
    });
}

/// A single http(s) URL currently on the clipboard, if any.
pub fn clipboard_url() -> Option<String> {
    let text = arboard::Clipboard::new().ok()?.get_text().ok()?;
    let text = text.trim();
    if text.contains(char::is_whitespace) {
        return None;
    }
    let u = url::Url::parse(text).ok()?;
    matches!(u.scheme(), "http" | "https" | "ftp").then(|| text.to_string())
}

/// Offer to download links with a captured file type copied to the clipboard.
fn clipboard_monitor(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last = clipboard_url();
        loop {
            tokio::time::sleep(Duration::from_millis(1000)).await;
            let s = app.state::<AppState>().mgr.settings();
            if !s.clipboard_monitor {
                continue;
            }
            let cur = tokio::task::spawn_blocking(clipboard_url).await.ok().flatten();
            if cur.is_some() && cur != last {
                let url = cur.clone().unwrap();
                let name = cmb_core::util::filename_from_url(&url).unwrap_or_default().to_ascii_lowercase();
                let ext = name.rsplit_once('.').map(|(_, e)| e.to_string()).unwrap_or_default();
                let wanted = !ext.is_empty()
                    && s.ext_list().iter().any(|p| p == &ext || (p.ends_with('*') && ext.starts_with(&p[..p.len() - 1])));
                if wanted {
                    windows::open_file_info(&app, DownloadRequest { url, ..Default::default() });
                }
            }
            last = cur;
        }
    });
}

/// URLs passed on the command line (`cmb-app.exe https://...`).
/// Command line (compatible with the familiar switches):
/// `cmb-app.exe /d URL [/p folder] [/f name] [/q] [/n] [/a] [/s]`
///  /d URL   download URL          /p  save folder      /f  file name
///  /q       exit when done        /n  silent (no questions)
///  /a       add to the main queue without starting     /s  start the main queue
/// Plain URLs are opened in the "file info" dialog.
pub fn handle_cli_urls(app: &AppHandle, argv: &[String]) {
    let cli = parse_cli(argv);
    let state = app.state::<AppState>();
    if let Some(url) = cli.url {
        let req = DownloadRequest { url: url.clone(), filename: cli.file.clone(), ..Default::default() };
        if cli.silent || cli.add_only {
            let mut ar = add_request_from(&req, !cli.add_only);
            ar.save_dir = cli.dir.clone().map(Into::into);
            if cli.add_only {
                ar.queue = Some(cmb_core::MAIN_QUEUE.into());
            }
            match state.mgr.add(ar) {
                Ok(t) => {
                    if cli.quit_after {
                        quit_when_done(app.clone(), t.id);
                    }
                }
                Err(e) => tracing::error!("cli add {url}: {e}"),
            }
        } else {
            windows::open_file_info_with_dir(app, req, cli.dir.clone());
        }
    }
    for u in &cli.plain_urls {
        windows::open_file_info(app, DownloadRequest { url: u.clone(), ..Default::default() });
    }
    if cli.start_queue {
        state.mgr.start_queue(cmb_core::MAIN_QUEUE);
    }
}

#[derive(Default, Debug, PartialEq)]
pub struct Cli {
    pub url: Option<String>,
    pub dir: Option<String>,
    pub file: Option<String>,
    pub quit_after: bool,
    pub silent: bool,
    pub add_only: bool,
    pub start_queue: bool,
    pub plain_urls: Vec<String>,
}

pub fn parse_cli(argv: &[String]) -> Cli {
    let mut c = Cli::default();
    let mut it = argv.iter().skip(1);
    while let Some(a) = it.next() {
        let sw = a.trim_start_matches(['/', '-']).to_ascii_lowercase();
        let is_switch = a.starts_with('/') && a.len() <= 3 || a.starts_with('-') && !a.starts_with("--") && a.len() <= 3;
        if is_switch {
            match sw.as_str() {
                "d" => c.url = it.next().cloned(),
                "p" => c.dir = it.next().cloned(),
                "f" => c.file = it.next().cloned(),
                "q" => c.quit_after = true,
                "n" => c.silent = true,
                "a" => c.add_only = true,
                "s" => c.start_queue = true,
                _ => {}
            }
        } else if a.starts_with("http://") || a.starts_with("https://") || a.starts_with("ftp://") {
            c.plain_urls.push(a.clone());
        }
    }
    c
}

fn quit_when_done(app: AppHandle, id: u64) {
    let mut rx = app.state::<AppState>().mgr.subscribe();
    tauri::async_runtime::spawn(async move {
        loop {
            match rx.recv().await {
                Ok(Event::Completed { id: i } | Event::Failed { id: i, .. }) if i == id => {
                    tokio::time::sleep(Duration::from_secs(2)).await;
                    app.exit(0);
                    return;
                }
                Err(RecvError::Closed) => return,
                _ => {}
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_switches() {
        let argv: Vec<String> = ["app", "/d", "https://x/a.zip", "/p", "D:\\Dl", "/f", "b.zip", "/n", "/q"].iter().map(|s| s.to_string()).collect();
        let c = parse_cli(&argv);
        assert_eq!(c.url.as_deref(), Some("https://x/a.zip"));
        assert_eq!(c.dir.as_deref(), Some("D:\\Dl"));
        assert_eq!(c.file.as_deref(), Some("b.zip"));
        assert!(c.silent && c.quit_after && !c.add_only);
        let c = parse_cli(&["app".into(), "--background".into(), "https://y/z".into()]);
        assert_eq!(c.plain_urls, vec!["https://y/z".to_string()]);
        assert_eq!(split_args("\"C:\\a b\\x.zip\" /scan"), vec!["C:\\a b\\x.zip", "/scan"]);
    }
}
