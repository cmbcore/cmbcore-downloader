//! Native messaging host `com.cmbcore.downloader`.
//!
//! Chrome/Edge/Firefox start this program and talk to it over stdin/stdout using
//! 4-byte little-endian length-prefixed JSON. It relays every message to the app over
//! the named pipe (starting the app if needed) and relays the app's replies back.

use std::io;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

const MAX_FROM_BROWSER: usize = 64 * 1024 * 1024;

async fn write_frame<W: AsyncWriteExt + Unpin>(out: &mut W, json: &[u8]) -> io::Result<()> {
    out.write_all(&(json.len() as u32).to_le_bytes()).await?;
    out.write_all(json).await?;
    out.flush().await
}

fn launch_app() -> io::Result<()> {
    let exe = std::env::current_exe()?.with_file_name("cmb-app.exe");
    let mut cmd = std::process::Command::new(&exe);
    cmd.arg("--background");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        const CREATE_BREAKAWAY_FROM_JOB: u32 = 0x0100_0000;
        // Break away from the browser's job object so closing the browser does not kill the app.
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP | CREATE_BREAKAWAY_FROM_JOB);
        if cmd.spawn().is_ok() {
            return Ok(());
        }
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn().map(|_| ())
}

#[cfg(windows)]
async fn connect_or_launch() -> io::Result<tokio::net::windows::named_pipe::NamedPipeClient> {
    if let Ok(c) = cmb_ipc::connect().await {
        return Ok(c);
    }
    launch_app()?;
    let mut last = None;
    for _ in 0..40 {
        tokio::time::sleep(Duration::from_millis(250)).await;
        match cmb_ipc::connect().await {
            Ok(c) => return Ok(c),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("app did not start")))
}

#[cfg(windows)]
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let mut stdout = tokio::io::stdout();
    let pipe = match connect_or_launch().await {
        Ok(p) => p,
        Err(e) => {
            let msg = serde_json::json!({"type": "error", "message": format!("Không kết nối được CMBCore Downloader: {e}")});
            let _ = write_frame(&mut stdout, msg.to_string().as_bytes()).await;
            return;
        }
    };
    let (pipe_r, mut pipe_w) = tokio::io::split(pipe);

    // browser -> app
    let to_app = async move {
        let mut stdin = tokio::io::stdin();
        loop {
            let mut len = [0u8; 4];
            if stdin.read_exact(&mut len).await.is_err() {
                break; // browser closed the port
            }
            let len = u32::from_le_bytes(len) as usize;
            if len > MAX_FROM_BROWSER {
                break;
            }
            let mut buf = vec![0u8; len];
            if stdin.read_exact(&mut buf).await.is_err() {
                break;
            }
            // Re-serialise compactly so the message is guaranteed to fit on one line.
            let Ok(v) = serde_json::from_slice::<serde_json::Value>(&buf) else { continue };
            let mut line = serde_json::to_vec(&v).unwrap();
            line.push(b'\n');
            if pipe_w.write_all(&line).await.is_err() {
                break;
            }
        }
    };

    // app -> browser
    let to_browser = async move {
        let mut lines = BufReader::new(pipe_r).lines();
        while let Ok(Some(line)) = lines.next_line().await {
            if line.trim().is_empty() {
                continue;
            }
            if write_frame(&mut stdout, line.as_bytes()).await.is_err() {
                break;
            }
        }
    };

    tokio::select! {
        _ = to_app => {}
        _ = to_browser => {}
    }
}

#[cfg(not(windows))]
fn main() {
    eprintln!("cmb-host currently supports Windows only");
}
