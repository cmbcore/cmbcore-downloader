//! Background services: engine events -> UI, browser pipe, scheduler, clipboard monitor.

use crate::{windows, AppState};
use cmb_core::{AddRequest, DownloadKind, Event, FreshLink, Settings};
use cmb_proto::{DownloadRequest, ExtConfig, ToApp, ToExt};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::broadcast::error::RecvError;

pub fn start(app: &AppHandle) {
    forward_events(app.clone());
    pipe_server(app.clone());
    scheduler(app.clone());
    clipboard_monitor(app.clone());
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
                Event::Completed { id } => windows::on_completed(&app, id),
                Event::LinkExpired { id, .. } => windows::open_refresh(&app, id),
                Event::LinkRefreshed { .. } => push_config(&app),
                Event::Settings { .. } => push_config(&app),
                Event::QueueDone => on_queue_done(&app),
                _ => {}
            }
        }
    });
}

fn on_queue_done(app: &AppHandle) {
    let action = app.state::<AppState>().mgr.settings().on_queue_done;
    match action.as_str() {
        "exit" => app.exit(0),
        "shutdown" => run_hidden("shutdown", &["/s", "/t", "60", "/c", "CMBCore Downloader: hàng đợi đã tải xong. Máy sẽ tắt sau 60 giây (shutdown /a để hủy)."]),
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

/// Open a web page in the default browser.
pub fn open_url(url: &str) {
    run_hidden("rundll32.exe", &["url.dll,FileProtocolHandler", url]);
}

fn kind_of(req: &DownloadRequest) -> DownloadKind {
    match req.kind.as_deref() {
        Some("hls") => DownloadKind::Hls,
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
            if !s.scheduler_enabled || !s.scheduler_days.contains(&(now.weekday().num_days_from_sunday() as u8)) {
                continue;
            }
            if s.scheduler_start == hm {
                tracing::info!("scheduler: start queue");
                state.mgr.start_queue();
            } else if !s.scheduler_stop.is_empty() && s.scheduler_stop == hm {
                tracing::info!("scheduler: stop queue");
                state.mgr.stop_queue();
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
pub fn handle_cli_urls(app: &AppHandle, argv: &[String]) {
    for a in argv.iter().skip(1) {
        if a.starts_with("http://") || a.starts_with("https://") {
            windows::open_file_info(app, DownloadRequest { url: a.clone(), ..Default::default() });
        }
    }
}
