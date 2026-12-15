use percent_encoding::percent_decode_str;
use std::path::{Path, PathBuf};

pub fn now_ms() -> i64 {
    chrono::Utc::now().timestamp_millis()
}

/// Extract a file name from a `Content-Disposition` header (RFC 6266 / 5987).
pub fn filename_from_content_disposition(value: &str) -> Option<String> {
    let mut plain = None;
    for part in value.split(';').map(str::trim) {
        let lower = part.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("filename*=").map(|_| &part[10..]) {
            // charset'lang'percent-encoded
            let rest = rest.trim().trim_matches('"');
            let encoded = rest.splitn(3, '\'').nth(2).unwrap_or(rest);
            let decoded = percent_decode_str(encoded).decode_utf8_lossy().to_string();
            if !decoded.is_empty() {
                return Some(sanitize_filename(&decoded));
            }
        } else if lower.starts_with("filename=") {
            let v = part[9..].trim().trim_matches('"');
            let v = percent_decode_str(v).decode_utf8_lossy().to_string();
            if !v.is_empty() {
                plain = Some(sanitize_filename(&v));
            }
        }
    }
    plain
}

/// Last path segment of a URL, percent-decoded.
pub fn filename_from_url(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let seg = parsed.path_segments()?.filter(|s| !s.is_empty()).last()?;
    let name = percent_decode_str(seg).decode_utf8_lossy().to_string();
    let name = sanitize_filename(&name);
    (!name.is_empty()).then_some(name)
}

/// Make a string safe to use as a Windows file name.
pub fn sanitize_filename(name: &str) -> String {
    let name = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let out = out.trim_start().to_string();
    let stem = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    const RESERVED: &[&str] = &["CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "LPT1", "LPT2", "LPT3"];
    if RESERVED.contains(&stem.as_str()) {
        return format!("_{out}");
    }
    if out.chars().count() > 200 {
        let (stem, ext) = split_ext(&out);
        let stem: String = stem.chars().take(190).collect();
        return format!("{stem}{ext}");
    }
    out
}

/// ("name", ".ext")
pub fn split_ext(name: &str) -> (&str, &str) {
    match name.rfind('.') {
        Some(i) if i > 0 => (&name[..i], &name[i..]),
        _ => (name, ""),
    }
}

/// The extension of a file name ("zip"), if it looks like a real one: 1-8 ASCII letters
/// or digits, at least one of them a letter ("Ubuntu 22.04" has none).
pub fn ext_of(name: &str) -> Option<&str> {
    let ext = split_ext(name).1.strip_prefix('.')?;
    let ok = (1..=8).contains(&ext.len())
        && ext.chars().all(|c| c.is_ascii_alphanumeric())
        && ext.chars().any(|c| c.is_ascii_alphabetic());
    ok.then_some(ext)
}

/// Usual file extension for a `Content-Type` (parameters ignored). None for generic
/// binary types, which say nothing about the file.
pub fn ext_for_mime(mime: &str) -> Option<&'static str> {
    let m = mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
    Some(match m.as_str() {
        "application/pdf" => "pdf",
        "application/zip" | "application/x-zip-compressed" | "application/x-zip" => "zip",
        "application/x-rar-compressed" | "application/vnd.rar" | "application/x-rar" => "rar",
        "application/x-7z-compressed" => "7z",
        "application/gzip" | "application/x-gzip" => "gz",
        "application/x-tar" => "tar",
        "application/x-bzip2" => "bz2",
        "application/x-xz" => "xz",
        "application/x-msdownload" | "application/x-msdos-program" | "application/vnd.microsoft.portable-executable" | "application/x-dosexec" => "exe",
        "application/x-msi" | "application/x-ms-installer" => "msi",
        "application/vnd.android.package-archive" => "apk",
        "application/x-iso9660-image" => "iso",
        "application/x-apple-diskimage" => "dmg",
        "application/vnd.debian.binary-package" => "deb",
        "application/x-rpm" => "rpm",
        "application/java-archive" => "jar",
        "application/json" => "json",
        "application/xml" | "text/xml" => "xml",
        "application/msword" => "doc",
        "application/vnd.openxmlformats-officedocument.wordprocessingml.document" => "docx",
        "application/vnd.ms-excel" => "xls",
        "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet" => "xlsx",
        "application/vnd.ms-powerpoint" => "ppt",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation" => "pptx",
        "application/epub+zip" => "epub",
        "application/x-bittorrent" => "torrent",
        "application/x-shockwave-flash" => "swf",
        "application/x-mpegurl" | "application/vnd.apple.mpegurl" | "audio/mpegurl" => "m3u8",
        "video/mp4" => "mp4",
        "video/webm" => "webm",
        "video/x-matroska" => "mkv",
        "video/x-msvideo" => "avi",
        "video/quicktime" => "mov",
        "video/x-flv" => "flv",
        "video/x-ms-wmv" => "wmv",
        "video/mpeg" => "mpg",
        "video/mp2t" => "ts",
        "video/3gpp" => "3gp",
        "audio/mpeg" | "audio/mp3" => "mp3",
        "audio/mp4" | "audio/x-m4a" => "m4a",
        "audio/aac" => "aac",
        "audio/ogg" => "ogg",
        "audio/opus" => "opus",
        "audio/wav" | "audio/x-wav" | "audio/wave" => "wav",
        "audio/flac" | "audio/x-flac" => "flac",
        "audio/webm" => "weba",
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/svg+xml" => "svg",
        "image/bmp" => "bmp",
        "image/x-icon" | "image/vnd.microsoft.icon" => "ico",
        "image/avif" => "avif",
        "image/tiff" => "tif",
        "text/plain" => "txt",
        "text/html" => "html",
        "text/css" => "css",
        "text/csv" => "csv",
        "text/javascript" | "application/javascript" => "js",
        "font/ttf" => "ttf",
        "font/otf" => "otf",
        "font/woff" => "woff",
        "font/woff2" => "woff2",
        _ => return None,
    })
}

