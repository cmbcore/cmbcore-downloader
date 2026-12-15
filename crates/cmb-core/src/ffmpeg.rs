//! ffmpeg, used to merge video + audio and to remux HLS/DASH into MP4.
//!
//! ffmpeg is not shipped with CMBCore. Like yt-dlp, a managed copy lives in
//! `<data>\tools\ffmpeg` and is downloaded on first need (and in the background at
//! start-up) when no ffmpeg is configured, next to the app or on PATH.

use crate::error::{Error, Result};
use std::path::{Path, PathBuf};
use std::process::Stdio;

/// Builds to try, in order. yt-dlp's own build (shared: small exe + DLLs, includes
/// ffprobe which yt-dlp uses), then gyan.dev's static "essentials" build.
const SOURCES: &[&str] = &[
    "https://github.com/yt-dlp/FFmpeg-Builds/releases/download/latest/ffmpeg-master-latest-win64-gpl-shared.zip",
    "https://www.gyan.dev/ffmpeg/builds/ffmpeg-release-essentials.zip",
];
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Serialises downloads of the managed copy.
static LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub fn managed_dir() -> PathBuf {
    crate::ytdlp::tools_dir().join("ffmpeg")
}

pub fn managed_path() -> PathBuf {
    managed_dir().join("ffmpeg.exe")
}

/// Locate ffmpeg without downloading: setting, managed copy, next to our exe, PATH.
pub fn find(configured: &str) -> Option<PathBuf> {
    let configured = configured.trim();
    if !configured.is_empty() && Path::new(configured).exists() {
        return Some(configured.into());
    }
    let m = managed_path();
    if m.exists() {
        return Some(m);
    }
    if let Ok(exe) = std::env::current_exe() {
        let p = exe.with_file_name("ffmpeg.exe");
        if p.exists() {
            return Some(p);
        }
    }
    std::env::var_os("PATH").and_then(|paths| std::env::split_paths(&paths).map(|d| d.join("ffmpeg.exe")).find(|p| p.exists()))
}

/// The ffmpeg to use; the managed copy is downloaded when none is found.
/// `progress(received, total)` follows the download.
pub async fn ensure(client: &reqwest::Client, configured: &str, mut progress: impl FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    if let Some(p) = find(configured) {
        return Ok(p);
    }
    let _guard = LOCK.lock().await;
    // Another caller may have fetched it while we waited.
    if let Some(p) = find(configured) {
        return Ok(p);
    }
    let mut last = None;
    for url in SOURCES {
        match download_into(client, url, &crate::ytdlp::tools_dir(), &mut progress).await {
            Ok(p) => return Ok(p),
            Err(e) => {
                tracing::warn!("ffmpeg: {url}: {e}");
                last = Some(e);
            }
        }
    }
    Err(Error::Other(format!(
        "Không tải được ffmpeg (cần để ghép video và âm thanh): {}",
        last.map(|e| e.to_string()).unwrap_or_default()
    )))
}

/// Download `url` and install its ffmpeg in `<tools>\ffmpeg`.
async fn download_into(client: &reqwest::Client, url: &str, tools: &Path, progress: &mut impl FnMut(u64, Option<u64>)) -> Result<PathBuf> {
    std::fs::create_dir_all(tools)?;
    tracing::info!("ffmpeg: downloading {url}");
    let mut resp = client.get(url).send().await?;
    if !resp.status().is_success() {
        return Err(Error::Status(resp.status().as_u16()));
    }
    let total = resp.content_length();
    let zip_path = tools.join("ffmpeg.zip.download");
    let res = async {
        {
            use std::io::Write;
            let mut file = std::io::BufWriter::new(std::fs::File::create(&zip_path)?);
            let mut received = 0u64;
            progress(0, total);
            while let Some(chunk) = resp.chunk().await? {
                file.write_all(&chunk)?;
                received += chunk.len() as u64;
                progress(received, total);
            }
            file.flush()?;
            if total.is_some_and(|t| t != received) {
                return Err(Error::Other("ffmpeg: tải về không đầy đủ".into()));
            }
        }
        let staging = tools.join("ffmpeg.new");
        let (zp, st) = (zip_path.clone(), staging.clone());
        tokio::task::spawn_blocking(move || extract(&zp, &st))
            .await
            .map_err(|e| Error::Other(e.to_string()))??;
        if !runs(&staging.join("ffmpeg.exe")).await {
            let _ = std::fs::remove_dir_all(&staging);
            return Err(Error::Other("ffmpeg tải về không chạy được".into()));
        }
        let dest = tools.join("ffmpeg");
        if dest.exists() {
            std::fs::remove_dir_all(&dest)?;
        }
        std::fs::rename(&staging, &dest)?;
        tracing::info!("ffmpeg: installed in {}", dest.display());
        Ok(dest.join("ffmpeg.exe"))
    }
    .await;
    let _ = std::fs::remove_file(&zip_path);
    res
}

