use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub enum DownloadKind {
    #[default]
    File,
    Hls,
    Dash,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Status {
    /// Added but never started / waiting in a queue.
    Queued,
    Connecting,
    Downloading,
    /// Remuxing / finishing (HLS).
    Assembling,
    /// Stopped by the user, can be resumed.
    Paused,
    Completed,
    Error,
}

impl Status {
    pub fn is_active(self) -> bool {
        matches!(self, Status::Connecting | Status::Downloading | Status::Assembling)
    }
}

/// Byte range `[start, end)`; `pos` is the next byte to write. `end == u64::MAX` = unknown size.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Segment {
    pub start: u64,
    pub end: u64,
    pub pos: u64,
}

impl Segment {
    pub fn done(&self) -> u64 {
        self.pos - self.start
    }
    pub fn is_complete(&self) -> bool {
        self.pos >= self.end
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Task {
    pub id: u64,
    pub url: String,
    #[serde(default)]
    pub kind: DownloadKind,
    pub file_name: String,
    pub save_dir: PathBuf,
    pub size: Option<u64>,
    pub downloaded: u64,
    pub status: Status,
    pub resumable: bool,
    pub etag: Option<String>,
    pub last_modified: Option<String>,
    #[serde(default)]
    pub segments: Vec<Segment>,
    pub category: String,
    #[serde(default)]
    pub description: String,
    pub referer: Option<String>,
    pub cookies: Option<String>,
    pub user_agent: Option<String>,
    #[serde(default)]
    pub headers: Vec<(String, String)>,
    pub mime: Option<String>,
    pub added_at: i64,
    pub last_try: Option<i64>,
    pub completed_at: Option<i64>,
    pub queue: Option<String>,
    /// Order inside the queue.
    #[serde(default)]
    pub queue_pos: i64,
    pub error: Option<String>,
    /// Max connections for this download (0 = use settings).
    #[serde(default)]
    pub connections: u8,
    /// Per-download speed limit in bytes/s (0 = none).
    #[serde(default)]
    pub speed_limit: u64,
    /// HLS: number of media segments already written.
    #[serde(default)]
    pub hls_done: usize,
    #[serde(default)]
    pub hls_total: usize,
    /// HLS/DASH resume state per track: (parts written, bytes written).
    #[serde(default)]
    pub tracks: Vec<(usize, u64)>,
    /// File name was guessed from the URL and may be replaced by the server-provided one.
    #[serde(default)]
    pub auto_name: bool,
    /// The last attempt failed because the link expired; waiting for a fresh address.
    #[serde(default)]
    pub link_expired: bool,
    /// Live values (not meaningful after restart).
    #[serde(default)]
    pub speed: f64,
}

impl Task {
    pub fn final_path(&self) -> PathBuf {
        self.save_dir.join(&self.file_name)
    }
    pub fn part_path(&self) -> PathBuf {
        crate::util::part_path(&self.final_path())
    }
    pub fn progress_bytes(&self) -> u64 {
        if self.segments.is_empty() { self.downloaded } else { self.segments.iter().map(Segment::done).sum() }
    }
}
