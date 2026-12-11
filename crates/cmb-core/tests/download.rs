//! End-to-end tests against a tiny local HTTP server.

use cmb_core::{AddRequest, Event, Manager, Status};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn data() -> Arc<Vec<u8>> {
    Arc::new((0..5_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect())
}

/// Routes: /file.bin (Range), /slow.bin (Range, throttled), /norange.bin (always 200), anything else 404.
async fn server(data: Arc<Vec<u8>>) -> String {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = l.local_addr().unwrap();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let data = data.clone();
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                loop {
                    let r = s.read(&mut buf[n..]).await.unwrap_or(0);
                    if r == 0 { return; }
                    n += r;
                    if buf[..n].windows(4).any(|w| w == b"\r\n\r\n") { break; }
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = req.split_whitespace().nth(1).unwrap_or("/").split('?').next().unwrap().to_string();
                let range = req.lines().find_map(|l| {
                    let l = l.to_ascii_lowercase();
                    l.strip_prefix("range: bytes=").map(|r| {
                        let (a, b) = r.split_once('-').unwrap();
                        (a.trim().parse::<usize>().unwrap(), b.trim().parse::<usize>().ok())
                    })
                });
                let total = data.len();
                let (status, body, extra) = match (path.as_str(), range) {
                    ("/file.bin" | "/slow.bin", Some((a, b))) => {
                        let end = b.map(|b| b + 1).unwrap_or(total).min(total);
                        ("206 Partial Content", &data[a..end], format!("Content-Range: bytes {a}-{}/{total}\r\nAccept-Ranges: bytes\r\n", end - 1))
                    }
                    ("/file.bin" | "/slow.bin" | "/norange.bin", _) => ("200 OK", &data[..], String::new()),
                    _ => ("404 Not Found", &data[..0], String::new()),
                };
                let head = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nContent-Type: application/octet-stream\r\nETag: \"v1\"\r\n{extra}Connection: close\r\n\r\n",
                    body.len()
                );
                if s.write_all(head.as_bytes()).await.is_err() { return; }
                if path == "/slow.bin" {
                    for c in body.chunks(4 * 1024) {
                        if s.write_all(c).await.is_err() { return; }
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                } else {
                    let _ = s.write_all(body).await;
                }
            });
        }
    });
    format!("http://{addr}")
}

