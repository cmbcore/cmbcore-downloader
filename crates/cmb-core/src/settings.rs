use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_CAPTURE_EXTS: &str = "3GP 7Z AAC ACE AIF APK ARJ ASF AVI BIN BZ2 EXE GZ GZIP IMG ISO LZH M4A M4V MKV MOV MP3 MP4 MPA MPE MPEG MPG MSI MSU OGG OGV PDF PLJ PPS PPT QT R0* R1* RA RAR RM RMVB SEA SIT SITX TAR TIF TIFF WAV WEBM WMA WMV XZ Z ZIP";
pub const MAIN_QUEUE: &str = "main";

/// A download category: matched by file extension, with its own folder.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CategoryDef {
    pub name: String,
    /// Lower-case extensions without dot; `r0*` style wildcards allowed.
    pub exts: Vec<String>,
    /// Folder for this category; `None` = `<download dir>\<name>`.
    pub dir: Option<PathBuf>,
}

impl Default for CategoryDef {
    fn default() -> Self {
        Self { name: String::new(), exts: vec![], dir: None }
    }
}

/// A download queue with its own schedule.
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct QueueDef {
    pub id: String,
    pub name: String,
    pub max_concurrent: u32,
    pub schedule_enabled: bool,
    /// "HH:MM"
    pub start_time: String,
    /// "HH:MM" or empty
    pub stop_time: String,
    /// 0 = Sunday ... 6 = Saturday; ignored when `once_date` is set
    pub days: Vec<u8>,
    /// "YYYY-MM-DD": run only once on that day
    pub once_date: String,
    /// "none" | "exit" | "sleep" | "hibernate" | "shutdown"
    pub on_done: String,
    /// Retry downloads that failed when the queue starts.
    pub retry_failed: bool,
}

impl Default for QueueDef {
    fn default() -> Self {
        Self {
            id: MAIN_QUEUE.into(),
            name: "Hàng đợi chính".into(),
            max_concurrent: 4,
            schedule_enabled: false,
            start_time: "02:00".into(),
            stop_time: String::new(),
            days: vec![0, 1, 2, 3, 4, 5, 6],
            once_date: String::new(),
            on_done: "none".into(),
            retry_failed: true,
        }
    }
}

/// Credentials used automatically for matching URLs ("Site logins").
#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SiteLogin {
    /// Glob on `host/path`, e.g. `*.example.com/*` or `files.example.com/private/*`
    pub pattern: String,
    pub user: String,
    pub pass: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub download_dir: PathBuf,
    /// Put Compressed/Video/... into sub folders of `download_dir`.
    pub use_category_dirs: bool,
    pub categories: Vec<CategoryDef>,
    pub queues: Vec<QueueDef>,
    pub connections: u8,
    /// 0 = unlimited
    pub max_conns_per_host: u32,
    pub speed_limit_enabled: bool,
    /// KB/s
    pub speed_limit_kbps: u64,
    pub max_retries: u32,
    pub timeout_secs: u64,
    pub user_agent: String,
    // Proxy: "system" | "none" | "manual"
    pub proxy_mode: String,
    /// e.g. `http://10.0.0.1:3128` or `socks5://127.0.0.1:1080`
    pub proxy_url: String,
    pub proxy_user: String,
    pub proxy_pass: String,
    pub site_logins: Vec<SiteLogin>,
    // Dialogs
    pub show_progress_dialog: bool,
    pub show_complete_dialog: bool,
    pub show_start_dialog: bool,
    /// "ask" | "number" | "overwrite" | "resume"
    pub duplicate_action: String,
    // Browser integration
    pub capture_enabled: bool,
    pub capture_exts: String,
    pub min_capture_kb: u64,
    pub blacklist: Vec<String>,
    /// URL patterns never captured, e.g. `*.update.microsoft.com/*`
    pub skip_urls: Vec<String>,
    pub show_video_button: bool,
    pub clipboard_monitor: bool,
    // General
    pub minimize_to_tray: bool,
    pub start_with_windows: bool,
    pub theme: String,
    pub language: String,
    pub ffmpeg_path: String,
    /// yt-dlp used for YouTube; empty = the copy CMBCore downloads and keeps updated.
    pub ytdlp_path: String,
    /// When YouTube refuses a download as a bot, retry with the browser's YouTube session.
    pub youtube_session: bool,
    pub sound_enabled: bool,
    pub notify_enabled: bool,
    pub taskbar_progress: bool,
    // After download
    pub scan_enabled: bool,
    pub scan_program: String,
    /// `%f` = full path of the downloaded file
    pub scan_args: String,
    pub check_disk_space: bool,
    pub show_categories: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let dl = dirs::download_dir().unwrap_or_else(|| PathBuf::from("C:\\Downloads"));
        Self {
            download_dir: dl,
            use_category_dirs: true,
            categories: default_categories(),
            queues: vec![QueueDef::default()],
            connections: 8,
            max_conns_per_host: 0,
            speed_limit_enabled: false,
            speed_limit_kbps: 1024,
            max_retries: 20,
            timeout_secs: 30,
            user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".into(),
            proxy_mode: "system".into(),
            proxy_url: String::new(),
            proxy_user: String::new(),
            proxy_pass: String::new(),
            site_logins: vec![],
            show_progress_dialog: true,
            show_complete_dialog: true,
            show_start_dialog: true,
            duplicate_action: "ask".into(),
            capture_enabled: true,
            capture_exts: DEFAULT_CAPTURE_EXTS.into(),
            min_capture_kb: 0,
            blacklist: vec![],
            skip_urls: vec![],
            show_video_button: true,
            clipboard_monitor: true,
            minimize_to_tray: true,
            start_with_windows: false,
            theme: "classic".into(),
            language: "vi".into(),
            ffmpeg_path: String::new(),
            ytdlp_path: String::new(),
            youtube_session: false,
            sound_enabled: true,
            notify_enabled: true,
            taskbar_progress: true,
            scan_enabled: false,
            scan_program: String::new(),
            scan_args: "\"%f\"".into(),
            check_disk_space: true,
            show_categories: true,
        }
    }
}

