//! Commands invoked from the UI (`window.__TAURI__.core.invoke`).

use crate::{register, services, windows, AppState};
use cmb_core::{AddRequest, Settings, Status, Task};
use cmb_proto::DownloadRequest;
use serde::Serialize;
use std::path::PathBuf;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

type R<T> = Result<T, String>;

fn err<E: std::fmt::Display>(e: E) -> String {
    e.to_string()
}

pub fn handler() -> impl Fn(tauri::ipc::Invoke) -> bool + Send + Sync + 'static {
    tauri::generate_handler![
        list_tasks,
        get_task,
        running_queues,
        get_locale,
        languages,
        read_log,
        backup,
        restore,
        grab_start,
        grab_stop,
        pick_file,
        default_settings,
        move_in_queue,
        create_queue,
        delete_queue,
        checksum,
        find_duplicate,
        probe_url,
        suggest_dir,
        categories,
        add_download,
        add_many,
        resume,
        stop,
        stop_all,
        remove,
        remove_completed,
        redownload,
        move_rename,
        set_description,
        set_task_speed_limit,
        set_queue,
        start_queue,
        stop_queue,
        queue_running,
        refresh_address,
        refresh_with_url,
        cancel_refresh,
        refresh_waiting,
        get_settings,
        save_settings,
        open_file,
        open_with,
        open_folder,
        open_url,
        browse_folder,
        save_as_dialog,
        open_window,
        clipboard_url,
        host_status,
        register_host,
        shutdown_pc,
        export_list,
        import_list,
        quit_app,
    ]
}

#[tauri::command]
fn list_tasks(state: State<AppState>) -> Vec<Task> {
    state.mgr.tasks()
}

#[tauri::command]
fn get_task(state: State<AppState>, id: u64) -> Option<Task> {
    state.mgr.task(id)
}

#[tauri::command]
async fn probe_url(
    state: State<'_, AppState>,
    url: String,
    referer: Option<String>,
    cookies: Option<String>,
    user_agent: Option<String>,
) -> R<cmb_core::http::ProbeInfo> {
    state.mgr.probe(&url, referer, cookies, user_agent).await.map_err(err)
}

#[derive(Serialize)]
struct DirSuggestion {
    category: String,
    dir: PathBuf,
}

#[tauri::command]
fn suggest_dir(state: State<AppState>, file_name: String, category: Option<String>) -> DirSuggestion {
    match category {
        Some(c) => DirSuggestion { dir: state.mgr.settings().dir_for_category(&c), category: c },
        None => {
            let (category, dir) = state.mgr.suggest_dir(&file_name);
            DirSuggestion { category, dir }
        }
    }
}

#[tauri::command]
fn categories(state: State<AppState>) -> Vec<String> {
    std::iter::once(cmb_core::category::GENERAL.to_string()).chain(state.mgr.settings().categories.into_iter().map(|c| c.name)).collect()
}

// Commands that open windows are async: on Windows a window created from a
// synchronous command (which runs on the main thread) can deadlock.
#[tauri::command]
async fn add_download(app: AppHandle, req: AddRequest, show_progress: Option<bool>) -> R<Task> {
    let state = app.state::<AppState>();
    let start = req.start;
    let t = state.mgr.add(req).map_err(err)?;
    if start && show_progress.unwrap_or(true) && state.mgr.settings().show_progress_dialog {
        windows::open_progress(&app, t.id);
    }
    Ok(t)
}

#[tauri::command]
fn add_many(state: State<AppState>, items: Vec<AddRequest>, start_queue: bool, queue: Option<String>) -> R<usize> {
    let queue = queue.unwrap_or_else(|| cmb_core::MAIN_QUEUE.into());
    let mut n = 0;
    for mut it in items {
        it.start = false;
        it.queue = Some(queue.clone());
        if state.mgr.add(it).is_ok() {
            n += 1;
        }
    }
    if start_queue {
        state.mgr.start_queue(&queue);
    }
    Ok(n)
}

#[tauri::command]
async fn resume(app: AppHandle, ids: Vec<u64>, show_progress: Option<bool>) -> R<()> {
    let state = app.state::<AppState>();
    let show = show_progress.unwrap_or(true) && state.mgr.settings().show_progress_dialog && ids.len() == 1;
    for id in ids {
        if state.mgr.task(id).is_some_and(|t| t.link_expired) {
            windows::open_refresh(&app, id);
            continue;
        }
        state.mgr.start(id);
        if show {
            windows::open_progress(&app, id);
        }
    }
    Ok(())
}