async fn wait_for(rx: &mut tokio::sync::broadcast::Receiver<Event>, id: u64, want: &[Status], secs: u64) -> Status {
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            if let Ok(Event::Updated { task }) = rx.recv().await {
                if task.id == id && want.contains(&task.status) {
                    return task.status;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {want:?}"))
}

fn add(m: &Arc<Manager>, url: String, dir: &std::path::Path) -> u64 {
    m.add(AddRequest { url, save_dir: Some(dir.to_path_buf()), start: true, ..Default::default() }).unwrap().id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn multi_segment_download() {
    let data = data();
    let base = server(data.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, format!("{base}/file.bin"), tmp.path());
    assert_eq!(wait_for(&mut rx, id, &[Status::Completed, Status::Error], 30).await, Status::Completed);
    let t = m.task(id).unwrap();
    assert!(t.resumable);
    assert!(t.segments.len() >= 8, "segments: {}", t.segments.len());
    assert_eq!(std::fs::read(t.final_path()).unwrap(), *data);
    assert!(!t.part_path().exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn pause_and_resume() {
    let data = data();
    let base = server(data.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, format!("{base}/slow.bin"), tmp.path());
    wait_for(&mut rx, id, &[Status::Downloading], 10).await;
    tokio::time::sleep(Duration::from_millis(600)).await;
    m.stop(id);
    assert_eq!(wait_for(&mut rx, id, &[Status::Paused], 10).await, Status::Paused);
    let paused = m.task(id).unwrap();
    assert!(paused.downloaded > 0 && paused.downloaded < data.len() as u64, "downloaded {}", paused.downloaded);
    assert!(paused.part_path().exists());

    // Reload from disk to prove that progress survives a restart.
    drop(m);
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let before = m.task(id).unwrap().progress_bytes();
    assert!(before > 0);
    m.start(id);
    assert_eq!(wait_for(&mut rx, id, &[Status::Completed, Status::Error], 60).await, Status::Completed);
    assert_eq!(std::fs::read(m.task(id).unwrap().final_path()).unwrap(), *data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn server_without_range() {
    let data = data();
    let base = server(data.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, format!("{base}/norange.bin"), tmp.path());
    assert_eq!(wait_for(&mut rx, id, &[Status::Completed, Status::Error], 30).await, Status::Completed);
    let t = m.task(id).unwrap();
    assert!(!t.resumable);
    assert_eq!(std::fs::read(t.final_path()).unwrap(), *data);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn not_found_is_error() {
    let base = server(data()).await;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, format!("{base}/missing.zip"), tmp.path());
    assert_eq!(wait_for(&mut rx, id, &[Status::Completed, Status::Error], 30).await, Status::Error);
    assert!(m.task(id).unwrap().error.unwrap().contains("404"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn queue_runs_and_finishes() {
    let data = data();
    let base = server(data.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    for i in 0..3 {
        m.add(AddRequest {
            url: format!("{base}/file.bin?{i}"),
            file_name: Some(format!("q{i}.bin")),
            save_dir: Some(tmp.path().to_path_buf()),
            queue: Some("main".into()),
            ..Default::default()
        })
        .unwrap();
    }
    m.start_queue();
    tokio::time::timeout(Duration::from_secs(60), async {
        loop {
            if let Ok(Event::QueueDone) = rx.recv().await {
                break;
            }
        }
    })
    .await
    .unwrap();
    for t in m.tasks() { assert_eq!(t.status, Status::Completed, "{:?}", t.error); }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn expired_link_is_refreshed_and_resumed() {
    let data = data();
    let base = server(data.clone()).await;
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, format!("{base}/slow.bin"), tmp.path());
    wait_for(&mut rx, id, &[Status::Downloading], 10).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    m.stop(id);
    wait_for(&mut rx, id, &[Status::Paused], 10).await;
    let partial = m.task(id).unwrap().progress_bytes();
    assert!(partial > 0);

    // The signed link dies: resuming must ask for a new address instead of restarting.
    m.refresh_url(id, format!("{base}/gone/slow.bin"));
    m.start(id);
    let referer = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(cmb_core::Event::LinkExpired { id: eid, referer }) = rx.recv().await {
                if eid == id { return referer; }
            }
        }
    })
    .await
    .unwrap();
    assert!(referer.is_none());
    let t = m.task(id).unwrap();
    assert!(t.link_expired && t.status == Status::Error);
    assert_eq!(t.progress_bytes(), partial, "progress must be kept");

    // A download of some other file must not be taken.
    m.begin_refresh(id);
    let other = cmb_core::FreshLink { url: format!("{base}/file.bin"), file_name: Some("other.zip".into()), size: Some(1), ..Default::default() };
    assert!(m.apply_refresh(&other).is_none());

    // The user clicks the download again in the browser: new URL + cookies.
    let fresh = cmb_core::FreshLink {
        url: format!("{base}/slow.bin"),
        file_name: Some("slow.bin".into()),
        size: Some(data.len() as u64),
        cookies: Some("session=new".into()),
        ..Default::default()
    };
    let t = m.apply_refresh(&fresh).expect("should match the waiting download");
    assert_eq!(t.cookies.as_deref(), Some("session=new"));
    assert!(m.refresh_target().is_none());
    assert_eq!(wait_for(&mut rx, id, &[Status::Completed, Status::Error], 60).await, Status::Completed);
    let t = m.task(id).unwrap();
    let got = std::fs::read(t.final_path()).unwrap();
    let diff = got.iter().zip(data.iter()).position(|(a, b)| a != b);
    assert!(got.len() == data.len() && diff.is_none(), "len {} vs {}, first diff {:?}, segs {:?}", got.len(), data.len(), diff, t.segments);
}
