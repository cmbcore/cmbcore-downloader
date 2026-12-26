use crate::engine::{self, Outcome, Shared};
use crate::error::{Error, Result};
use crate::hls::{self, HlsShared};
use crate::http::{self, ProbeInfo, ReqParams};
use crate::limiter::Limiter;
use crate::settings::{data_dir, Settings};
use crate::store::Store;
use crate::task::{DownloadKind, Segment, Status, Task};
use crate::util;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};
use tokio::runtime::Handle;
use tokio::sync::broadcast;
use tokio_util::sync::CancellationToken;

pub use crate::settings::MAIN_QUEUE;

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
    pub format: Option<String>,
    pub playlist: Option<String>,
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
    Queue { id: String, running: bool },
    QueueDone { id: String },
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
    client: RwLock<reqwest::Client>,
    limiter: Arc<Limiter>,
    events: broadcast::Sender<Event>,
    next_id: AtomicU64,
    running_queues: Mutex<HashSet<String>>,
    host_limits: Mutex<HashMap<String, Arc<tokio::sync::Semaphore>>>,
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
            client: RwLock::new(http::build_client(&settings)),
            limiter: Arc::new(Limiter::new(settings.speed_limit_bps())),
            settings: RwLock::new(settings),
            data_dir: dir,
            tasks: Mutex::new(tasks),
            running: Mutex::new(HashMap::new()),
            store,
            events,
            next_id: AtomicU64::new(next),
            running_queues: Mutex::new(HashSet::new()),
            host_limits: Mutex::new(HashMap::new()),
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

    /// HLS playlist captured by the browser for a task (see `AddRequest::playlist`).
    fn playlist_path(&self, id: u64) -> PathBuf {
        self.data_dir.join("playlists").join(format!("{id}.m3u8"))
    }

    pub fn settings(&self) -> Settings {
        self.settings.read().unwrap().clone()
    }

    pub fn set_settings(&self, mut s: Settings) -> Result<()> {
        s.normalize();
        s.save(&self.data_dir.join("settings.json"))?;
        self.limiter.set_rate(s.speed_limit_bps());
        let old = self.settings();
        if old.proxy_mode != s.proxy_mode || old.proxy_url != s.proxy_url || old.proxy_user != s.proxy_user
            || old.proxy_pass != s.proxy_pass || old.timeout_secs != s.timeout_secs
        {
            *self.client.write().unwrap() = http::build_client(&s);
        }
        if old.max_conns_per_host != s.max_conns_per_host {
            self.host_limits.lock().unwrap().clear();
        }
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

    fn client(&self) -> reqwest::Client {
        self.client.read().unwrap().clone()
    }

    /// A Site Grabber using the configured proxy / user agent.
    pub fn grabber(&self, opts: crate::grabber::GrabOptions) -> crate::grabber::Grabber {
        crate::grabber::Grabber::new(self.client(), opts, &self.settings().user_agent)
    }

    pub fn queue_running(&self, id: &str) -> bool {
        self.running_queues.lock().unwrap().contains(id)
    }

    pub fn running_queues(&self) -> Vec<String> {
        self.running_queues.lock().unwrap().iter().cloned().collect()
    }

    /// Semaphore limiting connections to one host (None = unlimited).
    fn host_limit(&self, url: &str) -> Option<Arc<tokio::sync::Semaphore>> {
        let max = self.settings().max_conns_per_host;
        if max == 0 {
            return None;
        }
        let host = url::Url::parse(url).ok()?.host_str()?.to_ascii_lowercase();
        Some(self.host_limits.lock().unwrap().entry(host).or_insert_with(|| Arc::new(tokio::sync::Semaphore::new(max as usize))).clone())
    }

    /// An existing download of the same URL or target file.
    pub fn find_duplicate(&self, url: &str, path: Option<&Path>) -> Option<Task> {
        self.tasks.lock().unwrap().iter().find(|t| t.url == url || path.is_some_and(|p| t.final_path() == p)).cloned()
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
        let snapshot: Vec<Task> = self.tasks().into_iter().map(Task::for_disk).collect();
        self.store.save(&snapshot);
    }

    // ---------------------------------------------------------------- probing

    pub async fn probe(&self, url: &str, referer: Option<String>, cookies: Option<String>, user_agent: Option<String>) -> Result<ProbeInfo> {
        let s = self.settings();
        let ua = user_agent.filter(|u| !u.is_empty()).unwrap_or_else(|| s.user_agent.clone());
        let mut params = ReqParams { referer, cookies, user_agent: ua, headers: vec![], auth: s.login_for(url) };
        if url.starts_with("ftp://") {
            return crate::ftp::probe(url, &params).await;
        }
        http::probe_any_agent(&self.client(), url, &mut params).await
    }

    /// Category and default folder for a file name.
    pub fn suggest_dir(&self, file_name: &str) -> (String, PathBuf) {
        let s = self.settings();
        let cat = s.category_for(file_name);
        let dir = s.dir_for_category(&cat);
        (cat, dir)
    }

    // ---------------------------------------------------------------- add / remove

    pub fn add(self: &Arc<Self>, req: AddRequest) -> Result<Task> {
        let url = req.url.trim().to_string();
        let parsed = url::Url::parse(&url).map_err(|e| Error::BadUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https" | "ftp") {
            return Err(Error::BadUrl(format!("giao thức {} chưa được hỗ trợ", parsed.scheme())));
        }
        let url_name = util::filename_from_url(&url);
        let given = req.file_name.as_deref().map(util::sanitize_filename).filter(|s| !s.is_empty());
        // A name that is only the last URL segment (what the browser extension sends when it
        // knows nothing better) is a guess too: the server's name replaces it.
        let auto_name = given.is_none() || given == url_name;
        let mut name = given.or(url_name).unwrap_or_else(|| "download".into());
        if req.kind == DownloadKind::File {
            name = util::with_mime_ext(name, req.mime.as_deref());
        } else {
            let (stem, ext) = util::split_ext(&name);
            if ext.is_empty() || ext.eq_ignore_ascii_case(".m3u8") || ext.eq_ignore_ascii_case(".m3u") {
                name = format!("{stem}.mp4");
            }
        }
        let cat = self.settings().category_for(&name);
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
            queue_pos: util::now_ms(),
            error: None,
            connections: 0,
            speed_limit: 0,
            hls_done: 0,
            hls_total: 0,
            tracks: vec![],
            auto_name,
            link_expired: false,
            format: req.format,
            streams: vec![],
            note: None,
            speed: 0.0,
        };
        if let Some(p) = req.playlist.as_deref().filter(|p| p.trim_start().starts_with("#EXTM3U")) {
            let path = self.playlist_path(task.id);
            let _ = std::fs::create_dir_all(path.parent().unwrap());
            std::fs::write(&path, p)?;
        }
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

    /// Add downloads from a backup (skips URLs already in the list). Returns how many were added.
    pub fn import_tasks(&self, list: Vec<Task>) -> usize {
        let mut n = 0;
        {
            let mut tasks = self.tasks.lock().unwrap();
            for mut t in list {
                if tasks.iter().any(|x| x.url == t.url && x.file_name == t.file_name) {
                    continue;
                }
                t.id = self.next_id.fetch_add(1, Ordering::Relaxed);
                t.speed = 0.0;
                if t.status.is_active() {
                    t.status = Status::Paused;
                }
                tasks.push(t.clone());
                self.emit(Event::Added { task: t });
                n += 1;
            }
        }
        self.persist();
        n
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
            let _ = std::fs::remove_file(self.playlist_path(t.id));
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
        let queues: Vec<String> = self.running_queues.lock().unwrap().drain().collect();
        for id in queues {
            self.emit(Event::Queue { id, running: false });
        }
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
                t.tracks.clear();
                t.streams.clear();
                t.status = Status::Queued;
                t.completed_at = None;
                t.error = None;
            }) {
                let _ = std::fs::remove_file(t.part_path());
                for i in 0..4 {
                    let _ = std::fs::remove_file(Self::stream_path(&t, i));
                }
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
        let mut next = self.tasks().iter().map(|t| t.queue_pos).max().unwrap_or(0) + 1;
        for &id in ids {
            let pos = next;
            next += 1;
            self.update_emit(id, |t| {
                t.queue = queue.clone();
                t.queue_pos = pos;
            });
        }
        self.persist();
        self.pump_queue();
    }

    /// Move downloads up (-1) or down (+1) inside their queue.
    pub fn move_in_queue(&self, ids: &[u64], delta: i32) {
        {
            let mut tasks = self.tasks.lock().unwrap();
            let Some(q) = tasks.iter().find(|t| ids.contains(&t.id)).and_then(|t| t.queue.clone()) else { return };
            let mut members: Vec<usize> = (0..tasks.len()).filter(|&i| tasks[i].queue.as_deref() == Some(q.as_str())).collect();
            members.sort_by_key(|&i| tasks[i].queue_pos);
            let mut order: Vec<u64> = members.iter().map(|&i| tasks[i].id).collect();
            let idxs: Vec<usize> = (0..order.len()).filter(|&k| ids.contains(&order[k])).collect();
            if delta < 0 {
                for k in idxs {
                    if k > 0 && !ids.contains(&order[k - 1]) {
                        order.swap(k, k - 1);
                    }
                }
            } else {
                for k in idxs.into_iter().rev() {
                    if k + 1 < order.len() && !ids.contains(&order[k + 1]) {
                        order.swap(k, k + 1);
                    }
                }
            }
            for (pos, id) in order.iter().enumerate() {
                if let Some(t) = tasks.iter_mut().find(|t| t.id == *id) {
                    t.queue_pos = pos as i64;
                }
            }
        }
        for t in self.tasks().into_iter().filter(|t| t.queue.is_some()) {
            self.emit(Event::Updated { task: t });
        }
        self.persist();
    }

    pub fn start_queue(self: &Arc<Self>, id: &str) {
        let s = self.settings();
        let retry = s.queue(id).map_or(true, |q| q.retry_failed);
        if retry {
            let failed: Vec<u64> = self
                .tasks()
                .iter()
                .filter(|t| t.queue.as_deref() == Some(id) && t.status == Status::Error && !t.link_expired)
                .map(|t| t.id)
                .collect();
            for tid in failed {
                self.update_emit(tid, |t| t.status = Status::Paused);
            }
        }
        self.running_queues.lock().unwrap().insert(id.to_string());
        self.emit(Event::Queue { id: id.to_string(), running: true });
        self.pump_queue();
    }

    pub fn stop_queue(&self, id: &str) {
        self.running_queues.lock().unwrap().remove(id);
        self.emit(Event::Queue { id: id.to_string(), running: false });
        let in_queue: Vec<u64> = self.tasks().iter().filter(|t| t.queue.as_deref() == Some(id)).map(|t| t.id).collect();
        for tid in in_queue {
            self.stop(tid);
        }
    }

    fn pump_queue(self: &Arc<Self>) {
        let queues = self.running_queues();
        if queues.is_empty() {
            return;
        }
        let s = self.settings();
        let mut tasks = self.tasks();
        tasks.sort_by_key(|t| t.queue_pos);
        let running: Vec<u64> = self.running.lock().unwrap().keys().copied().collect();
        for qid in queues {
            let max = s.queue(&qid).map_or(4, |q| q.max_concurrent.max(1)) as usize;
            let in_queue = |t: &&Task| t.queue.as_deref() == Some(qid.as_str());
            let active = tasks.iter().filter(in_queue).filter(|t| running.contains(&t.id)).count();
            let pending: Vec<u64> = tasks
                .iter()
                .filter(in_queue)
                .filter(|t| t.status != Status::Completed && t.status != Status::Error && !running.contains(&t.id))
                .map(|t| t.id)
                .collect();
            if pending.is_empty() && active == 0 {
                self.running_queues.lock().unwrap().remove(&qid);
                self.emit(Event::Queue { id: qid.clone(), running: false });
                self.emit(Event::QueueDone { id: qid });
                continue;
            }
            for id in pending.into_iter().take(max.saturating_sub(active)) {
                self.start(id);
            }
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
            DownloadKind::Hls | DownloadKind::Dash => self.run_stream(id, token).await,
            DownloadKind::Ytdlp => self.run_ytdlp(id, token).await,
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
                // yt-dlp downloads fetch fresh addresses on every start: never "expired".
                let expired = e.is_link_expired() && t.kind != DownloadKind::Ytdlp;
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
                    if t.kind != DownloadKind::File {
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
        let mut params = ReqParams::from_task(&t, &s);
        let info = tokio::select! {
            _ = token.cancelled() => return Ok(Outcome::Cancelled),
            r = async {
                if t.url.starts_with("ftp://") { crate::ftp::probe(&t.url, &params).await } else { http::probe_any_agent(&self.client(), &t.url, &mut params).await }
            } => r?,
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
        // A name chosen by the user keeps its stem but gets an extension when it has none.
        let mut new_name = None;
        if fresh && t.downloaded == 0 {
            let wanted = if t.auto_name {
                info.file_name.clone()
            } else if util::ext_of(&t.file_name).is_none() {
                info.file_name
                    .as_deref()
                    .and_then(util::ext_of)
                    .or_else(|| info.mime.as_deref().and_then(util::ext_for_mime))
                    .map(|ext| format!("{}.{ext}", t.file_name))
            } else {
                None
            };
            if let Some(n) = wanted.as_ref().filter(|n| **n != t.file_name) {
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
                    t.category = s.category_for(&n);
                    t.file_name = n;
                }
            })
            .ok_or(Error::NotFound(id))?;

        std::fs::create_dir_all(&t.save_dir)?;
        let part = t.part_path();
        if let (true, Some(size)) = (s.check_disk_space, info.size) {
            let already = if part.exists() { std::fs::metadata(&part).map(|m| m.len()).unwrap_or(0) } else { 0 };
            if let Some(free) = util::free_space(&t.save_dir) {
                if size.saturating_sub(already) > free {
                    return Err(Error::DiskFull { need: size - already, free });
                }
            }
        }
        let file = std::fs::OpenOptions::new().create(true).write(true).truncate(fresh).open(&part)?;
        if let Some(size) = info.size {
            file.set_len(size)?;
        }

        let shared = Arc::new(Shared::new(&segments));
        let task_limit = Arc::new(Limiter::new(t.speed_limit));
        self.task_limiters.lock().unwrap().insert(id, task_limit.clone());
        let ctx = Arc::new(engine::Ctx {
            client: self.client(),
            params,
            url: info.final_url.clone(),
            file: Arc::new(file),
            global_limit: self.limiter.clone(),
            task_limit,
            cancel: token.clone(),
            connections,
            host_limit: self.host_limit(&info.final_url),
            resumable: info.resumable,
            max_retries: s.max_retries,
            read_timeout: Duration::from_secs(s.timeout_secs.max(5)),
            max_request: 0,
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

    /// Make sure yt-dlp is present and recent (background check at start-up).
    pub async fn prepare_ytdlp(&self) {
        let s = self.settings();
        if let Err(e) = crate::ytdlp::ensure(&self.client(), &s.ytdlp_path, false).await {
            tracing::warn!("{e}");
        }
    }

    /// Make sure ffmpeg is available, downloading the managed copy (background, at start-up).
    pub async fn prepare_ffmpeg(&self) {
        let s = self.settings();
        if let Err(e) = crate::ffmpeg::ensure(&self.client(), &s.ffmpeg_path, |_, _| {}).await {
            tracing::warn!("{e}");
        }
    }

    /// ffmpeg for download `id`, fetching the managed copy when none is found (shown in
    /// the task's status as "ffmpeg:<percent>"). `None`: the download was cancelled.
    async fn ensure_ffmpeg(&self, id: u64, token: &CancellationToken) -> Option<Result<PathBuf>> {
        let s = self.settings();
        if let Some(p) = crate::ffmpeg::find(&s.ffmpeg_path) {
            return Some(Ok(p));
        }
        let prev = self.task(id).and_then(|t| t.note);
        self.update_emit(id, |t| t.note = Some("ffmpeg".into()));
        let client = self.client();
        let mut last = (Instant::now(), u64::MAX);
        let res = tokio::select! {
            _ = token.cancelled() => None,
            r = crate::ffmpeg::ensure(&client, &s.ffmpeg_path, |got, total| {
                let pct = total.filter(|t| *t > 0).map_or(0, |t| got * 100 / t);
                if pct != last.1 && last.0.elapsed() >= Duration::from_millis(300) {
                    last = (Instant::now(), pct);
                    self.update_emit(id, |t| t.note = Some(format!("ffmpeg:{pct}")));
                }
            }) => Some(r),
        };
        self.update_emit(id, |t| t.note = prev);
        res
    }

    /// A video page (YouTube...) through yt-dlp. yt-dlp resolves the streams; plain HTTPS
    /// streams are then fetched by our multi-connection engine (segments, like a normal
    /// file) and merged with ffmpeg. Anything else is left to yt-dlp itself.
    async fn run_ytdlp(self: &Arc<Self>, id: u64, token: CancellationToken) -> Result<Outcome> {
        use crate::ytdlp;
        let s = self.settings();
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        std::fs::create_dir_all(&t.save_dir)?;
        let format = t.format.clone().filter(|f| !f.is_empty()).unwrap_or_else(|| "bv*+ba/b".into());
        let proxy = (s.proxy_mode == "manual" && !s.proxy_url.trim().is_empty()).then(|| {
            let url = s.proxy_url.trim().to_string();
            match (url::Url::parse(&url), s.proxy_user.is_empty()) {
                (Ok(mut u), false) => {
                    let _ = u.set_username(&s.proxy_user);
                    let _ = u.set_password(Some(&s.proxy_pass));
                    u.to_string()
                }
                _ => url,
            }
        });
        let header = t.cookies.as_deref().filter(|c| !c.trim().is_empty());
        if !ytdlp::is_youtube(&t.url) {
            return self.run_ytdlp_as(id, &t, &format, proxy, header, &token).await;
        }
        // YouTube: anonymous first. The browser's session is only used when the visitor is
        // refused as a bot, and only if the user allowed it.
        match self.run_ytdlp_as(id, &t, &format, proxy.clone(), None, &token).await {
            Err(e) if ytdlp::is_bot_check(&e) => {
                tracing::warn!("download {id}: {e}");
                if !s.youtube_session {
                    return Err(Error::Other(ytdlp::BOT_CHECK_OFF.into()));
                }
                let Some(header) = header else {
                    return Err(Error::Other(ytdlp::BOT_CHECK_NO_SESSION.into()));
                };
                tracing::info!("download {id}: retrying with the browser's YouTube session");
                match self.run_ytdlp_as(id, &t, &format, proxy, Some(header), &token).await {
                    Err(e) if ytdlp::is_bot_check(&e) => Err(Error::Other(ytdlp::BOT_CHECK_REFUSED.into())),
                    other => other,
                }
            }
            other => other,
        }
    }

    /// yt-dlp with the given `Cookie` header, handed over in a file that is removed afterwards.
    async fn run_ytdlp_as(self: &Arc<Self>, id: u64, t: &Task, format: &str, proxy: Option<String>, cookies: Option<&str>, token: &CancellationToken) -> Result<Outcome> {
        use crate::ytdlp;
        let cookie_file = self.data_dir.join("tools").join(format!("cookies-{id}.txt"));
        let cookies = cookies.and_then(|c| match ytdlp::write_cookie_file(&t.url, c, &cookie_file) {
            Ok(()) => Some(cookie_file.clone()),
            Err(e) => {
                tracing::warn!("cookie file: {e}");
                None
            }
        });
        let opts = ytdlp::Opts { proxy, cookies };
        let res = self.run_ytdlp_with(id, t, format, &opts, token).await;
        let _ = std::fs::remove_file(&cookie_file);
        res
    }

    /// Cookie files (`cookies-<id>.txt`) of downloads cut short by a crash or a shutdown.
    /// Call it before any download starts.
    pub fn remove_leftover_cookie_files(&self) {
        for f in std::fs::read_dir(self.data_dir.join("tools")).into_iter().flatten().flatten() {
            let name = f.file_name().to_string_lossy().into_owned();
            let id = name.strip_prefix("cookies-").and_then(|n| n.strip_suffix(".txt"));
            if id.is_some_and(|i| i.parse::<u64>().is_ok()) {
                if let Err(e) = std::fs::remove_file(f.path()) {
                    tracing::warn!("{name}: {e}");
                }
            }
        }
    }

    async fn run_ytdlp_with(self: &Arc<Self>, id: u64, t: &Task, format: &str, opts: &crate::ytdlp::Opts, token: &CancellationToken) -> Result<Outcome> {
        use crate::ytdlp;
        let s = self.settings();
        let mut force_update = false;
        for attempt in 0..2 {
            self.update_emit(id, |t| {
                t.status = Status::Connecting;
                t.note = Some("extracting".into());
            });
            let client = self.client();
            let exe = tokio::select! {
                _ = token.cancelled() => return Ok(Outcome::Cancelled),
                r = ytdlp::ensure(&client, &s.ytdlp_path, force_update) => r?,
            };
            let res = match ytdlp::resolve(&exe, &t.url, format, opts, token).await {
                Ok(None) => return Ok(Outcome::Cancelled),
                Ok(Some(streams)) if !streams.is_empty() && streams.iter().all(ytdlp::Stream::is_direct) => {
                    match self.ytdlp_direct(id, streams, token).await {
                        // The CDN wants something only yt-dlp sends (cookies, signed headers...).
                        Err(Error::Status(401 | 403)) => {
                            tracing::warn!("download {id}: direct streams refused, letting yt-dlp download");
                            self.update(id, |t| {
                                t.streams.clear();
                                t.segments.clear();
                            });
                            self.ytdlp_cli(id, &exe, format, opts.clone(), token).await
                        }
                        other => other,
                    }
                }
                Ok(Some(_)) => self.ytdlp_cli(id, &exe, format, opts.clone(), token).await,
                Err(e) => Err(e),
            };
            match res {
                Err(e) if attempt == 0 && s.ytdlp_path.trim().is_empty() && ytdlp::needs_update(&e) => {
                    tracing::warn!("download {id}: {e}; updating yt-dlp and retrying");
                    force_update = true;
                }
                other => {
                    self.update(id, |t| t.note = None);
                    return other;
                }
            }
        }
        unreachable!()
    }

    /// Track file of stream `i` next to the partial file.
    fn stream_path(t: &Task, i: usize) -> PathBuf {
        let mut p = t.part_path().into_os_string();
        p.push(format!(".s{i}"));
        p.into()
    }

    /// Download yt-dlp's direct streams with the segmented engine, then merge them.
    async fn ytdlp_direct(self: &Arc<Self>, id: u64, streams: Vec<crate::ytdlp::Stream>, token: &CancellationToken) -> Result<Outcome> {
        use crate::task::StreamState;
        let s = self.settings();
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        let client = self.client();
        let params_for = |st: &crate::ytdlp::Stream| {
            let ua = st.headers.iter().find(|(k, _)| k.eq_ignore_ascii_case("user-agent")).map(|(_, v)| v.clone()).unwrap_or_else(|| s.user_agent.clone());
            ReqParams { referer: None, cookies: None, user_agent: ua, headers: st.headers.iter().filter(|(k, _)| !k.eq_ignore_ascii_case("user-agent")).cloned().collect(), auth: None }
        };
        // YouTube's addresses only become valid a few seconds after they were issued.
        if let Some(at) = streams.iter().filter_map(|x| x.available_at).max() {
            // Count down in the window, one second at a time.
            loop {
                let left_ms = at * 1000 + 300 - util::now_ms();
                if left_ms <= 0 {
                    break;
                }
                let secs = (left_ms + 999) / 1000;
                self.update_emit(id, |t| t.note = Some(format!("wait:{secs}")));
                tokio::select! {
                    _ = token.cancelled() => return Ok(Outcome::Cancelled),
                    _ = tokio::time::sleep(Duration::from_millis((left_ms as u64).min(1000))) => {}
                }
            }
        }
        // Probe every stream first: the total size is known before the first byte (like IDM).
        let mut infos = vec![];
        for st in &streams {
            let params = params_for(st);
            let info = tokio::select! {
                _ = token.cancelled() => return Ok(Outcome::Cancelled),
                r = http::probe(&client, &st.url, &params) => r?,
            };
            infos.push(info);
        }
        // Keep the saved progress only for the very same streams.
        let mut states: Vec<StreamState> = t.streams.clone();
        let same = states.len() == streams.len()
            && states.iter().zip(&streams).zip(&infos).enumerate().all(|(i, ((st, sr), inf))| {
                st.format_id == sr.format_id && st.size == inf.size && (st.done || Self::stream_path(&t, i).exists())
            });
        if !same {
            let connections = if t.connections > 0 { t.connections } else { s.connections }.clamp(1, 32) as usize;
            states = streams
                .iter()
                .zip(&infos)
                .map(|(sr, inf)| StreamState {
                    format_id: sr.format_id.clone(),
                    size: inf.size,
                    resumable: inf.resumable,
                    segments: engine::initial_segments(inf.size, inf.resumable, connections),
                    done: false,
                })
                .collect();
        }
        let total: Option<u64> = states.iter().map(|x| x.size).sum();
        let n = states.len();
        self.update_emit(id, |t| {
            t.streams = states.clone();
            t.size = total;
            t.resumable = states.iter().all(|x| x.resumable);
            t.status = Status::Downloading;
        });
        if let (true, Some(size)) = (s.check_disk_space, total) {
            if let Some(free) = util::free_space(&t.save_dir) {
                let have: u64 = states.iter().flat_map(|x| x.segments.iter()).map(Segment::done).sum();
                if size.saturating_sub(have) > free {
                    return Err(Error::DiskFull { need: size - have, free });
                }
            }
        }
        // Segments of all streams laid out one after another, for the segment bar.
        let combined = |states: &[StreamState]| -> Vec<Segment> {
            let mut off = 0u64;
            let mut out = vec![];
            for st in states {
                out.extend(st.segments.iter().map(|g| Segment {
                    start: g.start.saturating_add(off),
                    end: if g.end == u64::MAX { u64::MAX } else { g.end + off },
                    pos: g.pos.saturating_add(off),
                }));
                off = off.saturating_add(st.size.unwrap_or_else(|| st.segments.iter().map(|g| g.pos).max().unwrap_or(0)));
            }
            out
        };
        let task_limit = Arc::new(Limiter::new(t.speed_limit));
        self.task_limiters.lock().unwrap().insert(id, task_limit.clone());
        let result = async {
            for i in 0..n {
                if states[i].done {
                    continue;
                }
                let label = if streams[i].audio_only { "audio" } else { "video" };
                self.update_emit(id, |t| t.note = Some(format!("{label}:{}/{n}", i + 1)));
                let path = Self::stream_path(&t, i);
                let fresh = states[i].segments.iter().all(|g| g.pos == g.start);
                let file = std::fs::OpenOptions::new().create(true).write(true).truncate(fresh).open(&path)?;
                if let Some(size) = states[i].size {
                    file.set_len(size)?;
                }
                let shared = Arc::new(Shared::new(&states[i].segments));
                let connections = if t.connections > 0 { t.connections } else { s.connections }.clamp(1, 32) as usize;
                let ctx = Arc::new(engine::Ctx {
                    client: client.clone(),
                    params: params_for(&streams[i]),
                    url: infos[i].final_url.clone(),
                    file: Arc::new(file),
                    global_limit: self.limiter.clone(),
                    task_limit: task_limit.clone(),
                    cancel: token.clone(),
                    connections,
                    host_limit: self.host_limit(&infos[i].final_url),
                    resumable: states[i].resumable,
                    max_retries: s.max_retries,
                    read_timeout: Duration::from_secs(s.timeout_secs.max(5)),
                    // YouTube serves small ranges at full speed and throttles large ones.
                    max_request: streams[i].chunk_size.unwrap_or(10 * 1024 * 1024),
                });
                // Progress of all streams together.
                let stop_tick = CancellationToken::new();
                let ticker = {
                    let (me, shared, stop, mut st) = (self.clone(), shared.clone(), stop_tick.clone(), states.clone());
                    self.rt.spawn(async move {
                        let (mut last_t, mut last_b, mut speed) = (Instant::now(), 0u64, 0.0f64);
                        loop {
                            tokio::select! {
                                _ = stop.cancelled() => break,
                                _ = tokio::time::sleep(Duration::from_millis(500)) => {}
                            }
                            st[i].segments = shared.segments();
                            let b = shared.received.load(Ordering::Relaxed);
                            let now = Instant::now();
                            let inst = (b - last_b) as f64 / now.duration_since(last_t).as_secs_f64().max(0.001);
                            speed = if last_b == 0 { inst } else { speed * 0.7 + inst * 0.3 };
                            (last_t, last_b) = (now, b);
                            let segments = combined(&st);
                            let downloaded: u64 = segments.iter().map(Segment::done).sum();
                            let Some(t) = me.update(id, |t| {
                                t.speed = speed;
                                t.downloaded = downloaded;
                                t.segments = segments.clone();
                                t.streams = st.clone();
                            }) else { break };
                            me.emit(Event::Progress { id, downloaded, size: t.size, speed, connections: shared.active_count(), segments, hls_done: i, hls_total: n });
                        }
                    })
                };
                let out = engine::run(ctx, shared.clone()).await;
                stop_tick.cancel();
                let _ = ticker.await;
                states[i].segments = shared.segments();
                if states[i].size.is_none() {
                    states[i].size = Some(states[i].segments.iter().map(|g| g.pos).max().unwrap_or(0));
                }
                states[i].done = out.as_ref().is_ok_and(|o| *o == Outcome::Completed);
                let segs = combined(&states);
                self.update(id, |t| {
                    t.streams = states.clone();
                    t.segments = segs.clone();
                    t.downloaded = segs.iter().map(Segment::done).sum();
                });
                self.persist();
                if out? == Outcome::Cancelled {
                    return Ok(Outcome::Cancelled);
                }
            }
            Ok::<_, Error>(Outcome::Completed)
        }
        .await;
        self.task_limiters.lock().unwrap().remove(&id);
        if result? == Outcome::Cancelled {
            return Ok(Outcome::Cancelled);
        }

        // Merge (or rename a single stream) into the final file.
        self.update_emit(id, |t| {
            t.status = Status::Assembling;
            t.note = Some("merging".into());
            t.speed = 0.0;
        });
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        // A single stream is already a complete file: keep its real container.
        let mut name = t.file_name.clone();
        if n == 1 && !streams[0].ext.is_empty() {
            let (stem, ext) = util::split_ext(&name);
            if !ext.trim_start_matches('.').eq_ignore_ascii_case(&streams[0].ext) {
                name = format!("{stem}.{}", streams[0].ext);
            }
        }
        let dest = {
            let p = t.save_dir.join(&name);
            if p.exists() { util::unique_path(&t.save_dir, &name, |_| false) } else { p }
        };
        let paths: Vec<PathBuf> = (0..n).map(|i| Self::stream_path(&t, i)).collect();
        if n == 1 {
            std::fs::rename(&paths[0], &dest)?;
        } else {
            let ff = match self.ensure_ffmpeg(id, token).await {
                None => return Ok(Outcome::Cancelled),
                Some(r) => r?,
            };
            let inputs: Vec<&Path> = paths.iter().map(PathBuf::as_path).collect();
            hls::remux_many(&ff, &inputs, &dest).await?;
            for p in &paths {
                let _ = std::fs::remove_file(p);
            }
        }
        let size = std::fs::metadata(&dest).map(|m| m.len()).ok();
        let name = dest.file_name().unwrap().to_string_lossy().into_owned();
        self.update(id, |t| {
            t.file_name = name;
            t.size = size;
            t.downloaded = size.unwrap_or(t.downloaded);
            t.streams.clear();
            t.segments.clear();
        });
        Ok(Outcome::Completed)
    }

    /// Fallback: yt-dlp downloads by itself (HLS, DASH fragments, ...). One row per stream.
    async fn ytdlp_cli(self: &Arc<Self>, id: u64, exe: &Path, format: &str, opts: crate::ytdlp::Opts, token: &CancellationToken) -> Result<Outcome> {
        use crate::ytdlp;
        let s = self.settings();
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        let target = t.final_path();
        let estimate = t.size;
        // yt-dlp merges video + audio itself, with our ffmpeg (fetched if needed).
        let ffmpeg = match self.ensure_ffmpeg(id, token).await {
            None => return Ok(Outcome::Cancelled),
            Some(Ok(p)) => Some(p),
            Some(Err(e)) => {
                tracing::warn!("download {id}: {e}");
                None
            }
        };
        let rate_limit = if s.speed_limit_enabled { s.speed_limit_kbps * 1024 } else { 0 };
        self.update_emit(id, |t| t.resumable = true);
        let mut streams: Vec<(String, u64, Option<u64>)> = vec![];
        let mut stage: (usize, usize) = (0, 1);
        let mut last_emit = Instant::now() - Duration::from_secs(1);
        let job = ytdlp::Job { exe, url: &t.url, format, output: &target, ffmpeg: ffmpeg.as_deref(), rate_limit, opts };
        let res = ytdlp::run(&job, token, |ev| match ev {
            ytdlp::Event::Progress(p) => {
                match streams.iter_mut().find(|x| x.0 == p.format_id) {
                    Some(x) => (x.1, x.2) = (p.downloaded, p.total.or(x.2)),
                    None => streams.push((p.format_id.clone(), p.downloaded, p.total)),
                }
                if last_emit.elapsed() < Duration::from_millis(500) {
                    return;
                }
                last_emit = Instant::now();
                // One pseudo segment per stream, so the window lists them like connections.
                let mut off = 0u64;
                let segments: Vec<Segment> = streams
                    .iter()
                    .map(|x| {
                        let len = x.2.unwrap_or(x.1).max(x.1);
                        let g = Segment { start: off, end: off + len, pos: off + x.1 };
                        off += len;
                        g
                    })
                    .collect();
                let downloaded: u64 = streams.iter().map(|x| x.1).sum();
                let size = Some(estimate.unwrap_or(0).max(off)).filter(|v| *v > 0);
                if let Some(t) = self.update(id, |t| {
                    t.status = Status::Downloading;
                    t.downloaded = downloaded;
                    t.size = size;
                    t.speed = p.speed;
                    t.segments = segments.clone();
                }) {
                    self.emit(Event::Progress { id, downloaded, size: t.size, speed: p.speed, connections: 1, segments, hls_done: stage.0, hls_total: stage.1 });
                }
            }
            ytdlp::Event::Extracting => {
                self.update_emit(id, |t| t.note = Some("extracting".into()));
            }
            ytdlp::Event::Waiting(secs) => {
                self.update_emit(id, |t| t.note = Some(format!("wait:{secs}")));
            }
            ytdlp::Event::Stream(k, n) => {
                stage = (k, n);
                self.update_emit(id, |t| {
                    t.status = Status::Downloading;
                    t.note = Some(format!("stream:{k}/{n}"));
                });
            }
            ytdlp::Event::Postprocessing => {
                self.update_emit(id, |t| {
                    t.status = Status::Assembling;
                    t.note = Some("merging".into());
                    t.speed = 0.0;
                });
            }
        })
        .await?;
        if !res {
            return Ok(Outcome::Cancelled);
        }
        let size = std::fs::metadata(&target).map(|m| m.len()).ok();
        self.update(id, |t| {
            t.size = size;
            t.downloaded = size.unwrap_or(t.downloaded);
            t.segments.clear();
        });
        Ok(Outcome::Completed)
    }

    /// HLS and DASH: segment lists downloaded track by track, then muxed with ffmpeg.
    async fn run_stream(self: &Arc<Self>, id: u64, token: CancellationToken) -> Result<Outcome> {
        let s = self.settings();
        let t = self.task(id).ok_or(Error::NotFound(id))?;
        std::fs::create_dir_all(&t.save_dir)?;
        let part = t.part_path();
        let mut resume = t.tracks.clone();
        if resume.is_empty() && t.hls_done > 0 {
            resume = vec![(t.hls_done, t.downloaded)]; // saved by an older version
        }
        let ctx = Arc::new(hls::HlsCtx {
            client: self.client(),
            params: ReqParams::from_task(&t, &s),
            url: t.url.clone(),
            playlist: std::fs::read_to_string(self.playlist_path(id)).ok(),
            global_limit: self.limiter.clone(),
            cancel: token.clone(),
            connections: if t.connections > 0 { t.connections } else { s.connections }.clamp(1, 16) as usize,
            max_retries: s.max_retries,
            read_timeout: Duration::from_secs(s.timeout_secs.max(5)),
        });
        self.update_emit(id, |t| {
            t.status = Status::Connecting;
            t.resumable = true;
        });
        let tracks = tokio::select! {
            _ = token.cancelled() => return Ok(Outcome::Cancelled),
            r = async {
                if t.kind == DownloadKind::Dash {
                    let text = hls::fetch_text(&ctx, &t.url).await?;
                    let base = url::Url::parse(&t.url).map_err(|e| Error::BadUrl(e.to_string()))?;
                    Ok::<_, Error>(crate::dash::pick_tracks(crate::dash::parse(&text, &base)?, &part))
                } else {
                    // kind "hls": `format` is the picked quality ("720"); none = best.
                    let max_height = t.format.as_deref().and_then(|f| f.trim_end_matches('p').parse().ok());
                    hls::hls_tracks(&ctx, &part, max_height).await
                }
            } => r?,
        };
        // Resume state is only valid while every track file still exists.
        if !tracks.iter().all(|tr| tr.path.exists()) || resume.len() != tracks.len() {
            resume = vec![(0, 0); tracks.len()];
        }
        let shared = Arc::new(HlsShared::new(&resume));
        self.update_emit(id, |t| {
            t.status = Status::Downloading;
            t.size = None;
        });
        let stop_tick = CancellationToken::new();
        let ticker = self.spawn_ticker(id, Source::Hls(shared.clone()), stop_tick.clone());
        let out = hls::run_tracks(ctx, tracks.clone(), shared.clone()).await;
        stop_tick.cancel();
        let _ = ticker.await;
        let (done, total, written) =
            (shared.done.load(Ordering::Relaxed), shared.total.load(Ordering::Relaxed), shared.written.load(Ordering::Relaxed));
        let state = shared.tracks.lock().unwrap().clone();
        self.update(id, |t| {
            t.hls_done = done;
            t.hls_total = total;
            t.downloaded = written;
            t.tracks = state;
        });
        let out = out?;
        if out == Outcome::Completed {
            self.update_emit(id, |t| t.status = Status::Assembling);
            let ff = match self.ensure_ffmpeg(id, &token).await {
                None => return Ok(Outcome::Cancelled),
                Some(Ok(p)) => Some(p),
                Some(Err(e)) => {
                    tracing::warn!("download {id}: {e}");
                    None
                }
            };
            if tracks.len() == 1 {
                match ff {
                    Some(ff) => self.finish_file(id, &tracks[0].path, Some(ff)).await?,
                    None => {
                        // No ffmpeg: keep the stream as is (MPEG-TS for HLS).
                        let ext = if t.kind == DownloadKind::Dash { "mp4" } else { "ts" };
                        self.update(id, |t| {
                            let (stem, _) = util::split_ext(&t.file_name);
                            t.file_name = format!("{stem}.{ext}");
                        });
                        self.finish_file(id, &tracks[0].path, None).await?;
                    }
                }
            } else {
                let ff = ff.ok_or_else(|| Error::Other("Cần ffmpeg để ghép video và âm thanh (Tùy chọn → Chung → ffmpeg)".into()))?;
                let t = self.task(id).ok_or(Error::NotFound(id))?;
                let dest = if t.final_path().exists() { util::unique_path(&t.save_dir, &t.file_name, |_| false) } else { t.final_path() };
                let inputs: Vec<&Path> = tracks.iter().map(|tr| tr.path.as_path()).collect();
                hls::remux_many(&ff, &inputs, &dest).await?;
                for tr in &tracks {
                    let _ = std::fs::remove_file(&tr.path);
                }
                let name = dest.file_name().unwrap().to_string_lossy().to_string();
                self.update(id, |t| {
                    t.file_name = name;
                    t.tracks.clear();
                });
            }
            self.update(id, |t| t.size = Some(written));
        }
        Ok(out)
    }
}
