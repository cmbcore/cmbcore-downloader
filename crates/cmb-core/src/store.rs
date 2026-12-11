use crate::task::Task;
use std::path::{Path, PathBuf};

/// Write to a temp file and rename, so a crash never leaves a half-written file.
pub fn atomic_write(path: &Path, data: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, data)?;
    std::fs::rename(&tmp, path)
}

/// Download list persisted as JSON (`tasks.json`).
pub struct Store {
    path: PathBuf,
}

impl Store {
    pub fn new(dir: &Path) -> Self {
        Self { path: dir.join("tasks.json") }
    }

    pub fn load(&self) -> Vec<Task> {
        match std::fs::read(&self.path) {
            Ok(b) => serde_json::from_slice(&b).unwrap_or_else(|e| {
                tracing::error!("tasks.json bị lỗi: {e}; sao lưu và tạo mới");
                let _ = std::fs::copy(&self.path, self.path.with_extension("bad.json"));
                vec![]
            }),
            Err(_) => vec![],
        }
    }

    pub fn save(&self, tasks: &[Task]) {
        match serde_json::to_vec(tasks) {
            Ok(data) => {
                if let Err(e) = atomic_write(&self.path, &data) {
                    tracing::error!("không lưu được danh sách tải: {e}");
                }
            }
            Err(e) => tracing::error!("serialize tasks: {e}"),
        }
    }
}
