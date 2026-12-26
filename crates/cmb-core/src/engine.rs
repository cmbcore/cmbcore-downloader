//! Multi-connection HTTP downloader with dynamic segmentation.
//!
//! The file is split into segments. Each worker owns one segment at a time; when a worker
//! runs out of work it takes over the second half of the largest remaining segment
//! (that is what keeps every connection busy until the very end).
//!
//! A server that allows only a few connections refuses the others (429/503). Those workers
//! leave and the accepted ones do the rest; the last worker always stays and retries.

use crate::error::{Error, Result};
use crate::http::ReqParams;
use crate::limiter::Limiter;
use crate::task::Segment;
use crate::util::write_at;
use futures_util::StreamExt;
use reqwest::{Client, StatusCode};
use std::fs::File;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::task::JoinSet;
use tokio_util::sync::CancellationToken;

/// Do not split a remaining range smaller than this.
pub const MIN_SPLIT: u64 = 256 * 1024;

#[derive(Debug, Clone, Copy)]
pub struct Slot {
    pub seg: Segment,
    pub active: bool,
}

/// State shared between workers and the manager's progress ticker.
pub struct Shared {
    pub slots: Mutex<Vec<Slot>>,
    /// Bytes received since start (for speed calculation).
    pub received: AtomicU64,
    /// Workers still running. Only changed while `slots` is locked, so that a worker never
    /// leaves unfinished work behind counting on another one that is leaving too.
    workers: AtomicUsize,
}

impl Shared {
    pub fn new(segs: &[Segment]) -> Self {
        Self {
            slots: Mutex::new(segs.iter().map(|&seg| Slot { seg, active: false }).collect()),
            received: AtomicU64::new(0),
            workers: AtomicUsize::new(0),
        }
    }
    pub fn segments(&self) -> Vec<Segment> {
        self.slots.lock().unwrap().iter().map(|s| s.seg).collect()
    }
    pub fn active_count(&self) -> usize {
        self.slots.lock().unwrap().iter().filter(|s| s.active).count()
    }
    pub fn downloaded(&self) -> u64 {
        self.slots.lock().unwrap().iter().map(|s| s.seg.done()).sum()
    }
}

/// Initial split of a new download.
pub fn initial_segments(size: Option<u64>, resumable: bool, connections: usize) -> Vec<Segment> {
    match size {
        Some(size) if resumable && size > 0 => {
            let n = connections.max(1).min(((size / MIN_SPLIT).max(1)) as usize) as u64;
            let chunk = size / n;
            (0..n)
                .map(|i| {
                    let start = i * chunk;
                    let end = if i == n - 1 { size } else { start + chunk };
                    Segment { start, end, pos: start }
                })
                .collect()
        }
        Some(size) => vec![Segment { start: 0, end: size, pos: 0 }],
        None => vec![Segment { start: 0, end: u64::MAX, pos: 0 }],
    }
}

pub struct Ctx {
    pub client: Client,
    pub params: ReqParams,
    pub url: String,
    pub file: Arc<File>,
    pub global_limit: Arc<Limiter>,
    pub task_limit: Arc<Limiter>,
    pub cancel: CancellationToken,
    pub connections: usize,
    /// Limits connections per host (shared by all downloads).
    pub host_limit: Option<Arc<tokio::sync::Semaphore>>,
    pub resumable: bool,
    pub max_retries: u32,
    pub read_timeout: Duration,
    /// Ask for at most this many bytes per request, then continue with a new request on
    /// the same connection (0 = whole segment). YouTube throttles large ranges.
    pub max_request: u64,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    Completed,
    Cancelled,
}

