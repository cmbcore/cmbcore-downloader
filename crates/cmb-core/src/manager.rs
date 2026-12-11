use crate::engine::{self, Outcome, Shared};
use crate::error::{Error, Result};
use crate::hls::{self, HlsShared};
use crate::http::{self, ProbeInfo, ReqParams};
use crate::limiter::Limiter;
use crate::settings::{data_dir, Settings};
use crate::store::Store;
use crate::task::{DownloadKind, Segment, Status, Task};
use crate::{category, util};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub const MAIN_QUEUE: &str = "main";

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AddRequest {
    pub url: String,
    pub kind: DownloadKind,
    pub file_name: Option<String>,
    pub save_dir: Option<PathBuf>,
    pub description: String,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    pub headers: Vec<(String, String)>,
    pub size: Option<u64>,
    pub mime: Option<String>,
    pub start: bool,
    pub queue: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum Event {
    Added { task: Task },
    Updated { task: Task },
    Progress {
        id: u64,
        downloaded: u64,
        size: Option<u64>,
        speed: f64,
        connections: usize,
        segments: Vec<Segment>,
        hls_done: usize,
        hls_total: usize,
    },
    Removed { ids: Vec<u64> },
    Completed { id: u64 },
    Failed { id: u64, error: String },
    /// The link of a partially downloaded file expired: ask the user to refresh it.
    LinkExpired { id: u64, referer: Option<String> },
    /// A fresh address from the browser was attached to a waiting download.
    LinkRefreshed { id: u64 },
    Queue { running: bool },
    QueueDone,
    Settings { settings: Settings },
}

enum Source {
    File(Arc<Shared>),
    Hls(Arc<HlsShared>),
}

impl Source {
    fn received(&self) -> u64 {
        match self {
            Source::File(s) => s.received.load(Ordering::Relaxed),
            Source::Hls(s) => s.received.load(Ordering::Relaxed),
        }
    }
}

pub struct Manager {
    data_dir: PathBuf,
    tasks: Mutex<Vec<Task>>,
    running: Mutex<HashMap<u64, CancellationToken>>,
    settings: RwLock<Settings>,
    store: Store,
    client: reqwest::Client,
    limiter: Arc<Limiter>,
    events: broadcast::Sender<Event>,
    next_id: AtomicU64,
    queue_running: AtomicBool,
    /// Download waiting for a new address from the browser ("Refresh download address").
    refresh_wait: Mutex<Option<u64>>,
    task_limiters: Mutex<HashMap<u64, Arc<Limiter>>>,
    rt: Handle,
}

/// Fields of a browser download used to refresh an expired address.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FreshLink {
    pub url: String,
    pub file_name: Option<String>,
    pub size: Option<u64>,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
}

impl Manager {
    pub fn new(rt: Handle) -> Arc<Self> {
        Self::with_dir(rt, data_dir())
    }

