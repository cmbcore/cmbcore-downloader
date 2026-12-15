//! CMBCore download engine: multi-connection HTTP(S) with dynamic segmentation,
//! resume, retry, speed limiting, HLS, queue and persistence.

pub mod category;
pub mod checksum;
pub mod dash;
pub mod ftp;
pub mod grabber;
pub mod engine;
pub mod error;
pub mod ffmpeg;
pub mod hls;
pub mod http;
pub mod limiter;
pub mod manager;
pub mod settings;
pub mod store;
pub mod task;
pub mod util;
pub mod ytdlp;

pub use error::{Error, Result};
pub use manager::{AddRequest, Event, FreshLink, Manager};
pub use settings::{CategoryDef, QueueDef, Settings, SiteLogin, MAIN_QUEUE};
pub use task::{DownloadKind, Segment, Status, StreamState, Task};