/// Copy `bin/ffmpeg.exe`, `bin/ffprobe.exe` and the DLLs beside them out of the archive.
fn extract(zip_path: &Path, dest: &Path) -> Result<()> {
    let zerr = |e: zip::result::ZipError| Error::Other(format!("ffmpeg zip: {e}"));
    if dest.exists() {
        std::fs::remove_dir_all(dest)?;
    }
    std::fs::create_dir_all(dest)?;
    let mut archive = zip::ZipArchive::new(std::fs::File::open(zip_path)?).map_err(zerr)?;
    let mut found = false;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(zerr)?;
        let Some(name) = wanted(entry.name()) else { continue };
        found |= name.eq_ignore_ascii_case("ffmpeg.exe");
        let mut out = std::fs::File::create(dest.join(&name))?;
        std::io::copy(&mut entry, &mut out)?;
    }
    if !found {
        let _ = std::fs::remove_dir_all(dest);
        return Err(Error::Other("ffmpeg.exe không có trong tập tin tải về".into()));
    }
    Ok(())
}

/// File name to keep for an archive entry, if it is one we need.
fn wanted(entry: &str) -> Option<String> {
    let entry = entry.replace('\\', "/");
    let (dir, name) = entry.rsplit_once('/')?;
    if !(dir == "bin" || dir.ends_with("/bin")) || name.is_empty() {
        return None;
    }
    let lower = name.to_ascii_lowercase();
    (lower == "ffmpeg.exe" || lower == "ffprobe.exe" || lower.ends_with(".dll")).then(|| name.to_string())
}

async fn runs(exe: &Path) -> bool {
    let mut cmd = tokio::process::Command::new(exe);
    cmd.arg("-version").stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    matches!(cmd.status().await, Ok(s) if s.success())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picks_binaries_from_bin() {
        assert_eq!(wanted("ffmpeg-master-latest-win64-gpl-shared/bin/ffmpeg.exe").as_deref(), Some("ffmpeg.exe"));
        assert_eq!(wanted("ffmpeg-7.1-essentials_build/bin/ffprobe.exe").as_deref(), Some("ffprobe.exe"));
        assert_eq!(wanted("x/bin/avcodec-62.dll").as_deref(), Some("avcodec-62.dll"));
        assert_eq!(wanted("x/bin/ffplay.exe"), None);
        assert_eq!(wanted("x/lib/avcodec.dll"), None);
        assert_eq!(wanted("x/bin/"), None);
        assert_eq!(wanted("ffmpeg.exe"), None);
    }

    /// Real download of every source (~100 MB each): `cargo test -p cmb-core ffmpeg -- --ignored`.
    #[tokio::test]
    #[ignore]
    async fn downloads_real_builds() {
        let client = reqwest::Client::builder().user_agent("Mozilla/5.0").build().unwrap();
        for url in SOURCES {
            let dir = tempfile::tempdir().unwrap();
            let mut last = 0;
            let exe = download_into(&client, url, dir.path(), &mut |got, _| last = got).await.unwrap();
            assert!(last > 10_000_000, "{url}: {last}");
            assert!(runs(&exe).await, "{url}");
            assert!(exe.with_file_name("ffprobe.exe").exists(), "{url}");
            assert!(!dir.path().join("ffmpeg.zip.download").exists());
        }
    }

    #[test]
    fn extracts_only_needed_files() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("f.zip");
        {
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
            let o = zip::write::SimpleFileOptions::default();
            for (n, d) in [("b/bin/ffmpeg.exe", "exe"), ("b/bin/a.dll", "dll"), ("b/bin/ffplay.exe", "no"), ("b/doc/x.txt", "no")] {
                w.start_file(n, o).unwrap();
                w.write_all(d.as_bytes()).unwrap();
            }
            w.finish().unwrap();
        }
        let out = dir.path().join("out");
        extract(&zip_path, &out).unwrap();
        let mut names: Vec<_> = std::fs::read_dir(&out).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        assert_eq!(names, ["a.dll", "ffmpeg.exe"]);
        assert_eq!(std::fs::read_to_string(out.join("ffmpeg.exe")).unwrap(), "exe");
    }
}