pub async fn run(ctx: Arc<Ctx>, shared: Arc<Shared>) -> Result<Outcome> {
    // An internal token lets one worker's fatal error stop the others.
    let stop = ctx.cancel.child_token();
    let workers = if ctx.resumable { ctx.connections.max(1) } else { 1 };
    shared.workers.store(workers, Ordering::Relaxed);
    let mut set = JoinSet::new();
    for _ in 0..workers {
        let (ctx, shared, stop) = (ctx.clone(), shared.clone(), stop.clone());
        set.spawn(async move { worker(ctx, shared, stop).await });
    }
    let mut first_err = None;
    while let Some(res) = set.join_next().await {
        let res = res.unwrap_or_else(|e| Err(Error::Other(format!("worker panic: {e}"))));
        if let Err(e) = res {
            if first_err.is_none() {
                stop.cancel();
                first_err = Some(e);
            }
        }
    }
    if ctx.cancel.is_cancelled() {
        return Ok(Outcome::Cancelled);
    }
    if let Some(e) = first_err {
        return Err(e);
    }
    let complete = shared.slots.lock().unwrap().iter().all(|s| s.seg.is_complete());
    if complete { Ok(Outcome::Completed) } else { Err(Error::UnexpectedEof) }
}

/// Pick the next piece of work, or sign the worker off when there is none left.
fn claim(shared: &Shared, resumable: bool) -> Option<usize> {
    let mut slots = shared.slots.lock().unwrap();
    let mut work = pick(&mut slots, resumable);
    if let (Some(i), true, 1) = (work, resumable, shared.workers.load(Ordering::Relaxed)) {
        work = Some(join_following(&mut slots, i));
    }
    if work.is_none() {
        shared.workers.fetch_sub(1, Ordering::Relaxed);
    }
    work
}

/// The only worker left takes the untouched segments right after its own in one request:
/// every extra request is another chance to be refused. Returns the new index of `i`.
fn join_following(slots: &mut Vec<Slot>, mut i: usize) -> usize {
    while let Some(j) = slots.iter().position(|s| !s.active && s.seg.start == slots[i].seg.end && s.seg.pos == s.seg.start && !s.seg.is_complete()) {
        slots[i].seg.end = slots[j].seg.end;
        slots.remove(j);
        if j < i {
            i -= 1;
        }
    }
    i
}

/// An idle unfinished segment, or half of the largest active one.
fn pick(slots: &mut Vec<Slot>, resumable: bool) -> Option<usize> {
    if let Some(i) = slots.iter().position(|s| !s.active && !s.seg.is_complete()) {
        if !resumable && slots[i].seg.pos != slots[i].seg.start {
            // No Range support: the only way to continue is from the beginning.
            slots[i].seg.pos = slots[i].seg.start;
        }
        slots[i].active = true;
        return Some(i);
    }
    if !resumable {
        return None;
    }
    let (i, remaining) = slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.active && s.seg.end != u64::MAX)
        .map(|(i, s)| (i, s.seg.end.saturating_sub(s.seg.pos)))
        .max_by_key(|&(_, r)| r)?;
    if remaining < MIN_SPLIT * 2 {
        return None;
    }
    let mid = slots[i].seg.pos + remaining / 2;
    let end = slots[i].seg.end;
    slots[i].seg.end = mid;
    slots.push(Slot { seg: Segment { start: mid, end, pos: mid }, active: true });
    Some(slots.len() - 1)
}

/// Give segment `i` back. With `leave`, also sign the worker off unless it is the last one;
/// returns whether it was signed off.
fn release(shared: &Shared, i: usize, leave: bool) -> bool {
    let mut slots = shared.slots.lock().unwrap();
    slots[i].active = false;
    let leave = leave && shared.workers.load(Ordering::Relaxed) > 1;
    if leave {
        shared.workers.fetch_sub(1, Ordering::Relaxed);
    }
    leave
}