    pub fn with_dir(rt: Handle, dir: PathBuf) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        let settings = Settings::load(&dir.join("settings.json"));
        let store = Store::new(&dir);
        let mut tasks = store.load();
        for t in &mut tasks {
            if t.status.is_active() {
                t.status = Status::Paused;
            }
            t.speed = 0.0;
        }
        let next = tasks.iter().map(|t| t.id).max().unwrap_or(0) + 1;
        let (events, _) = broadcast::channel(4096);
        Arc::new(Self {
            client: http::build_client(Duration::from_secs(settings.timeout_secs.max(5))),
            limiter: Arc::new(Limiter::new(settings.speed_limit_bps())),
            settings: RwLock::new(settings),
            data_dir: dir,
            tasks: Mutex::new(tasks),
            running: Mutex::new(HashMap::new()),
            store,
            events,
            next_id: AtomicU64::new(next),
            queue_running: AtomicBool::new(false),
            refresh_wait: Mutex::new(None),
            task_limiters: Mutex::new(HashMap::new()),
            rt,
        })
    }

    // ---------------------------------------------------------------- basics

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.events.subscribe()
    }

    fn emit(&self, e: Event) {
        let _ = self.events.send(e);
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn set_settings(&self, s: Settings) -> Result<()> {
        s.save(&self.data_dir.join("settings.json"))?;
        self.limiter.set_rate(s.speed_limit_bps());
        *self.settings.write().unwrap() = s.clone();
        self.emit(Event::Settings { settings: s });
        Ok(())
    }

    pub fn tasks(&self) -> Vec<Task> {
        self.tasks.lock().unwrap().clone()
    }

    pub fn task(&self, id: u64) -> Option<Task> {
        self.tasks.lock().unwrap().iter().find(|t| t.id == id).cloned()
    }

    pub fn is_running(&self, id: u64) -> bool {
        self.running.lock().unwrap().contains_key(&id)
    }

    pub fn queue_running(&self) -> bool {
        self.queue_running.load(Ordering::Relaxed)
    }

    fn update(&self, id: u64, f: impl FnOnce(&mut Task)) -> Option<Task> {
        let mut tasks = self.tasks.lock().unwrap();
        let t = tasks.iter_mut().find(|t| t.id == id)?;
        f(t);
        Some(t.clone())
    }

    fn update_emit(&self, id: u64, f: impl FnOnce(&mut Task)) -> Option<Task> {
        let t = self.update(id, f)?;
        self.emit(Event::Updated { task: t.clone() });
        Some(t)
    }

    pub fn persist(&self) {
        let snapshot = self.tasks();
        self.store.save(&snapshot);
    }

    // ---------------------------------------------------------------- probing

    pub async fn probe(&self, url: &str, referer: Option<String>, cookies: Option<String>, user_agent: Option<String>) -> Result<ProbeInfo> {
        let ua = user_agent.filter(|s| !s.is_empty()).unwrap_or_else(|| self.settings().user_agent);
        let params = ReqParams { referer, cookies, user_agent: ua, headers: vec![] };
        http::probe(&self.client, url, &params).await
    }

    /// Category and default folder for a file name.
    pub fn suggest_dir(&self, file_name: &str) -> (String, PathBuf) {
        let cat = category::for_file_name(file_name);
        (cat.to_string(), self.settings().dir_for_category(cat))
    }

    // ---------------------------------------------------------------- add / remove

    pub fn add(self: &Arc<Self>, req: AddRequest) -> Result<Task> {
        let url = req.url.trim().to_string();
        let parsed = url::Url::parse(&url).map_err(|e| Error::BadUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(Error::BadUrl(format!("giao thức {} chưa được hỗ trợ", parsed.scheme())));
        }
        let auto_name = req.file_name.as_deref().map_or(true, str::is_empty);
        let mut name = req
            .file_name
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(util::sanitize_filename)
            .or_else(|| util::filename_from_url(&url))
            .unwrap_or_else(|| "download".into());
        if req.kind == DownloadKind::Hls {
            let (stem, ext) = util::split_ext(&name);
            if ext.is_empty() || ext.eq_ignore_ascii_case(".m3u8") || ext.eq_ignore_ascii_case(".m3u") {
                name = format!("{stem}.mp4");
            }
        }
        let cat = category::for_file_name(&name).to_string();
        let dir = req.save_dir.clone().unwrap_or_else(|| self.settings().dir_for_category(&cat));
        let taken: Vec<PathBuf> = self.tasks().iter().filter(|t| t.status != Status::Completed).map(Task::final_path).collect();
        let path = util::unique_path(&dir, &name, |p| taken.iter().any(|t| t == p));
        let task = Task {
            id: self.next_id.fetch_add(1, Ordering::Relaxed),
            url,
            kind: req.kind,
            file_name: path.file_name().unwrap().to_string_lossy().into_owned(),
            save_dir: dir,
            size: req.size,
            downloaded: 0,
            status: Status::Queued,
            resumable: false,
            etag: None,
            last_modified: None,
            segments: vec![],
            category: cat,
            description: req.description,
            referer: req.referer,
            cookies: req.cookies,
            user_agent: req.user_agent,
            headers: req.headers,
            mime: req.mime,
            added_at: util::now_ms(),
            last_try: None,
            completed_at: None,
            queue: req.queue,
            error: None,
            connections: 0,
            speed_limit: 0,
            hls_done: 0,
            hls_total: 0,
            auto_name,
            link_expired: false,
            speed: 0.0,
        };
        self.tasks.lock().unwrap().push(task.clone());
        self.persist();
        self.emit(Event::Added { task: task.clone() });
        if req.start {
            self.start(task.id);
        } else if task.queue.is_some() {
            self.pump_queue();
        }
        Ok(task)
    }

    pub fn remove(self: &Arc<Self>, ids: &[u64], delete_files: bool) {
        let mut removed = vec![];
        {
            let mut tasks = self.tasks.lock().unwrap();
            tasks.retain(|t| {
                if ids.contains(&t.id) {
                    removed.push(t.clone());
                    false
                } else {
                    true
                }
            });
        }
        for t in &removed {
            self.stop(t.id);
        }
        self.persist();
        self.emit(Event::Removed { ids: removed.iter().map(|t| t.id).collect() });
        let me = self.clone();
        self.rt.spawn(async move {
            for t in removed {
                // Wait until the workers have released the file.
                for _ in 0..100 {
                    if !me.is_running(t.id) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(50)).await;
                }
                let _ = std::fs::remove_file(t.part_path());
                if delete_files && t.status == Status::Completed {
                    let _ = std::fs::remove_file(t.final_path());
                }
            }
        });
    }

    pub fn remove_completed(self: &Arc<Self>) {
        let ids: Vec<u64> = self.tasks().iter().filter(|t| t.status == Status::Completed).map(|t| t.id).collect();
        self.remove(&ids, false);
    }

    // ---------------------------------------------------------------- control

    pub fn start(self: &Arc<Self>, id: u64) {
        let Some(t) = self.task(id) else { return };
        if t.status == Status::Completed {
            return;
        }
        let token = {
            let mut running = self.running.lock().unwrap();
            if running.contains_key(&id) {
                return;
            }
            let token = CancellationToken::new();
            running.insert(id, token.clone());
            token
        };
        let me = self.clone();
        self.rt.spawn(async move {
            me.run_task(id, token).await;
            me.pump_queue();
        });
    }

    pub fn stop(&self, id: u64) {
        if let Some(tok) = self.running.lock().unwrap().get(&id) {
            tok.cancel();
        }
    }

    pub fn stop_all(&self) {
        self.queue_running.store(false, Ordering::Relaxed);
        self.emit(Event::Queue { running: false });
        for tok in self.running.lock().unwrap().values() {
            tok.cancel();
        }
    }

    pub fn redownload(self: &Arc<Self>, id: u64) {
        self.stop(id);
        let me = self.clone();
        self.rt.spawn(async move {
            for _ in 0..100 {
                if !me.is_running(id) {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
            if let Some(t) = me.update_emit(id, |t| {
                t.segments.clear();
                t.downloaded = 0;
                t.hls_done = 0;
                t.status = Status::Queued;
                t.completed_at = None;
                t.error = None;
            }) {
                let _ = std::fs::remove_file(t.part_path());
                me.persist();
                me.start(id);
            }
        });
    }

    pub fn refresh_url(&self, id: u64, url: String) {
        self.update_emit(id, |t| {
            t.url = url;
            t.error = None;
        });
        self.persist();
    }

    // ---------------------------------------------------------------- refresh address

    /// Wait for the next matching browser download to replace the address of `id`.
    pub fn begin_refresh(&self, id: u64) {
        *self.refresh_wait.lock().unwrap() = Some(id);
    }

    pub fn cancel_refresh(&self) {
        *self.refresh_wait.lock().unwrap() = None;
    }

    pub fn refresh_target(&self) -> Option<u64> {
        *self.refresh_wait.lock().unwrap()
    }

    /// If a download is waiting for a new address and `link` looks like the same file,
    /// take over its URL and cookies and resume. Returns the refreshed task.
    pub fn apply_refresh(self: &Arc<Self>, link: &FreshLink) -> Option<Task> {
        let id = self.refresh_target()?;
        let t = self.task(id)?;
        let size_ok = match (t.size, link.size) {
            (Some(a), Some(b)) => a == b,
            _ => true,
        };
        let name = link
            .file_name
            .as_deref()
            .map(util::sanitize_filename)
            .or_else(|| util::filename_from_url(&link.url));
        let strip = |n: &str| {
            // "file (2).zip" was renamed by us; compare with the original stem.
            let (stem, ext) = util::split_ext(n);
            let stem = stem.rsplit_once(" (").filter(|(_, r)| r.ends_with(')')).map_or(stem, |(s, _)| s);
            format!("{stem}{ext}").to_lowercase()
        };
        let name_ok = name.as_deref().map_or(true, |n| strip(n) == strip(&t.file_name));
        // Same size is strong evidence; otherwise require the same name.
        let matches = (t.size.is_some() && link.size.is_some() && size_ok) || (size_ok && name_ok);
        if !matches {
            return None;
        }
        *self.refresh_wait.lock().unwrap() = None;
        let t = self.update(id, |t| {
            t.url = link.url.clone();
            if link.referer.is_some() {
                t.referer = link.referer.clone();
            }
            if link.cookies.is_some() {
                t.cookies = link.cookies.clone();
            }
            if link.user_agent.is_some() {
                t.user_agent = link.user_agent.clone();
            }
            t.link_expired = false;
            t.error = None;
            t.status = Status::Queued;
        })?;
        self.persist();
        self.emit(Event::Updated { task: t.clone() });
        self.emit(Event::LinkRefreshed { id });
        self.start(id);
        Some(t)
    }

    pub fn set_description(&self, id: u64, description: String) {
        self.update_emit(id, |t| t.description = description);
        self.persist();
    }

    /// Rename / move a download (only when not running).
    pub fn move_rename(&self, id: u64, new_path: &Path) -> Result<Task> {
        if self.is_running(id) {
            return Err(Error::Other("Hãy dừng tải trước khi đổi tên".into()));
        }
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        let dir = new_path.parent().ok_or_else(|| Error::Other("đường dẫn không hợp lệ".into()))?.to_path_buf();
        let name = new_path.file_name().ok_or_else(|| Error::Other("đường dẫn không hợp lệ".into()))?.to_string_lossy().into_owned();
        std::fs::create_dir_all(&dir)?;
        if t.status == Status::Completed && t.final_path().exists() {
            std::fs::rename(t.final_path(), new_path)?;
        } else if t.part_path().exists() {
            std::fs::rename(t.part_path(), util::part_path(new_path))?;
        }
        let t = self
            .update_emit(id, |t| {
                t.save_dir = dir;
                t.file_name = name;
                t.auto_name = false;
            })
            .ok_or(Error::NotFound(id))?;
        self.persist();
        Ok(t)
    }

    pub fn set_task_speed_limit(&self, id: u64, bytes_per_sec: u64) {
        if let Some(l) = self.task_limiters.lock().unwrap().get(&id) {
            l.set_rate(bytes_per_sec);
        }
        self.update_emit(id, |t| t.speed_limit = bytes_per_sec);
        self.persist();
    }

    // ---------------------------------------------------------------- queue

    pub fn set_queue(self: &Arc<Self>, ids: &[u64], queue: Option<String>) {
        for &id in ids {
            self.update_emit(id, |t| t.queue = queue.clone());
        }
        self.persist();
        self.pump_queue();
    }

    pub fn start_queue(self: &Arc<Self>) {
        self.queue_running.store(true, Ordering::Relaxed);
        self.emit(Event::Queue { running: true });
        self.pump_queue();
    }

    pub fn stop_queue(&self) {
        self.queue_running.store(false, Ordering::Relaxed);
        self.emit(Event::Queue { running: false });
        let in_queue: Vec<u64> = self.tasks().iter().filter(|t| t.queue.is_some()).map(|t| t.id).collect();
        for id in in_queue {
            self.stop(id);
        }
    }

    fn pump_queue(self: &Arc<Self>) {
        if !self.queue_running() {
            return;
        }
        let max = self.settings().max_concurrent.max(1) as usize;
        let tasks = self.tasks();
        let running: Vec<u64> = self.running.lock().unwrap().keys().copied().collect();
        let in_queue = |t: &&Task| t.queue.as_deref() == Some(MAIN_QUEUE);
        let active = tasks.iter().filter(in_queue).filter(|t| running.contains(&t.id)).count();
        let pending: Vec<u64> = tasks
            .iter()
            .filter(in_queue)
            .filter(|t| t.status != Status::Completed && t.status != Status::Error && !running.contains(&t.id))
            .map(|t| t.id)
            .collect();
        if pending.is_empty() && active == 0 {
            self.queue_running.store(false, Ordering::Relaxed);
            self.emit(Event::Queue { running: false });
            self.emit(Event::QueueDone);
            return;
        }
        for id in pending.into_iter().take(max.saturating_sub(active)) {
            self.start(id);
        }
    }

    // ---------------------------------------------------------------- running

    async fn run_task(self: &Arc<Self>, id: u64, token: CancellationToken) {
        let Some(t) = self.update_emit(id, |t| {
            t.status = Status::Connecting;
            t.error = None;
            t.last_try = Some(util::now_ms());
        }) else {
            self.running.lock().unwrap().remove(&id);
            return;
        };
        let res = match t.kind {
            DownloadKind::File => self.run_file(id, token).await,
            DownloadKind::Hls => self.run_hls(id, token).await,
        };
        // Persist first, then notify: listeners may rely on the saved state.
        let (task, extra) = match res {
            Ok(Outcome::Completed) => (
                self.update(id, |t| {
                    t.status = Status::Completed;
                    t.completed_at = Some(util::now_ms());
                    t.speed = 0.0;
                    if let Some(s) = t.size {
                        t.downloaded = s;
                    }
                }),
                Some(Event::Completed { id }),
            ),
            Ok(Outcome::Cancelled) => (
                self.update(id, |t| {
                    t.status = Status::Paused;
                    t.speed = 0.0;
                }),
                None,
            ),
            Err(e) => {
                tracing::error!("download {id}: {e}");
                let msg = e.to_string();
                let expired = e.is_link_expired();
                let task = self.update(id, |t| {
                    t.status = Status::Error;
                    t.error = Some(msg.clone());
                    t.speed = 0.0;
                    t.link_expired = expired;
                });
                let ev = match &task {
                    Some(t) if expired => Event::LinkExpired { id, referer: t.referer.clone() },
                    _ => Event::Failed { id, error: msg },
                };
                (task, Some(ev))
            }
        };
        self.persist();
        // Leave the running set before notifying, so a listener can restart it right away.
        self.running.lock().unwrap().remove(&id);
        if let Some(task) = task {
            self.emit(Event::Updated { task });
        }
        if let Some(e) = extra {
            self.emit(e);
        }
    }

    fn spawn_ticker(self: &Arc<Self>, id: u64, src: Source, stop: CancellationToken) -> tokio::task::JoinHandle<()> {
        let me = self.clone();
        self.rt.spawn(async move {
            let mut last_t = Instant::now();
            let mut last_b = src.received();
            let mut speed = 0.0f64;
            let mut ticks = 0u32;
            loop {
                tokio::select! {
                    _ = stop.cancelled() => break,
                    _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                }
                let now = Instant::now();
                let b = src.received();
                let inst = (b - last_b) as f64 / now.duration_since(last_t).as_secs_f64().max(0.001);
                speed = if ticks == 0 { inst } else { speed * 0.7 + inst * 0.3 };
                (last_t, last_b) = (now, b);
                ticks += 1;
                let (downloaded, segments, connections, hls_done, hls_total) = match &src {
                    Source::File(s) => (s.downloaded(), s.segments(), s.active_count(), 0, 0),
                    Source::Hls(s) => (
                        s.written.load(Ordering::Relaxed),
                        vec![],
                        0,
                        s.done.load(Ordering::Relaxed),
                        s.total.load(Ordering::Relaxed),
                    ),
                };
                let Some(t) = me.update(id, |t| {
                    t.speed = speed;
                    t.downloaded = downloaded;
                    if !segments.is_empty() {
                        t.segments = segments.clone();
                    }
                    if t.kind == DownloadKind::Hls {
                        t.hls_done = hls_done;
                        t.hls_total = hls_total;
                    }
                }) else {
                    break;
                };
                me.emit(Event::Progress {
                    id,
                    downloaded,
                    size: t.size,
                    speed,
                    connections,
                    segments,
                    hls_done,
                    hls_total,
                });
                if ticks % 6 == 0 {
                    me.persist();
                }
            }
        })
    }

    async fn run_file(self: &Arc<Self>, id: u64, token: CancellationToken) -> Result<Outcome> {
        let s = self.settings();
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        let params = ReqParams::from_task(&t, &s.user_agent);
        let info = tokio::select! {
            _ = token.cancelled() => return Ok(Outcome::Cancelled),
            r = http::probe(&self.client, &t.url, &params) => r?,
        };

        // A partially downloaded file whose link now points to something else: the
        // address most likely expired (servers often answer with an HTML page).
        let has_progress = t.progress_bytes() > 0 && t.part_path().exists();
        let html_now = info.mime.as_deref().is_some_and(|m| m.starts_with("text/html"));
        let html_before = t.mime.as_deref().is_some_and(|m| m.starts_with("text/html"));
        if has_progress && ((t.size.is_some() && info.size != t.size) || (html_now && !html_before)) {
            return Err(Error::RemoteChanged);
        }

        // Keep the previous progress only if the remote file is still the same.
        let mut segments = t.segments.clone();
        let changed = (t.size.is_some() && info.size != t.size)
            || (t.etag.is_some() && info.etag.is_some() && t.etag != info.etag)
            || !info.resumable
            || !t.part_path().exists();
        if changed && !segments.is_empty() {
            tracing::info!("download {id}: bắt đầu lại từ đầu (file thay đổi hoặc không hỗ trợ resume)");
            segments.clear();
        }
        let fresh = segments.is_empty();
        let connections = if t.connections > 0 { t.connections } else { s.connections }.clamp(1, 32) as usize;
        if fresh {
            segments = engine::initial_segments(info.size, info.resumable, connections);
        }

        // Use the server's file name for downloads whose name was guessed from the URL.
        let mut new_name = None;
        if fresh && t.auto_name && t.downloaded == 0 {
            if let Some(n) = info.file_name.as_ref().filter(|n| **n != t.file_name) {
                let taken: Vec<PathBuf> = self.tasks().iter().filter(|o| o.id != id).map(Task::final_path).collect();
                let p = util::unique_path(&t.save_dir, n, |p| taken.iter().any(|x| x == p));
                new_name = Some(p.file_name().unwrap().to_string_lossy().into_owned());
            }
        }

        let t = self
            .update_emit(id, |t| {
                t.size = info.size;
                t.resumable = info.resumable;
                t.etag = info.etag.clone();
                t.last_modified = info.last_modified.clone();
                if t.mime.is_none() {
                    t.mime = info.mime.clone();
                }
                t.segments = segments.clone();
                t.status = Status::Downloading;
                t.auto_name = false;
                if let Some(n) = new_name.clone() {
                    t.category = category::for_file_name(&n).to_string();
                    t.file_name = n;
                }
            })
            .ok_or(Error::NotFound(id))?;

        std::fs::create_dir_all(&t.save_dir)?;
        let part = t.part_path();
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(fresh).open(&part)?;
        if let Some(size) = info.size {
            file.set_len(size)?;
        }

        let shared = Arc::new(Shared::new(&segments));
        let task_limit = Arc::new(Limiter::new(t.speed_limit));
        self.task_limiters.lock().unwrap().insert(id, task_limit.clone());
        let ctx = Arc::new(engine::Ctx {
            client: self.client.clone(),
            params,
            url: info.final_url.clone(),
            file: Arc::new(file),
            global_limit: self.limiter.clone(),
            task_limit,
            cancel: token.clone(),
            connections,
            resumable: info.resumable,
            max_retries: s.max_retries,
            read_timeout: Duration::from_secs(s.timeout_secs.max(5)),
        });
        let stop_tick = CancellationToken::new();
        let ticker = self.spawn_ticker(id, Source::File(shared.clone()), stop_tick.clone());
        let out = engine::run(ctx, shared.clone()).await;
        self.task_limiters.lock().unwrap().remove(&id);
        stop_tick.cancel();
        let _ = ticker.await;

        let segs = shared.segments();
        let downloaded = segs.iter().map(Segment::done).sum();
        self.update(id, |t| {
            t.segments = segs;
            t.downloaded = downloaded;
        });
        let out = out?;
        if out == Outcome::Completed {
            self.finish_file(id, &part, None).await?;
        }
        Ok(out)
    }

    /// Move the finished partial file to its final name (or remux it).
    async fn finish_file(&self, id: u64, part: &Path, remux_with: Option<PathBuf>) -> Result<()> {
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        let mut target = t.final_path();
        if target.exists() {
            target = util::unique_path(&t.save_dir, &t.file_name, |_| false);
        }
        match remux_with {
            Some(ff) => {
                hls::remux(&ff, part, &target).await?;
                let _ = std::fs::remove_file(part);
            }
            None => std::fs::rename(part, &target)?,
        }
        let name = target.file_name().unwrap().to_string_lossy().into_owned();
        self.update(id, |t| t.file_name = name);
        Ok(())
    }

    async fn run_hls(self: &Arc<Self>, id: u64, token: CancellationToken) -> Result<Outcome> {
        let s = self.settings();
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        std::fs::create_dir_all(&t.save_dir)?;
        let part = t.part_path();
        let (resume_done, resume_bytes) = if part.exists() { (t.hls_done, t.downloaded) } else { (0, 0) };
        let ctx = Arc::new(hls::HlsCtx {
            client: self.client.clone(),
            params: ReqParams::from_task(&t, &s.user_agent),
            url: t.url.clone(),
            part_path: part.clone(),
            global_limit: self.limiter.clone(),
            cancel: token.clone(),
            connections: if t.connections > 0 { t.connections } else { s.connections }.clamp(1, 16) as usize,
            max_retries: s.max_retries,
            read_timeout: Duration::from_secs(s.timeout_secs.max(5)),
            resume_done,
            resume_bytes,
        });
        let shared = Arc::new(HlsShared {
            done: Default::default(),
            total: Default::default(),
            written: AtomicU64::new(resume_bytes),
            received: Default::default(),
        });
        self.update_emit(id, |t| {
            t.status = Status::Downloading;
            t.resumable = true;
            t.size = None;
        });
        let stop_tick = CancellationToken::new();
        let ticker = self.spawn_ticker(id, Source::Hls(shared.clone()), stop_tick.clone());
        let out = hls::run(ctx, shared.clone()).await;
        stop_tick.cancel();
        let _ = ticker.await;
        let (done, total, written) =
            (shared.done.load(Ordering::Relaxed), shared.total.load(Ordering::Relaxed), shared.written.load(Ordering::Relaxed));
        self.update(id, |t| {
            t.hls_done = done;
            t.hls_total = total;
            t.downloaded = written;
        });
        let out = out?;
        if out == Outcome::Completed {
            self.update_emit(id, |t| t.status = Status::Assembling);
            match hls::find_ffmpeg(&s.ffmpeg_path) {
                Some(ff) => self.finish_file(id, &part, Some(ff)).await?,
                None => {
                    // No ffmpeg: keep the MPEG-TS stream as is.
                    self.update(id, |t| {
                        let (stem, _) = util::split_ext(&t.file_name);
                        t.file_name = format!("{stem}.ts");
                    });
                    self.finish_file(id, &part, None).await?;
                }
            }
            self.update(id, |t| t.size = Some(written));
        }
        Ok(out)
    }
}
