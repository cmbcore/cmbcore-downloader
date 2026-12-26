use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("Lỗi mạng: {0}")]
    Http(#[from] reqwest::Error),
    #[error("Máy chủ trả về mã {0}")]
    Status(u16),
    #[error("Lỗi ghi file: {0}")]
    Io(#[from] std::io::Error),
    #[error("Hết thời gian chờ dữ liệu")]
    Timeout,
    #[error("Kết nối bị đóng trước khi tải xong")]
    UnexpectedEof,
    #[error("Máy chủ không hỗ trợ tải tiếp (Range)")]
    RangeNotSupported,
    #[error("File trên máy chủ đã thay đổi")]
    RemoteChanged,
    #[error("URL không hợp lệ: {0}")]
    BadUrl(String),
    #[error("Playlist không hợp lệ: {0}")]
    Playlist(String),
    #[error("Không tìm thấy tác vụ {0}")]
    NotFound(u64),
    #[error("Không đủ dung lượng ổ đĩa: cần {need} byte, còn trống {free} byte")]
    DiskFull { need: u64, free: u64 },
    #[error("FTP: {0}")]
    Ftp(String),
    #[error("{0}")]
    Other(String),
}

pub type Result<T> = std::result::Result<T, Error>;

impl Error {
    /// The download address is no longer valid (expired token / session, file replaced).
    pub fn is_link_expired(&self) -> bool {
        matches!(self, Error::Status(401 | 403 | 404 | 410) | Error::RemoteChanged)
    }

    /// The server turned this connection away, typically because too many are open.
    pub fn is_refusal(&self) -> bool {
        matches!(self, Error::Status(429 | 503 | 509))
    }

    /// Errors that are worth retrying on another connection attempt.
    pub fn is_transient(&self) -> bool {
        match self {
            Error::Http(_) | Error::Timeout | Error::UnexpectedEof => true,
            Error::Status(code) => *code == 408 || *code == 429 || *code >= 500,
            _ => false,
        }
    }
}