async fn worker(ctx: Arc<Ctx>, shared: Arc<Shared>, stop: CancellationToken) -> Result<()> {
    let mut failures = 0u32;
    loop {
        if stop.is_cancelled() {
            return Ok(());
        }
        let _permit = match &ctx.host_limit {
            Some(sem) => tokio::select! {
                _ = stop.cancelled() => return Ok(()),
                p = sem.clone().acquire_owned() => p.ok(),
            },
            None => None,
        };
        let Some(i) = claim(&shared, ctx.resumable) else { return Ok(()) };
        let res = fetch(&ctx, &shared, &stop, i).await;
        let refused = res.as_ref().is_err_and(Error::is_refusal);
        if release(&shared, i, refused) {
            tracing::info!("segment {i}: máy chủ từ chối thêm kết nối; giảm số kết nối");
            return Ok(());
        }
        match res {
            Ok(()) => failures = 0,
            Err(_) if stop.is_cancelled() => return Ok(()),
            Err(e) if e.is_transient() && failures < ctx.max_retries => {
                failures += 1;
                let delay = Duration::from_secs((1u64 << failures.min(5)).min(30));
                tracing::warn!("segment {i}: {e}; thử lại sau {delay:?} (lần {failures})");
                tokio::select! {
                    _ = stop.cancelled() => return Ok(()),
                    _ = tokio::time::sleep(delay) => {}
                }
            }
            Err(e) => return Err(e),
        }
    }
}

async fn http_stream(ctx: &Ctx, stop: &CancellationToken, start_pos: u64, end: u64) -> Result<futures_util::stream::BoxStream<'static, Result<bytes::Bytes>>> {
    let req = if ctx.resumable {
        // Ask until our segment end; a split may shrink the segment later and we simply
        // stop reading at the new end.
        let end_incl = (end != u64::MAX).then(|| end - 1);
        ctx.params.get_range(&ctx.client, &ctx.url, start_pos, end_incl)
    } else {
        ctx.params.get(&ctx.client, &ctx.url)
    };
    let resp = tokio::select! {
        _ = stop.cancelled() => return Ok(futures_util::stream::empty().boxed()),
        r = req.send() => r?,
    };
    let status = resp.status();
    if !status.is_success() {
        return Err(Error::Status(status.as_u16()));
    }
    if ctx.resumable {
        if status != StatusCode::PARTIAL_CONTENT {
            return Err(Error::RangeNotSupported);
        }
        let cr_start = resp
            .headers()
            .get(reqwest::header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.strip_prefix("bytes "))
            .and_then(|v| v.split('-').next())
            .and_then(|v| v.trim().parse::<u64>().ok());
        if cr_start.is_some_and(|s| s != start_pos) {
            return Err(Error::RangeNotSupported);
        }
    }
    Ok(resp.bytes_stream().map(|r| r.map_err(Error::from)).boxed())
}

/// End (exclusive) of the next request for a segment `[pos, end)`.
fn request_end(ctx: &Ctx, pos: u64, end: u64) -> u64 {
    if ctx.max_request > 0 && ctx.resumable && end != u64::MAX {
        end.min(pos.saturating_add(ctx.max_request))
    } else {
        end
    }
}

