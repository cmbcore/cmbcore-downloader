use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

pub const DEFAULT_CAPTURE_EXTS: &str = "3GP 7Z AAC ACE AIF APK ARJ ASF AVI BIN BZ2 EXE GZ GZIP IMG ISO LZH M4A M4V MKV MOV MP3 MP4 MPA MPE MPEG MPG MSI MSU OGG OGV PDF PLJ PPS PPT QT R0* R1* RA RAR RM RMVB SEA SIT SITX TAR TIF TIFF WAV WEBM WMA WMV XZ Z ZIP";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    pub download_dir: PathBuf,
    /// Put Compressed/Video/... into sub folders of `download_dir`.
    pub use_category_dirs: bool,
    pub connections: u8,
    pub max_concurrent: u32,
    pub speed_limit_enabled: bool,
    /// KB/s
    pub speed_limit_kbps: u64,
    pub max_retries: u32,
    pub timeout_secs: u64,
    pub user_agent: String,
    pub show_progress_dialog: bool,
    pub show_complete_dialog: bool,
    pub show_start_dialog: bool,
    pub capture_enabled: bool,
    pub capture_exts: String,
    pub min_capture_kb: u64,
    pub blacklist: Vec<String>,
    pub show_video_button: bool,
    pub clipboard_monitor: bool,
    pub minimize_to_tray: bool,
    pub start_with_windows: bool,
    pub theme: String,
    pub language: String,
    pub ffmpeg_path: String,
    // Scheduler
    pub scheduler_enabled: bool,
    pub scheduler_start: String,
    pub scheduler_stop: String,
    /// 0 = Sunday ... 6 = Saturday
    pub scheduler_days: Vec<u8>,
    /// "none" | "exit" | "sleep" | "hibernate" | "shutdown"
    pub on_queue_done: String,
    /// Remembered dirs per category.
    pub category_dirs: std::collections::BTreeMap<String, PathBuf>,
    /// Column widths / order for the main list.
    pub columns: Vec<(String, u32)>,
    pub show_categories: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let dl = dirs::download_dir().unwrap_or_else(|| PathBuf::from("C:\\Downloads"));
        Self {
            download_dir: dl,
            use_category_dirs: true,
            connections: 8,
            max_concurrent: 4,
            speed_limit_enabled: false,
            speed_limit_kbps: 1024,
            max_retries: 20,
            timeout_secs: 30,
            user_agent: "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36".into(),
            show_progress_dialog: true,
            show_complete_dialog: true,
            show_start_dialog: true,
            capture_enabled: true,
            capture_exts: DEFAULT_CAPTURE_EXTS.into(),
            min_capture_kb: 0,
            blacklist: vec![],
            show_video_button: true,
            clipboard_monitor: true,
            minimize_to_tray: true,
            start_with_windows: false,
            theme: "classic".into(),
            language: "vi".into(),
            ffmpeg_path: String::new(),
            scheduler_enabled: false,
            scheduler_start: "02:00".into(),
            scheduler_stop: String::new(),
            scheduler_days: vec![0, 1, 2, 3, 4, 5, 6],
            on_queue_done: "none".into(),
            category_dirs: Default::default(),
            columns: vec![],
            show_categories: true,
        }
    }
}

impl Settings {
    pub fn load(path: &Path) -> Self {
        std::fs::read(path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        crate::store::atomic_write(path, &serde_json::to_vec_pretty(self).unwrap())
    }

    /// Folder used for a file of the given category.
    pub fn dir_for_category(&self, category: &str) -> PathBuf {
        if let Some(d) = self.category_dirs.get(category) {
            return d.clone();
        }
        if self.use_category_dirs && category != crate::category::GENERAL {
            self.download_dir.join(category)
        } else {
            self.download_dir.clone()
        }
    }

    pub fn speed_limit_bps(&self) -> u64 {
        if self.speed_limit_enabled { self.speed_limit_kbps * 1024 } else { 0 }
    }

    pub fn ext_list(&self) -> Vec<String> {
        self.capture_exts.split_whitespace().map(|s| s.to_ascii_lowercase()).collect()
    }
}

/// `%APPDATA%\CMBCore Downloader`
pub fn data_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(std::env::temp_dir).join("CMBCore Downloader")
}
