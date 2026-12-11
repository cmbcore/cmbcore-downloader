//! Named-pipe link between `cmb-host` (one per browser connection) and the app.
//! Framing: one JSON object per line, both directions.

use cmb_proto::{ToApp, ToExt, PIPE_NAME};
use std::future::Future;
use std::io;
use std::sync::Arc;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{broadcast, mpsc};

#[cfg(windows)]
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};

/// Returns `true` when another process already owns the pipe (app already running).
#[cfg(windows)]
pub fn server_exists() -> bool {
    ClientOptions::new().open(PIPE_NAME).is_ok()
        || matches!(ClientOptions::new().open(PIPE_NAME), Err(e) if e.raw_os_error() == Some(231))
}

/// Run the pipe server forever. `on_msg` answers each incoming message;
/// `push` broadcasts unsolicited messages (e.g. new config) to every connected browser.
#[cfg(windows)]
pub async fn serve<F, Fut>(on_msg: F, push: broadcast::Sender<ToExt>) -> io::Result<()>
where
    F: Fn(ToApp) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Vec<ToExt>> + Send + 'static,
{
    let on_msg = Arc::new(on_msg);
    let mut server = ServerOptions::new().first_pipe_instance(true).create(PIPE_NAME)?;
    loop {
        server.connect().await?;
        let conn = server;
        server = ServerOptions::new().create(PIPE_NAME)?;
        let (on_msg, push_rx) = (on_msg.clone(), push.subscribe());
        tokio::spawn(async move {
            if let Err(e) = handle(conn, on_msg, push_rx).await {
                tracing::debug!("pipe connection closed: {e}");
            }
        });
    }
}

#[cfg(windows)]
async fn handle<F, Fut>(conn: NamedPipeServer, on_msg: Arc<F>, mut push_rx: broadcast::Receiver<ToExt>) -> io::Result<()>
where
    F: Fn(ToApp) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Vec<ToExt>> + Send + 'static,
{
    let (r, mut w) = tokio::io::split(conn);
    let (tx, mut rx) = mpsc::unbounded_channel::<ToExt>();
    let writer = tokio::spawn(async move {
        loop {
            let msg = tokio::select! {
                m = rx.recv() => match m { Some(m) => m, None => break },
                m = push_rx.recv() => match m {
                    Ok(m) => m,
                    Err(broadcast::error::RecvError::Lagged(_)) => continue,
                    Err(_) => break,
                },
            };
            let mut line = serde_json::to_vec(&msg).unwrap();
            line.push(b'\n');
            if w.write_all(&line).await.is_err() || w.flush().await.is_err() {
                break;
            }
        }
    });
    let mut lines = BufReader::new(r).lines();
    while let Some(line) = lines.next_line().await? {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str::<ToApp>(&line) {
            Ok(msg) => {
                for reply in on_msg(msg).await {
                    let _ = tx.send(reply);
                }
            }
            Err(e) => {
                let _ = tx.send(ToExt::Error { message: format!("bad message: {e}") });
            }
        }
    }
    drop(tx);
    writer.abort();
    Ok(())
}

/// Connect to the app's pipe, waiting while all instances are busy.
#[cfg(windows)]
pub async fn connect() -> io::Result<NamedPipeClient> {
    const ERROR_PIPE_BUSY: i32 = 231;
    for _ in 0..50 {
        match ClientOptions::new().open(PIPE_NAME) {
            Ok(c) => return Ok(c),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(std::time::Duration::from_millis(50)).await
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "pipe busy"))
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[tokio::test]
    async fn roundtrip() {
        // Use the real pipe name only if the app is not running on this machine.
        if server_exists() {
            return;
        }
        let (push, _) = broadcast::channel(8);
        tokio::spawn(serve(|m| async move {
            match m {
                ToApp::Ping => vec![ToExt::Pong],
                _ => vec![ToExt::Ack { accepted: true }],
            }
        }, push));
        tokio::time::sleep(std::time::Duration::from_millis(100)).await;
        let c = connect().await.unwrap();
        let (r, mut w) = tokio::io::split(c);
        w.write_all(b"{\"type\":\"ping\"}\n").await.unwrap();
        let mut lines = BufReader::new(r).lines();
        let reply = lines.next_line().await.unwrap().unwrap();
        assert_eq!(serde_json::from_str::<ToExt>(&reply).unwrap(), ToExt::Pong);
    }
}
