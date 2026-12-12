//! All windows of the app. Every dialog is its own native window (like the classic
//! download manager UI): main list, Download File Info, progress, options...

use crate::AppState;
use cmb_proto::DownloadRequest;
use serde_json::{json, Value};
use std::sync::atomic::{AtomicU64, Ordering};
use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindow, WebviewWindowBuilder, WindowEvent};

static SEQ: AtomicU64 = AtomicU64::new(1);

pub struct Spec<'a> {
    pub label: String,
    pub page: &'a str,
    pub title: String,
    pub size: (f64, f64),
    pub resizable: bool,
    pub args: Value,
}

/// Put a window in front of everything and give it the keyboard, like IDM's dialogs.
///
/// Windows refuses `SetForegroundWindow` to a background process (the download comes
/// from the browser, which has the focus) and only flashes the taskbar button. Joining
/// the input queue of the current foreground thread lifts that restriction; a short
/// "topmost" toggle makes sure the window is at least on top when focus is still refused.
#[cfg(windows)]
pub fn bring_to_front(w: &WebviewWindow) {
    use windows_sys::Win32::System::Threading::{AttachThreadInput, GetCurrentThreadId};
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{keybd_event, SetFocus, KEYEVENTF_KEYUP, VK_MENU};
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let _ = w.show();
    let _ = w.unminimize();
    let Ok(h) = w.hwnd() else { return };
    let hwnd = h.0 as windows_sys::Win32::Foundation::HWND;
    unsafe {
        let fg = GetForegroundWindow();
        if fg == hwnd {
            return;
        }
        let me = GetCurrentThreadId();
        let other = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
        let attached = other != 0 && other != me && AttachThreadInput(me, other, 1) != 0;
        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        BringWindowToTop(hwnd);
        if SetForegroundWindow(hwnd) == 0 {
            // A key event counts as user input and unlocks the foreground switch.
            keybd_event(VK_MENU as u8, 0, 0, 0);
            keybd_event(VK_MENU as u8, 0, KEYEVENTF_KEYUP, 0);
            SetForegroundWindow(hwnd);
        }
        SetFocus(hwnd);
        if attached {
            AttachThreadInput(me, other, 0);
        }
        SetWindowPos(hwnd, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

#[cfg(not(windows))]
pub fn bring_to_front(w: &WebviewWindow) {
    let _ = w.show();
    let _ = w.set_focus();
}

/// Bring a window to the front from the UI thread, now and once more after the webview
/// has painted (a freshly built window may not be visible yet).
fn front_later(w: &WebviewWindow) {
    let w2 = w.clone();
    let _ = w.run_on_main_thread(move || bring_to_front(&w2));
    let w3 = w.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(250));
        let w4 = w3.clone();
        let _ = w3.run_on_main_thread(move || bring_to_front(&w4));
    });
}

/// Open (or focus) a window. Arguments are injected as `window.__ARGS__`.
pub fn open(app: &AppHandle, spec: Spec) -> Option<WebviewWindow> {
    if let Some(w) = app.get_webview_window(&spec.label) {
        let _ = w.emit("args", &spec.args);
        front_later(&w);
        return Some(w);
    }
    let init = format!("{}window.__ARGS__ = {};", crate::i18n::init_script(), spec.args);
    let mut b = WebviewWindowBuilder::new(app, &spec.label, WebviewUrl::App(spec.page.into()))
        .title(crate::i18n::tr(&spec.title))
        .inner_size(spec.size.0, spec.size.1)
        .resizable(spec.resizable)
        .maximizable(spec.resizable)
        .center()
        .focused(true)
        .initialization_script(&init);
    if let Some(icon) = app.default_window_icon() {
        b = b.icon(icon.clone()).ok()?;
    }
    match b.build() {
        Ok(w) => {
            front_later(&w);
            Some(w)
        }
        Err(e) => {
            tracing::error!("open window {}: {e}", spec.label);
            None
        }
    }
}

pub fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        front_later(&w);
        return;
    }
    let menu = crate::menu::main_menu(app).ok();
    let mut b = WebviewWindowBuilder::new(app, "main", WebviewUrl::App("index.html".into()))
        .title("CMBCore Downloader")
        .inner_size(980.0, 600.0)
        .min_inner_size(640.0, 360.0)
        .disable_drag_drop_handler()
        .center()
        .initialization_script(format!("{}window.__ARGS__ = {{}};", crate::i18n::init_script()));
    if let Some(m) = menu {
        b = b.menu(m);
    }
    if let Some(icon) = app.default_window_icon() {
        b = match b.icon(icon.clone()) {
            Ok(bb) => bb,
            Err(e) => {
                tracing::error!("main window icon: {e}");
                return;
            }
        };
    }
    match b.build() {
        Ok(w) => {
            let app2 = app.clone();
            let w2 = w.clone();
            w.on_window_event(move |e| {
                if let WindowEvent::CloseRequested { api, .. } = e {
                    // Closing the main window keeps the app in the tray.
                    if app2.state::<AppState>().mgr.settings().minimize_to_tray {
                        api.prevent_close();
                        let _ = w2.hide();
                    }
                }
            });
        }
        Err(e) => tracing::error!("main window: {e}"),
    }
}