/// `name` with the extension of `mime` appended when it has none.
pub fn with_mime_ext(name: String, mime: Option<&str>) -> String {
    match mime.and_then(ext_for_mime) {
        Some(ext) if ext_of(&name).is_none() => format!("{name}.{ext}"),
        _ => name,
    }
}

/// Returns `dir/name`, or `dir/name (2).ext`... when the file (or its partial file) exists
/// or `taken` reports the path as used by another task.
pub fn unique_path(dir: &Path, name: &str, taken: impl Fn(&Path) -> bool) -> PathBuf {
    let (stem, ext) = split_ext(name);
    let mut candidate = dir.join(name);
    let mut n = 2;
    while candidate.exists() || part_path(&candidate).exists() || taken(&candidate) {
        candidate = dir.join(format!("{stem} ({n}){ext}"));
        n += 1;
    }
    candidate
}

pub fn part_path(final_path: &Path) -> PathBuf {
    let mut s = final_path.as_os_str().to_owned();
    s.push(".cmbdl");
    PathBuf::from(s)
}

/// Free bytes available to the current user on the volume containing `dir`.
pub fn free_space(dir: &Path) -> Option<u64> {
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let mut p = dir.to_path_buf();
        while !p.exists() {
            p = p.parent()?.to_path_buf();
        }
        let wide: Vec<u16> = p.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
        let mut free = 0u64;
        // SAFETY: valid NUL-terminated wide string and out pointer.
        let ok = unsafe {
            windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, std::ptr::null_mut(), std::ptr::null_mut())
        };
        return (ok != 0).then_some(free);
    }
    #[allow(unreachable_code)]
    {
        let _ = dir;
        None
    }
}

/// Positional write that does not depend on (or race on) the file cursor.
pub fn write_at(file: &std::fs::File, mut buf: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !buf.is_empty() {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_write(file, buf, offset)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::write_at(file, buf, offset)?;
        if n == 0 {
            return Err(std::io::ErrorKind::WriteZero.into());
        }
        buf = &buf[n..];
        offset += n as u64;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn content_disposition() {
        assert_eq!(filename_from_content_disposition(r#"attachment; filename="a b.zip""#).as_deref(), Some("a b.zip"));
        assert_eq!(
            filename_from_content_disposition("attachment; filename=x.zip; filename*=UTF-8''T%E1%BA%A3i.zip").as_deref(),
            Some("Tải.zip")
        );
        assert_eq!(filename_from_content_disposition("inline"), None);
    }

    #[test]
    fn url_names() {
        assert_eq!(filename_from_url("https://h/x/My%20File.rar?x=1").as_deref(), Some("My File.rar"));
        assert_eq!(filename_from_url("https://h/"), None);
    }

    #[test]
    fn extensions() {
        assert_eq!(ext_of("a.zip"), Some("zip"));
        assert_eq!(ext_of("getfile"), None);
        assert_eq!(ext_of("Ubuntu 22.04"), None);
        assert_eq!(ext_of(".hidden"), None);
        assert_eq!(with_mime_ext("getfile".into(), Some("application/pdf; charset=binary")), "getfile.pdf");
        assert_eq!(with_mime_ext("a.zip".into(), Some("application/pdf")), "a.zip");
        assert_eq!(with_mime_ext("blob".into(), Some("application/octet-stream")), "blob");
        assert_eq!(with_mime_ext("blob".into(), None), "blob");
    }

    #[test]
    fn sanitize() {
        assert_eq!(sanitize_filename("a:b?.txt"), "a_b_.txt");
        assert_eq!(sanitize_filename("con.txt"), "_con.txt");
        assert_eq!(sanitize_filename("dir/evil.exe"), "evil.exe");
    }

    #[test]
    fn unique() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.zip"), b"x").unwrap();
        let p = unique_path(d.path(), "a.zip", |_| false);
        assert_eq!(p.file_name().unwrap(), "a (2).zip");
    }
}