#[tauri::command]
fn stop(state: State<AppState>, ids: Vec<u64>) {
    for id in ids {
        state.mgr.stop(id);
    }
}

#[tauri::command]
fn stop_all(state: State<AppState>) {
    state.mgr.stop_all();
}

#[tauri::command]
fn remove(state: State<AppState>, ids: Vec<u64>, delete_files: bool) {
    state.mgr.remove(&ids, delete_files);
}

#[tauri::command]
fn remove_completed(state: State<AppState>) {
    state.mgr.remove_completed();
}

#[tauri::command]
fn redownload(state: State<AppState>, id: u64) {
    state.mgr.redownload(id);
}

#[tauri::command]
fn move_rename(state: State<AppState>, id: u64, path: PathBuf) -> R<Task> {
    state.mgr.move_rename(id, &path).map_err(err)
}

#[tauri::command]
fn set_description(state: State<AppState>, id: u64, description: String, url: Option<String>) {
    state.mgr.set_description(id, description);
    if let Some(u) = url.filter(|u| !u.trim().is_empty()) {
        if state.mgr.task(id).is_some_and(|t| t.url != u) {
            state.mgr.refresh_url(id, u.trim().to_string());
        }
    }
}

#[tauri::command]
fn set_task_speed_limit(state: State<AppState>, id: u64, kbps: u64) {
    state.mgr.set_task_speed_limit(id, kbps * 1024);
}

#[tauri::command]
fn set_queue(state: State<AppState>, ids: Vec<u64>, queue: Option<String>) {
    state.mgr.set_queue(&ids, queue);
}

fn qid(id: Option<String>) -> String {
    id.filter(|s| !s.is_empty()).unwrap_or_else(|| cmb_core::MAIN_QUEUE.into())
}

#[tauri::command]
fn start_queue(state: State<AppState>, id: Option<String>) {
    state.mgr.start_queue(&qid(id));
}

#[tauri::command]
fn stop_queue(state: State<AppState>, id: Option<String>) {
    state.mgr.stop_queue(&qid(id));
}

#[tauri::command]
fn queue_running(state: State<AppState>, id: Option<String>) -> bool {
    state.mgr.queue_running(&qid(id))
}

#[tauri::command]
fn running_queues(state: State<AppState>) -> Vec<String> {
    state.mgr.running_queues()
}

/// Move downloads up (-1) / down (+1) in their queue.
#[tauri::command]
fn move_in_queue(state: State<AppState>, ids: Vec<u64>, delta: i32) {
    state.mgr.move_in_queue(&ids, delta);
}

/// Create a queue; returns its id.
#[tauri::command]
fn create_queue(state: State<AppState>, name: String) -> R<String> {
    let mut s = state.mgr.settings();
    let id = format!("q{}", chrono::Local::now().timestamp_millis());
    s.queues.push(cmb_core::QueueDef { id: id.clone(), name, ..Default::default() });
    state.mgr.set_settings(s).map_err(err)?;
    Ok(id)
}

/// Delete a queue: its downloads go back to "no queue".
#[tauri::command]
fn delete_queue(state: State<AppState>, id: String) -> R<()> {
    if id == cmb_core::MAIN_QUEUE {
        return Err("Không thể xóa hàng đợi chính".into());
    }
    state.mgr.stop_queue(&id);
    let ids: Vec<u64> = state.mgr.tasks().iter().filter(|t| t.queue.as_deref() == Some(id.as_str())).map(|t| t.id).collect();
    state.mgr.set_queue(&ids, None);
    let mut s = state.mgr.settings();
    s.queues.retain(|q| q.id != id);
    state.mgr.set_settings(s).map_err(err)
}

/// Last lines of the log file.
#[tauri::command]
fn read_log(lines: Option<usize>) -> String {
    let p = cmb_core::settings::data_dir().join("cmbcore.log");
    let text = std::fs::read(&p).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let all: Vec<&str> = text.lines().collect();
    let n = lines.unwrap_or(1000);
    all[all.len().saturating_sub(n)..].join("\n")
}

#[derive(serde::Serialize, serde::Deserialize)]
struct Backup {
    app: String,
    version: String,
    settings: Settings,
    tasks: Vec<Task>,
}