pub fn open_add_url(app: &AppHandle, url: Option<String>) {
    open(app, Spec {
        label: "addurl".into(),
        page: "addurl.html",
        title: "Nhập địa chỉ mới để tải".into(),
        size: (520.0, 210.0),
        resizable: false,
        args: json!({ "url": url }),
    });
}

pub fn open_file_info(app: &AppHandle, req: DownloadRequest) {
    open_file_info_with_dir(app, req, None)
}

/// File info dialog; `dir` pre-selects the save folder (command line `/p`).
pub fn open_file_info_with_dir(app: &AppHandle, req: DownloadRequest, dir: Option<String>) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let mut args = serde_json::to_value(req).unwrap_or_default();
    if let (Some(d), Some(o)) = (dir, args.as_object_mut()) {
        o.insert("saveDir".into(), json!(d));
    }
    open(app, Spec {
        label: format!("fileinfo-{n}"),
        page: "fileinfo.html",
        title: "Thông tin tập tin tải về".into(),
        size: (600.0, 300.0),
        resizable: false,
        args,
    });
}

pub fn open_progress(app: &AppHandle, id: u64) {
    let name = app.state::<AppState>().mgr.task(id).map(|t| t.file_name).unwrap_or_default();
    open(app, Spec {
        label: format!("progress-{id}"),
        page: "progress.html",
        title: name,
        size: (520.0, 400.0),
        resizable: false,
        args: json!({ "id": id }),
    });
}

pub fn open_properties(app: &AppHandle, id: u64, tab: Option<&str>) {
    open(app, Spec {
        label: format!("props-{id}"),
        page: "properties.html",
        title: "Thuộc tính".into(),
        size: (560.0, 500.0),
        resizable: false,
        args: json!({ "id": id, "tab": tab }),
    });
}

pub fn open_options(app: &AppHandle, tab: Option<&str>) {
    open(app, Spec {
        label: "options".into(),
        page: "options.html",
        title: "Tùy chọn CMBCore Downloader".into(),
        size: (760.0, 520.0),
        resizable: false,
        args: json!({ "tab": tab }),
    });
}

pub fn open_log(app: &AppHandle) {
    open(app, Spec { label: "log".into(), page: "log.html", title: "Nhật ký".into(), size: (820.0, 480.0), resizable: true, args: json!({}) });
}

pub fn open_grabber_with(app: &AppHandle, url: &str, cookies: Option<&str>) {
    // An open grabber window receives the new page through the "args" event.
    open(app, Spec {
        label: "grabber".into(),
        page: "grabber.html",
        title: "Site Grabber".into(),
        size: (760.0, 540.0),
        resizable: true,
        args: json!({ "url": url, "cookies": cookies }),
    });
}

pub fn open_grabber(app: &AppHandle, url: Option<&str>) {
    open(app, Spec {
        label: "grabber".into(),
        page: "grabber.html",
        title: "Site Grabber".into(),
        size: (760.0, 540.0),
        resizable: true,
        args: json!({ "url": url }),
    });
}

pub fn open_scheduler(app: &AppHandle) {
    open(app, Spec {
        label: "scheduler".into(),
        page: "scheduler.html",
        title: "Lập lịch".into(),
        size: (740.0, 480.0),
        resizable: false,
        args: json!({}),
    });
}

pub fn open_batch(app: &AppHandle, items: Vec<DownloadRequest>, referer: Option<String>, mode: &str) {
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    open(app, Spec {
        label: format!("batch-{n}"),
        page: "batch.html",
        title: if mode == "pattern" { "Thêm tải hàng loạt".into() } else { "Tải tất cả liên kết".into() },
        size: (760.0, 520.0),
        resizable: true,
        args: json!({ "items": items, "referer": referer, "mode": mode }),
    });
}

pub fn open_refresh(app: &AppHandle, id: u64) {
    open(app, Spec {
        label: format!("refresh-{id}"),
        page: "refresh.html",
        title: "Liên kết tải đã hết hạn".into(),
        size: (560.0, 330.0),
        resizable: false,
        args: json!({ "id": id }),
    });
}

pub fn open_about(app: &AppHandle) {
    open(app, Spec {
        label: "about".into(),
        page: "about.html",
        title: "Giới thiệu CMBCore Downloader".into(),
        size: (460.0, 470.0),
        resizable: false,
        args: json!({ "version": env!("CARGO_PKG_VERSION") }),
    });
}

/// A download finished: show the "Download complete" dialog if wanted.
pub fn on_completed(app: &AppHandle, id: u64) {
    let show = app.state::<AppState>().mgr.settings().show_complete_dialog;
    if app.get_webview_window(&format!("progress-{id}")).is_some() || show {
        open_progress(app, id);
    }
}
