//! Servers that accept only a few connections, or that hang up on browser look-alikes.

use cmb_core::{AddRequest, Event, Manager, Status};
use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
use std::sync::Arc;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn data() -> Arc<Vec<u8>> {
    Arc::new((0..5_000_000u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect())
}

#[derive(Default)]
struct Stats {
    active: AtomicUsize,
    refused: AtomicUsize,
    hung_up: AtomicUsize,
}

/// Serves ranges of `data`, slowly. More than `max_active` transfers at once get `refusal`;
/// with `no_browsers`, a request with a browser's User-Agent is cut off without an answer.
async fn server(data: Arc<Vec<u8>>, max_active: usize, refusal: &'static str, no_browsers: bool) -> (String, Arc<Stats>) {
    let l = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", l.local_addr().unwrap());
    let stats = Arc::new(Stats::default());
    let st = stats.clone();
    tokio::spawn(async move {
        loop {
            let (mut s, _) = l.accept().await.unwrap();
            let (data, st) = (data.clone(), st.clone());
            tokio::spawn(async move {
                let mut buf = vec![0u8; 8192];
                let mut n = 0;
                while !buf[..n].windows(4).any(|w| w == b"\r\n\r\n") {
                    let r = s.read(&mut buf[n..]).await.unwrap_or(0);
                    if r == 0 { return; }
                    n += r;
                }
                let req = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                if no_browsers && req.contains("chrome/") {
                    st.hung_up.fetch_add(1, SeqCst);
                    return;
                }
                if st.active.fetch_add(1, SeqCst) >= max_active {
                    st.active.fetch_sub(1, SeqCst);
                    st.refused.fetch_add(1, SeqCst);
                    let _ = s.write_all(format!("HTTP/1.1 {refusal}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await;
                    return;
                }
                let (a, b) = req.lines().find_map(|l| l.strip_prefix("range: bytes=")).unwrap().split_once('-').unwrap();
                let a: usize = a.trim().parse().unwrap();
                let end = b.trim().parse::<usize>().map_or(data.len(), |b| b + 1);
                let head = format!(
                    "HTTP/1.1 206 Partial Content\r\nContent-Length: {}\r\nContent-Range: bytes {a}-{}/{}\r\nConnection: close\r\n\r\n",
                    end - a, end - 1, data.len()
                );
                let mut ok = s.write_all(head.as_bytes()).await.is_ok();
                for c in data[a..end].chunks(16 * 1024) {
                    if !ok { break; }
                    ok = s.write_all(c).await.is_ok();
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                st.active.fetch_sub(1, SeqCst);
            });
        }
    });
    (base, stats)
}

/// Download `url` and check the file; the user agent is the app's own unless given.
async fn download(url: String, data: &[u8]) {
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = m.add(AddRequest { url, save_dir: Some(tmp.path().to_path_buf()), start: true, ..Default::default() }).unwrap().id;
    let t = tokio::time::timeout(Duration::from_secs(60), async {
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
    assert_eq!(t.status, Status::Completed, "{:?}", t.error);
    assert!(std::fs::read(t.final_path()).unwrap() == data, "file differs");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn fewer_connections_after_429() {
    let data = data();
    let (base, st) = server(data.clone(), 2, "429 Too Many Requests", false).await;
    download(format!("{base}/file.bin"), &data).await;
    let refused = st.refused.load(SeqCst);
    assert!((1..=9).contains(&refused), "refused {refused} times: refused connections must not keep knocking");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn single_connection_server_answering_503() {
    let data = data();
    let (base, st) = server(data.clone(), 1, "503 Service Unavailable", false).await;
    download(format!("{base}/file.bin"), &data).await;
    let refused = st.refused.load(SeqCst);
    assert!((1..=11).contains(&refused), "refused {refused} times");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
async fn plain_user_agent_when_the_server_hangs_up_on_browsers() {
    let data = data();
    let (base, st) = server(data.clone(), 99, "", true).await;
    download(format!("{base}/file.bin"), &data).await;
    assert!(st.hung_up.load(SeqCst) >= 1, "the normal user agent must be tried first");
}