/// Save settings + download list to a JSON file.
#[tauri::command]
async fn backup(app: AppHandle) -> R<Option<String>> {
    let name = format!("CMBCore-backup-{}.json", chrono::Local::now().format("%Y%m%d-%H%M"));
    let Some(p) = app.dialog().file().set_file_name(&name).add_filter("JSON", &["json"]).blocking_save_file() else { return Ok(None) };
    let p = p.into_path().map_err(err)?;
    let st = app.state::<AppState>();
    let b = Backup { app: "CMBCore Downloader".into(), version: env!("CARGO_PKG_VERSION").into(), settings: st.mgr.settings(), tasks: st.mgr.tasks() };
    std::fs::write(&p, serde_json::to_vec_pretty(&b).map_err(err)?).map_err(err)?;
    Ok(Some(p.to_string_lossy().into_owned()))
}

/// Restore settings and add the downloads from a backup that are not in the list yet.
#[tauri::command]
async fn restore(app: AppHandle) -> R<Option<usize>> {
    let Some(p) = app.dialog().file().add_filter("JSON", &["json"]).blocking_pick_file() else { return Ok(None) };
    let p = p.into_path().map_err(err)?;
    let b: Backup = serde_json::from_slice(&std::fs::read(&p).map_err(err)?).map_err(|e| format!("Tập tin sao lưu không hợp lệ: {e}"))?;
    let st = app.state::<AppState>();
    st.mgr.set_settings(b.settings).map_err(err)?;
    Ok(Some(st.mgr.import_tasks(b.tasks)))
}

static GRAB: std::sync::Mutex<Option<tokio_util::sync::CancellationToken>> = std::sync::Mutex::new(None);

/// Start the Site Grabber; progress goes to the "grab" event, the result is returned.
#[tauri::command]
async fn grab_start(app: AppHandle, opts: cmb_core::grabber::GrabOptions) -> R<Vec<cmb_core::grabber::FoundFile>> {
    let token = tokio_util::sync::CancellationToken::new();
    if let Some(old) = GRAB.lock().unwrap().replace(token.clone()) {
        old.cancel();
    }
    let g = app.state::<AppState>().mgr.grabber(opts);
    let a = app.clone();
    let res = g.run(token, move |ev| {
        let _ = a.emit_to("grabber", "grab", &ev);
    });
    res.await.map_err(err)
}

#[tauri::command]
fn grab_stop() {
    if let Some(t) = GRAB.lock().unwrap().take() {
        t.cancel();
    }
}

/// MD5 / SHA-1 / SHA-256 of a completed download.
#[tauri::command]
async fn checksum(app: AppHandle, id: u64, algo: String) -> R<String> {
    let t = app.state::<AppState>().mgr.task(id).ok_or("Không tìm thấy")?;
    let path = t.final_path();
    tauri::async_runtime::spawn_blocking(move || cmb_core::checksum::file_checksum(&path, &algo).map_err(err))
        .await
        .map_err(err)?
}

/// Existing download with the same URL or target file (for the duplicate prompt).
#[tauri::command]
fn find_duplicate(state: State<AppState>, url: String, path: Option<String>) -> Option<Task> {
    state.mgr.find_duplicate(&url, path.as_deref().map(std::path::Path::new))
}

/// "Refresh download address": open the page the file came from and wait for the
/// user to click the download link again; the browser extension sends the new link.
#[tauri::command]
async fn refresh_address(app: AppHandle, id: u64, open_page: bool) -> R<Option<String>> {
    let state = app.state::<AppState>();
    let t = state.mgr.task(id).ok_or("không tìm thấy tác vụ")?;
    state.mgr.stop(id);
    state.mgr.begin_refresh(id);
    services::push_config(&app);
    let page = t.referer.clone().filter(|r| !r.is_empty()).unwrap_or_else(|| t.url.clone());
    if open_page {
        services::open_url(&page);
    }
    Ok(Some(page))
}

/// The user pasted a new address manually.
#[tauri::command]
fn refresh_with_url(app: AppHandle, state: State<AppState>, id: u64, url: String) -> R<()> {
    let u = url::Url::parse(url.trim()).map_err(err)?;
    state.mgr.begin_refresh(id);
    let link = cmb_core::FreshLink { url: u.to_string(), ..Default::default() };
    let applied = state.mgr.apply_refresh(&link);
    services::push_config(&app);
    if applied.is_none() {
        state.mgr.cancel_refresh();
        return Err("Liên kết không khớp với tập tin đang tải".into());
    }
    Ok(())
}