pub fn default_categories() -> Vec<CategoryDef> {
    crate::category::CATEGORIES
        .iter()
        .map(|(name, exts)| CategoryDef { name: name.to_string(), exts: exts.iter().map(|e| e.to_string()).collect(), dir: None })
        .collect()
}

/// `*` matches any run of characters (case-insensitive).
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti, mut star, mut mark) = (0usize, 0usize, None, 0usize);
    while ti < t.len() {
        if pi < p.len() && (p[pi] == t[ti] || p[pi] == '?') {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            mark = ti;
            pi += 1;
        } else if let Some(s) = star {
            pi = s + 1;
            mark += 1;
            ti = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// `host/path` of a URL, used for site patterns.
pub fn host_path(url: &str) -> String {
    url::Url::parse(url).map(|u| format!("{}{}", u.host_str().unwrap_or(""), u.path())).unwrap_or_default()
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        let mut s: Settings = std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        s.normalize();
        s
    }

    /// Repair settings saved by older versions or edited by hand.
    pub fn normalize(&mut self) {
        if self.categories.is_empty() {
            self.categories = default_categories();
        }
        if !self.queues.iter().any(|q| q.id == MAIN_QUEUE) {
            self.queues.insert(0, QueueDef::default());
        }
        for q in &mut self.queues {
            q.max_concurrent = q.max_concurrent.clamp(1, 32);
        }
        for c in &mut self.categories {
            c.exts = c.exts.iter().map(|e| e.trim().trim_start_matches('.').to_ascii_lowercase()).filter(|e| !e.is_empty()).collect();
        }
        self.connections = self.connections.clamp(1, 32);
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::store::atomic_write(path, &serde_json::to_vec_pretty(self).unwrap())
    }

    /// Category of a file name ("General" when nothing matches).
    pub fn category_for(&self, file_name: &str) -> String {
        let ext = match file_name.rsplit_once('.') {
            Some((_, e)) => e.to_ascii_lowercase(),
            None => return crate::category::GENERAL.into(),
        };
        for c in &self.categories {
            if c.exts.iter().any(|p| match p.strip_suffix('*') {
                Some(prefix) => ext.starts_with(prefix),
                None => *p == ext,
            }) {
                return c.name.clone();
            }
        }
        crate::category::GENERAL.into()
    }

    /// Folder used for a file of the given category.
    pub fn dir_for_category(&self, category: &str) -> PathBuf {
        if let Some(d) = self.categories.iter().find(|c| c.name == category).and_then(|c| c.dir.clone()) {
            return d;
        }
        if self.use_category_dirs && category != crate::category::GENERAL && self.categories.iter().any(|c| c.name == category) {
            self.download_dir.join(category)
        } else {
            self.download_dir.clone()
        }
    }

    pub fn queue(&self, id: &str) -> Option<&QueueDef> {
        self.queues.iter().find(|q| q.id == id)
    }

    pub fn speed_limit_bps(&self) -> u64 {
        if self.speed_limit_enabled { self.speed_limit_kbps * 1024 } else { 0 }
    }

    pub fn ext_list(&self) -> Vec<String> {
        self.capture_exts.split_whitespace().map(|s| s.to_ascii_lowercase()).collect()
    }

    /// Credentials for a URL from "Site logins".
    pub fn login_for(&self, url: &str) -> Option<(String, String)> {
        let hp = host_path(url);
        self.site_logins.iter().find(|l| !l.pattern.is_empty() && glob_match(&l.pattern, &hp)).map(|l| (l.user.clone(), l.pass.clone()))
    }
}

/// `%APPDATA%\CMBCore Downloader`
pub fn data_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("CMBCore Downloader")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn globbing() {
        assert!(glob_match("*.example.com/*", "files.example.com/a/b.zip"));
        assert!(!glob_match("*.example.com/*", "example.org/a"));
        assert!(glob_match("host/private/*", "HOST/private/x"));
        assert!(glob_match("*", ""));
    }

    #[test]
    fn categories_and_logins() {
        let mut s = Settings::default();
        assert_eq!(s.category_for("a.ZIP"), "Compressed");
        assert_eq!(s.category_for("a.r05"), "Compressed");
        s.categories.push(CategoryDef { name: "Images".into(), exts: vec!["png".into(), "q0*".into()], dir: Some("D:\\Img".into()) });
        assert_eq!(s.category_for("x.png"), "Images");
        assert_eq!(s.category_for("x.q07"), "Images");
        assert_eq!(s.dir_for_category("Images"), PathBuf::from("D:\\Img"));
        s.site_logins.push(SiteLogin { pattern: "*.corp.local/*".into(), user: "u".into(), pass: "p".into() });
        assert_eq!(s.login_for("https://files.corp.local/x.zip"), Some(("u".into(), "p".into())));
        assert_eq!(s.login_for("https://other/x"), None);
    }

    #[test]
    fn normalize_adds_main_queue() {
        let mut s = Settings { queues: vec![], categories: vec![], ..Default::default() };
        s.normalize();
        assert_eq!(s.queues[0].id, MAIN_QUEUE);
        assert!(!s.categories.is_empty());
    }
}