async fn fetch(ctx: &Ctx, shared: &Shared, stop: &CancellationToken, i: usize) -> Result<()> {
    let (start_pos, end) = {
        let s = shared.slots.lock().unwrap()[i].seg;
        (s.pos, s.end)
    };
    let mut stream: futures_util::stream::BoxStream<'static, Result<bytes::Bytes>> = if ctx.url.starts_with("ftp://") {
        let offset = if ctx.resumable { start_pos } else { 0 };
        tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            r = crate::ftp::retr_stream(&ctx.url, &ctx.params, offset) => r?,
        }
    } else {
        http_stream(ctx, stop, start_pos, request_end(ctx, start_pos, end)).await?
    };
    let mut req_end = request_end(ctx, start_pos, end);
    loop {
        let next = tokio::select! {
            _ = stop.cancelled() => return Ok(()),
            n = tokio::time::timeout(ctx.read_timeout, stream.next()) => n,
        };
        let chunk = match next {
            Err(_) => return Err(Error::Timeout),
            Ok(None) => {
                // A bounded request is complete: ask for the next window of the segment.
                let (pos, end) = {
                    let s = shared.slots.lock().unwrap()[i].seg;
                    (s.pos, s.end)
                };
                if ctx.max_request > 0 && ctx.resumable && end != u64::MAX && pos < end && pos >= req_end {
                    req_end = request_end(ctx, pos, end);
                    stream = http_stream(ctx, stop, pos, req_end).await?;
                    continue;
                }
                break;
            }
            Ok(Some(c)) => c?,
        };
        ctx.global_limit.acquire(chunk.len()).await;
        ctx.task_limit.acquire(chunk.len()).await;

        // Reserve the bytes under the lock (a concurrent split can only move `end`
        // down to a point >= our new `pos`), then write outside of it.
        let (write_pos, n, reached_end) = {
            let mut slots = shared.slots.lock().unwrap();
            let seg = &mut slots[i].seg;
            let n = (seg.end.saturating_sub(seg.pos)).min(chunk.len() as u64) as usize;
            let p = seg.pos;
            seg.pos += n as u64;
            (p, n, seg.pos >= seg.end)
        };
        if n > 0 {
            if let Err(e) = write_at(&ctx.file, &chunk[..n], write_pos) {
                shared.slots.lock().unwrap()[i].seg.pos = write_pos;
                return Err(e.into());
            }
            shared.received.fetch_add(n as u64, Ordering::Relaxed);
        }
        if reached_end {
            return Ok(());
        }
    }
    // Stream ended.
    let mut slots = shared.slots.lock().unwrap();
    let seg = &mut slots[i].seg;
    if seg.end == u64::MAX {
        seg.end = seg.pos; // unknown size: the end of the stream is the end of the file
        Ok(())
    } else if seg.pos >= seg.end {
        Ok(())
    } else {
        Err(Error::UnexpectedEof)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn split_initial() {
        let s = initial_segments(Some(10 * MIN_SPLIT), true, 4);
        assert_eq!(s.len(), 4);
        assert_eq!(s.last().unwrap().end, 10 * MIN_SPLIT);
        assert_eq!(initial_segments(Some(100), true, 8).len(), 1);
        assert_eq!(initial_segments(None, false, 8)[0].end, u64::MAX);
    }

    #[test]
    fn last_worker_never_leaves() {
        let shared = Shared::new(&initial_segments(Some(8 * MIN_SPLIT), true, 2));
        shared.workers.store(2, Ordering::Relaxed);
        let (a, b) = (claim(&shared, true).unwrap(), claim(&shared, true).unwrap());
        assert!(release(&shared, a, true));
        assert!(!release(&shared, b, true));
        assert!(claim(&shared, true).is_some());
    }

    #[test]
    fn only_worker_joins_untouched_segments() {
        let seg = |start, end, pos| Segment { start, end, pos };
        // Out of order (as after splits); the last one was already started.
        let shared = Shared::new(&[seg(20, 30, 20), seg(0, 10, 4), seg(10, 20, 10), seg(30, 40, 35)]);
        shared.slots.lock().unwrap()[0].active = true; // not yet available
        shared.workers.store(1, Ordering::Relaxed);
        let i = claim(&shared, true).unwrap();
        assert_eq!(shared.segments(), [seg(20, 30, 20), seg(0, 20, 4), seg(30, 40, 35)]);
        assert_eq!(i, 1);
        shared.slots.lock().unwrap()[0].active = false;
        release(&shared, i, false);
        let mut slots = shared.slots.lock().unwrap();
        assert_eq!(join_following(&mut slots, 1), 0);
        assert_eq!(slots.iter().map(|s| s.seg).collect::<Vec<_>>(), [seg(0, 30, 4), seg(30, 40, 35)]);
    }

    #[test]
    fn claim_splits_largest() {
        let shared = Shared::new(&[Segment { start: 0, end: 8 * MIN_SPLIT, pos: 0 }]);
        assert_eq!(claim(&shared, true), Some(0));
        assert_eq!(claim(&shared, true), Some(1));
        let segs = shared.segments();
        assert_eq!(segs[0].end, 4 * MIN_SPLIT);
        assert_eq!(segs[1], Segment { start: 4 * MIN_SPLIT, end: 8 * MIN_SPLIT, pos: 4 * MIN_SPLIT });
    }
}
