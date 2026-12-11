//! Sounds, tray tooltip, taskbar progress and toast notifications.

use crate::AppState;
use std::time::Duration;
use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

pub enum Sound {
    Completed,
    Failed,
    QueueDone,
}

/// Play a Windows system sound asynchronously.
pub fn sound(kind: Sound) {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC, SND_NODEFAULT};
        let alias = match kind {
            Sound::Completed => "SystemAsterisk",
            Sound::Failed => "SystemHand",
            Sound::QueueDone => "SystemExclamation",
        };
        let w: Vec<u16> = alias.encode_utf16().chain(std::iter::once(0)).collect();
        // SAFETY: NUL-terminated alias; SND_ASYNC copies nothing we free early because
        // SND_ALIAS strings are only read during the call.
        unsafe {
            PlaySoundW(w.as_ptr(), std::ptr::null_mut(), SND_ALIAS | SND_ASYNC | SND_NODEFAULT);
        }
    }
}

pub fn toast(app: &AppHandle, title: &str, body: &str) {
    if let Err(e) = app.notification().builder().title(crate::i18n::tr(title)).body(body).show() {
        tracing::warn!("notification: {e}");
    }
}

fn fmt_speed(bps: f64) -> String {
    if bps >= 1024.0 * 1024.0 {
        format!("{:.2} MB/s", bps / 1024.0 / 1024.0)
    } else {
        format!("{:.1} KB/s", bps / 1024.0)
    }
}

/// Every second: tray tooltip "N đang tải – x MB/s" and overall taskbar progress.
pub fn start_status_ticker(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut last_tip = String::new();
        let mut last_prog: Option<u64> = None;
        loop {
            tokio::time::sleep(Duration::from_secs(1)).await;
            let state = app.state::<AppState>();
            let s = state.mgr.settings();
            let active: Vec<_> = state.mgr.tasks().into_iter().filter(|t| t.status.is_active()).collect();
            let speed: f64 = active.iter().map(|t| t.speed).sum();
            let tip = if active.is_empty() {
                "CMBCore Downloader".to_string()
            } else {
                format!("CMBCore Downloader\n{}", crate::i18n::tr(&format!("{} tệp đang tải – {}", active.len(), fmt_speed(speed))))
            };
            if tip != last_tip {
                if let Some(tray) = app.tray_by_id("main") {
                    let _ = tray.set_tooltip(Some(&tip));
                }
                last_tip = tip;
            }
            let (done, total) = active.iter().fold((0u64, 0u64), |(d, t), x| match x.size {
                Some(sz) if sz > 0 => (d + x.progress_bytes().min(sz), t + sz),
                _ => (d, t),
            });
            let prog = (s.taskbar_progress && !active.is_empty()).then(|| if total > 0 { done * 100 / total } else { 0 });
            if prog != last_prog {
                if let Some(w) = app.get_webview_window("main") {
                    use tauri::window::{ProgressBarState, ProgressBarStatus};
                    let st = match prog {
                        Some(p) if total > 0 => ProgressBarState { status: Some(ProgressBarStatus::Normal), progress: Some(p) },
                        Some(_) => ProgressBarState { status: Some(ProgressBarStatus::Indeterminate), progress: None },
                        None => ProgressBarState { status: Some(ProgressBarStatus::None), progress: None },
                    };
                    let _ = w.set_progress_bar(st);
                }
                last_prog = prog;
            }
        }
    });
}