#[tauri::command]
fn cancel_refresh(app: AppHandle, state: State<AppState>) {
    state.mgr.cancel_refresh();
    services::push_config(&app);
}

#[tauri::command]
fn refresh_waiting(state: State<AppState>) -> Option<u64> {
    state.mgr.refresh_target()
}

#[tauri::command]
fn get_settings(state: State<AppState>) -> Settings {
    state.mgr.settings()
}

#[tauri::command]
fn save_settings(state: State<AppState>, settings: Settings) -> R<()> {
    let old = state.mgr.settings();
    if old.start_with_windows != settings.start_with_windows {
        register::set_autostart(settings.start_with_windows)?;
    }
    state.mgr.set_settings(settings).map_err(err)
}

fn task_path(state: &State<AppState>, id: u64) -> R<PathBuf> {
    let t = state.mgr.task(id).ok_or("không tìm thấy tác vụ")?;
    Ok(if t.status == Status::Completed { t.final_path() } else { t.part_path() })
}

#[tauri::command]
fn open_file(state: State<AppState>, id: u64) -> R<()> {
    let p = task_path(&state, id)?;
    if !p.exists() {
        return Err(format!("Không tìm thấy file {}", p.display()));
    }
    services::run_hidden("rundll32.exe", &["url.dll,FileProtocolHandler", &p.to_string_lossy()]);
    Ok(())
}

#[tauri::command]
fn open_with(state: State<AppState>, id: u64) -> R<()> {
    let p = task_path(&state, id)?;
    services::run_hidden("rundll32.exe", &["shell32.dll,OpenAs_RunDLL", &p.to_string_lossy()]);
    Ok(())
}

#[tauri::command]
fn open_folder(state: State<AppState>, id: u64) -> R<()> {
    let t = state.mgr.task(id).ok_or("không tìm thấy tác vụ")?;
    let p = task_path(&state, id)?;
    let mut cmd = std::process::Command::new("explorer.exe");
    if p.exists() {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.raw_arg(format!("/select,\"{}\"", p.display()));
        }
    } else {
        cmd.arg(&t.save_dir);
    }
    cmd.spawn().map_err(err)?;
    Ok(())
}

#[tauri::command]
fn open_url(url: String) {
    services::open_url(&url);
}

