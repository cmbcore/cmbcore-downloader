//! YouTube through yt-dlp. These hit the network (and fetch yt-dlp on first run):
//! `cargo test -p cmb-core --test ytdlp -- --ignored --test-threads 1`

use cmb_core::{AddRequest, DownloadKind, Event, Manager, Status};
use std::sync::Arc;
use std::time::Duration;

async fn wait_for(rx: &mut tokio::sync::broadcast::Receiver<Event>, id: u64, want: &[Status], secs: u64) -> cmb_core::Task {
    tokio::time::timeout(Duration::from_secs(secs), async {
        loop {
            if let Ok(Event::Updated { task }) = rx.recv().await {
                if task.id == id && want.contains(&task.status) {
                    return task;
                }
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {want:?}"))
}

fn add(m: &Arc<Manager>, video: &str, format: &str, name: &str, dir: &std::path::Path) -> u64 {
    m.add(AddRequest {
        url: format!("https://www.youtube.com/watch?v={video}"),
        kind: DownloadKind::Ytdlp,
        format: Some(format.into()),
        file_name: Some(name.into()),
        save_dir: Some(dir.to_path_buf()),
        start: true,
        ..Default::default()
    })
    .unwrap()
    .id
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn merged_video_and_audio_only() {
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, "jNQXAC9IVRw", "bv*[height<=240]+ba[ext=m4a]/b", "Me at the zoo.mp4", tmp.path());
    let t = wait_for(&mut rx, id, &[Status::Completed, Status::Error], 300).await;
    assert_eq!(t.status, Status::Completed, "{:?}", t.error);
    let out = tmp.path().join("Me at the zoo.mp4");
    assert!(std::fs::metadata(&out).unwrap().len() > 100_000);
    assert_eq!(m.task(id).unwrap().size, Some(std::fs::metadata(&out).unwrap().len()));
    // Only the merged file is left.
    assert_eq!(std::fs::read_dir(tmp.path()).unwrap().filter(|e| e.as_ref().unwrap().path().is_file()).count(), 1);

    let id = add(&m, "jNQXAC9IVRw", "ba[ext=m4a]/ba", "zoo audio.m4a", tmp.path());
    let t = wait_for(&mut rx, id, &[Status::Completed, Status::Error], 300).await;
    assert_eq!(t.status, Status::Completed, "{:?}", t.error);
    assert!(tmp.path().join("zoo audio.m4a").exists());
}

#[tokio::test(flavor = "multi_thread", worker_threads = 4)]
#[ignore]
async fn pause_and_resume() {
    let tmp = tempfile::tempdir().unwrap();
    let m = Manager::with_dir(tokio::runtime::Handle::current(), tmp.path().join("cfg"));
    let mut rx = m.subscribe();
    let id = add(&m, "aqz-KE-bpKQ", "bv*[height<=360][vcodec^=avc1]+ba[ext=m4a]", "bbb 100% test.mp4", tmp.path());
    // Wait for real progress over several connections (segmented like a normal file), then stop.
    let (segments, connections) = tokio::time::timeout(Duration::from_secs(180), async {
        loop {
            if let Ok(Event::Progress { id: i, downloaded, segments, connections, .. }) = rx.recv().await {
                if i == id && downloaded > 2_000_000 {
                    return (segments.len(), connections);
                }
            }
        }
    })
    .await
    .expect("no progress");
    assert!(segments >= 8 && connections > 1, "segments {segments}, connections {connections}");
    m.stop(id);
    let t = wait_for(&mut rx, id, &[Status::Paused, Status::Error], 30).await;
    assert_eq!(t.status, Status::Paused);
    let partial: Vec<_> = std::fs::read_dir(tmp.path()).unwrap().filter_map(|e| e.ok()).map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    assert!(partial.iter().any(|n| n.ends_with(".s0") || n.ends_with(".part")), "{partial:?}");
    let saved = m.task(id).unwrap();
    assert!(!saved.streams.is_empty() && saved.downloaded > 0);
    // No yt-dlp process may keep writing after a stop.
    tokio::time::sleep(Duration::from_secs(2)).await;
    m.start(id);
    let t = wait_for(&mut rx, id, &[Status::Completed, Status::Error], 900).await;
    assert_eq!(t.status, Status::Completed, "{:?}", t.error);
    assert!(tmp.path().join("bbb 100% test.mp4").exists());
}
