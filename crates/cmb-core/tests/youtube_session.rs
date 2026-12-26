//! YouTube's bot check, with a stand-in yt-dlp that is refused unless it gets cookies.
#![cfg(windows)]

use cmb_core::{AddRequest, DownloadKind, Event, Manager, Status, Task};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

const FAKE: &str = r#"@echo off
echo run>>"%~dp0calls.txt"
:next
if "%~1"=="" goto blocked
if "%~1"=="--cookies" goto session
shift /1
goto next
:session
copy /y "%~2" "%~dp0seen.txt" >nul
if not exist "%~dp0info.json" goto blocked
type "%~dp0info.json"
exit /b 0
:blocked
echo ERROR: [youtube] x: Sign in to confirm you're not a bot. Use --cookies 1>&2
exit /b 1
"#;

/// Serves the same small body for every request.
async fn server() -> String {
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        while let Ok((mut s, _)) = l.accept().await {
            tokio::spawn(async move {
                let _ = s.read(&mut [0u8; 8192]).await;
                let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 5\r\nConnection: close\r\n\r\nvideo").await;
            });
        }
    });
    format!("http://{addr}/v.mp4")
}

/// Runs one YouTube download to its end.
async fn download(dir: &Path, session: bool, cookies: Option<&str>) -> (Arc<Manager>, Task) {
    let exe = dir.join("fake.cmd");
    std::fs::write(&exe, FAKE.replace('\n', "\r\n")).unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), dir.join("cfg"));
    let mut s = m.settings();
    s.ytdlp_path = exe.to_string_lossy().into_owned();
    s.youtube_session = session;
    s.proxy_mode = "none".into();
    m.set_settings(s).unwrap();
    let mut rx = m.subscribe();
    let id = m
        .add(AddRequest {
            url: "https://www.youtube.com/watch?v=x".into(),
            kind: DownloadKind::Ytdlp,
            format: Some("b".into()),
            file_name: Some("x.mp4".into()),
            save_dir: Some(dir.to_path_buf()),
            cookies: cookies.map(Into::into),
            start: true,
            ..Default::default()
        })
        .unwrap()
        .id;
    let t = tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            if let Ok(Event::Updated { task }) = rx.recv().await {
                if task.id == id && matches!(task.status, Status::Completed | Status::Error) {
                    return task;
                }
            }
        }
    })
    .await
    .expect("timed out");
    (m, t)
}

fn calls(dir: &Path) -> usize {
    std::fs::read_to_string(dir.join("calls.txt")).unwrap().lines().count()
}

fn cookie_files(dir: &Path) -> usize {
    std::fs::read_dir(dir.join("cfg/tools")).map_or(0, |d| d.count())
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_is_used_only_after_a_refusal_and_never_stored() {
    let tmp = tempfile::tempdir().unwrap();
    let info = serde_json::json!({"format_id": "18", "url": server().await, "protocol": "http", "vcodec": "avc1", "ext": "mp4"});
    std::fs::write(tmp.path().join("info.json"), info.to_string()).unwrap();
    let (m, t) = download(tmp.path(), true, Some("SID=secret")).await;
    assert_eq!(t.status, Status::Completed, "{:?}", t.error);
    assert_eq!(std::fs::read(tmp.path().join("x.mp4")).unwrap(), b"video");
    assert_eq!(calls(tmp.path()), 2, "first without, then with the session");
    assert!(std::fs::read_to_string(tmp.path().join("seen.txt")).unwrap().contains("SID\tsecret"));
    assert_eq!(cookie_files(tmp.path()), 0, "cookie file left behind");
    m.persist();
    assert!(!std::fs::read_to_string(tmp.path().join("cfg/tasks.json")).unwrap().contains("secret"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn session_is_ignored_when_the_option_is_off() {
    let tmp = tempfile::tempdir().unwrap();
    let (_m, t) = download(tmp.path(), false, Some("SID=secret")).await;
    assert_eq!(t.error.as_deref(), Some(cmb_core::ytdlp::BOT_CHECK_OFF));
    assert_eq!(calls(tmp.path()), 1);
    assert!(!tmp.path().join("seen.txt").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn clear_errors_without_or_despite_a_session() {
    let (a, b) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let ((_m, none), (_n, refused)) = tokio::join!(download(a.path(), true, None), download(b.path(), true, Some("SID=secret")));
    assert_eq!(none.error.as_deref(), Some(cmb_core::ytdlp::BOT_CHECK_NO_SESSION));
    assert_eq!(refused.error.as_deref(), Some(cmb_core::ytdlp::BOT_CHECK_REFUSED));
    assert_eq!(calls(b.path()), 2);
    assert_eq!(cookie_files(b.path()), 0);
}

#[tokio::test]
async fn leftover_cookie_files_are_removed_at_start() {
    let tmp = tempfile::tempdir().unwrap();
    let tools = tmp.path().join("tools");
    std::fs::create_dir_all(&tools).unwrap();
    for f in ["cookies-9.txt", "yt-dlp.exe", "cookies-mine.txt"] {
        std::fs::write(tools.join(f), "x").unwrap();
    }
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().to_path_buf());
    m.remove_leftover_cookie_files();
    assert!(!tools.join("cookies-9.txt").exists());
    assert!(tools.join("yt-dlp.exe").exists() && tools.join("cookies-mine.txt").exists());
}