#[tauri::command]
async fn browse_folder(app: AppHandle, start: Option<String>) -> R<Option<String>> {
    let mut d = app.dialog().file();
    if let Some(s) = start.filter(|s| !s.is_empty()) {
        d = d.set_directory(s);
    }
    Ok(d.blocking_pick_folder().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
async fn pick_file(app: AppHandle, filters: Option<Vec<(String, Vec<String>)>>) -> R<Option<String>> {
    let mut d = app.dialog().file();
    for (name, exts) in filters.unwrap_or_default() {
        let e: Vec<&str> = exts.iter().map(String::as_str).collect();
        d = d.add_filter(name, &e);
    }
    Ok(d.blocking_pick_file().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
fn get_locale(lang: String) -> std::collections::HashMap<String, String> {
    crate::i18n::dict_map(&lang)
}

#[tauri::command]
fn languages() -> Vec<(&'static str, &'static str)> {
    crate::i18n::LANGUAGES.to_vec()
}

#[tauri::command]
fn default_settings() -> Settings {
    Settings::default()
}

#[tauri::command]
async fn save_as_dialog(app: AppHandle, path: String) -> R<Option<String>> {
    let p = PathBuf::from(&path);
    let mut d = app.dialog().file();
    if let Some(dir) = p.parent() {
        d = d.set_directory(dir);
    }
    if let Some(name) = p.file_name() {
        d = d.set_file_name(name.to_string_lossy());
    }
    Ok(d.blocking_save_file().and_then(|p| p.into_path().ok()).map(|p| p.to_string_lossy().into_owned()))
}

#[tauri::command]
async fn open_window(app: AppHandle, kind: String, args: Option<serde_json::Value>) -> R<()> {
    let args = args.unwrap_or_default();
    let id = args.get("id").and_then(|v| v.as_u64());
    match kind.as_str() {
        "main" => windows::show_main(&app),
        "addurl" => windows::open_add_url(&app, args.get("url").and_then(|v| v.as_str()).map(String::from)),
        "fileinfo" => {
            if let Ok(req) = serde_json::from_value::<DownloadRequest>(args) {
                windows::open_file_info(&app, req);
            }
        }
        "progress" => id.into_iter().for_each(|id| windows::open_progress(&app, id)),
        "properties" => id.into_iter().for_each(|id| windows::open_properties(&app, id, args.get("tab").and_then(|v| v.as_str()))),
        "refresh" => id.into_iter().for_each(|id| windows::open_refresh(&app, id)),
        "options" => windows::open_options(&app, args.get("tab").and_then(|v| v.as_str())),
        "scheduler" => windows::open_scheduler(&app),
        "log" => windows::open_log(&app),
        "grabber" => windows::open_grabber(&app, args.get("url").and_then(|v| v.as_str())),
        "about" => windows::open_about(&app),
        "batch" => {
            let items: Vec<DownloadRequest> =
                args.get("items").cloned().and_then(|v| serde_json::from_value(v).ok()).unwrap_or_default();
            let mode = args.get("mode").and_then(|v| v.as_str()).unwrap_or("pattern").to_string();
            windows::open_batch(&app, items, None, &mode);
        }
        _ => {}
    }
    Ok(())
}

#[tauri::command]
fn clipboard_url() -> Option<String> {
    services::clipboard_url()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HostStatus {
    registered: bool,
    host_name: &'static str,
    extension_id: &'static str,
    extension_dir: Option<String>,
}

fn extension_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    // Installed: <app>/browser-ext ; dev: <repo>/browser-ext
    let mut dir = exe.parent()?.to_path_buf();
    for _ in 0..4 {
        let c = dir.join("browser-ext");
        if c.join("manifest.json").exists() {
            return Some(c);
        }
        dir = dir.parent()?.to_path_buf();
    }
    None
}

#[tauri::command]
fn host_status() -> HostStatus {
    HostStatus {
        registered: register::is_registered(),
        host_name: cmb_proto::HOST_NAME,
        extension_id: register::CHROME_EXT_ID,
        extension_dir: extension_dir().map(|p| p.to_string_lossy().into_owned()),
    }
}

#[tauri::command]
fn register_host(open_ext_dir: Option<bool>) -> R<String> {
    let msg = register::register()?;
    if open_ext_dir.unwrap_or(false) {
        if let Some(d) = extension_dir() {
            let _ = std::process::Command::new("explorer.exe").arg(d).spawn();
        }
    }
    Ok(msg)
}

#[tauri::command]
fn shutdown_pc(mode: String) {
    match mode.as_str() {
        "sleep" => services::run_hidden("rundll32.exe", &["powrprof.dll,SetSuspendState", "0,1,0"]),
        "hibernate" => services::run_hidden("shutdown", &["/h"]),
        _ => services::run_hidden("shutdown", &["/s", "/t", "60"]),
    }
}

/// Export URLs (one per line) like the classic "Export to text file".
#[tauri::command]
async fn export_list(app: AppHandle) -> R<Option<usize>> {
    let tasks = app.state::<AppState>().mgr.tasks();
    let Some(p) = app.dialog().file().add_filter("Text", &["txt"]).set_file_name("downloads.txt").blocking_save_file() else {
        return Ok(None);
    };
    let p = p.into_path().map_err(err)?;
    let text: String = tasks.iter().map(|t| format!("{}\r\n", t.url)).collect();
    std::fs::write(p, text).map_err(err)?;
    Ok(Some(tasks.len()))
}

#[tauri::command]
async fn import_list(app: AppHandle) -> R<usize> {
    let Some(p) = app.dialog().file().add_filter("Text", &["txt"]).blocking_pick_file() else {
        return Ok(0);
    };
    let text = std::fs::read_to_string(p.into_path().map_err(err)?).map_err(err)?;
    let items: Vec<DownloadRequest> = text
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("http://") || l.starts_with("https://"))
        .map(|l| DownloadRequest { url: l.to_string(), ..Default::default() })
        .collect();
    let n = items.len();
    if n > 0 {
        windows::open_batch(&app, items, None, "links");
    }
    Ok(n)
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    app.exit(0);
}
