//! Minimal passive-mode FTP client (binary RETR with REST), enough for downloading.
//! Each download connection opens its own control + data connection, so files can be
//! fetched with several connections in parallel like HTTP.

use crate::error::{Error, Result};
use crate::http::{ProbeInfo, ReqParams};
use crate::util;
use bytes::Bytes;
use futures_util::stream::BoxStream;
use futures_util::StreamExt;
use percent_encoding::percent_decode_str;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::net::tcp::{OwnedReadHalf, OwnedWriteHalf};
use tokio::net::TcpStream;

const TIMEOUT: Duration = Duration::from_secs(30);

pub struct Control {
    reader: BufReader<OwnedReadHalf>,
    writer: OwnedWriteHalf,
    peer: SocketAddr,
}

fn ferr(msg: impl Into<String>) -> Error {
    Error::Ftp(msg.into())
}

async fn timed<T>(f: impl std::future::Future<Output = std::io::Result<T>>) -> Result<T> {
    tokio::time::timeout(TIMEOUT, f).await.map_err(|_| Error::Timeout)?.map_err(Error::Io)
}

impl Control {
    async fn reply(&mut self) -> Result<(u16, String)> {
        let mut text = String::new();
        let mut line = String::new();
        line.clear();
        if timed(self.reader.read_line(&mut line)).await? == 0 {
            return Err(Error::UnexpectedEof);
        }
        let code: u16 = line.get(..3).and_then(|c| c.parse().ok()).ok_or_else(|| ferr(format!("phản hồi lạ: {}", line.trim())))?;
        text.push_str(line.trim_end());
        if line.as_bytes().get(3) == Some(&b'-') {
            // multi-line reply: ends with "<code> "
            let end = format!("{code} ");
            loop {
                line.clear();
                if timed(self.reader.read_line(&mut line)).await? == 0 {
                    return Err(Error::UnexpectedEof);
                }
                text.push('\n');
                text.push_str(line.trim_end());
                if line.starts_with(&end) {
                    break;
                }
            }
        }
        Ok((code, text))
    }

    async fn cmd(&mut self, c: &str) -> Result<(u16, String)> {
        timed(self.writer.write_all(format!("{c}\r\n").as_bytes())).await?;
        self.reply().await
    }

    async fn expect(&mut self, c: &str, ok: &[u16]) -> Result<String> {
        let (code, text) = self.cmd(c).await?;
        if ok.contains(&code) {
            Ok(text)
        } else {
            let shown = if c.starts_with("PASS") { "PASS ***" } else { c };
            Err(match code {
                530 => Error::Status(401),
                550 => Error::Status(404),
                _ => ferr(format!("{shown} → {text}")),
            })
        }
    }

    /// Open a data connection (EPSV, falling back to PASV).
    async fn passive(&mut self) -> Result<TcpStream> {
        let addr = match self.cmd("EPSV").await? {
            (229, text) => {
                let port: u16 = text
                    .split("|||")
                    .nth(1)
                    .and_then(|r| r.split('|').next())
                    .and_then(|p| p.parse().ok())
                    .ok_or_else(|| ferr(format!("EPSV: {text}")))?;
                SocketAddr::new(self.peer.ip(), port)
            }
            _ => {
                let text = self.expect("PASV", &[227]).await?;
                let inner = text.split('(').nth(1).and_then(|r| r.split(')').next()).ok_or_else(|| ferr(format!("PASV: {text}")))?;
                let n: Vec<u16> = inner.split(',').filter_map(|x| x.trim().parse().ok()).collect();
                if n.len() != 6 {
                    return Err(ferr(format!("PASV: {text}")));
                }
                // Many servers behind NAT announce a private address: use the control peer.
                SocketAddr::new(self.peer.ip(), n[4] * 256 + n[5])
            }
        };
        timed(TcpStream::connect(addr)).await
    }
}

pub struct Target {
    pub path: String,
    pub file_name: Option<String>,
}

pub async fn connect(url: &str, params: &ReqParams) -> Result<(Control, Target)> {
    let u = url::Url::parse(url).map_err(|e| Error::BadUrl(e.to_string()))?;
    let host = u.host_str().ok_or_else(|| Error::BadUrl("thiếu máy chủ".into()))?.to_string();
    let port = u.port().unwrap_or(21);
    let stream = timed(TcpStream::connect((host.as_str(), port))).await?;
    let peer = stream.peer_addr()?;
    let (r, w) = stream.into_split();
    let mut c = Control { reader: BufReader::new(r), writer: w, peer };
    let (code, text) = c.reply().await?;
    if code != 220 {
        return Err(ferr(format!("chào: {text}")));
    }
    let (user, pass) = if !u.username().is_empty() {
        (
            percent_decode_str(u.username()).decode_utf8_lossy().to_string(),
            percent_decode_str(u.password().unwrap_or("")).decode_utf8_lossy().to_string(),
        )
    } else if let Some((usr, pw)) = &params.auth {
        (usr.clone(), pw.clone())
    } else {
        ("anonymous".into(), "anonymous@".into())
    };
    match c.cmd(&format!("USER {user}")).await? {
        (230, _) => {}
        (331 | 332, _) => {
            c.expect(&format!("PASS {pass}"), &[230, 202]).await?;
        }
        (530, _) => return Err(Error::Status(401)),
        (_, t) => return Err(ferr(format!("USER → {t}"))),
    }
    c.expect("TYPE I", &[200]).await?;
    let path = percent_decode_str(u.path()).decode_utf8_lossy().to_string();
    let file_name = util::filename_from_url(url);
    Ok((c, Target { path, file_name }))
}

pub async fn probe(url: &str, params: &ReqParams) -> Result<ProbeInfo> {
    let (mut c, t) = connect(url, params).await?;
    let size = match c.cmd(&format!("SIZE {}", t.path)).await? {
        (213, text) => text.split_whitespace().nth(1).and_then(|s| s.parse().ok()),
        (550, _) => return Err(Error::Status(404)),
        _ => None,
    };
    let resumable = matches!(c.cmd("REST 0").await?, (350, _));
    let last_modified = match c.cmd(&format!("MDTM {}", t.path)).await? {
        (213, text) => text.split_whitespace().nth(1).map(str::to_string),
        _ => None,
    };
    let _ = c.cmd("QUIT").await;
    Ok(ProbeInfo {
        final_url: url.to_string(),
        size,
        resumable: resumable && size.is_some(),
        etag: None,
        last_modified,
        file_name: t.file_name,
        mime: None,
    })
}

/// Stream the file from `offset`. The control connection lives as long as the stream.
pub async fn retr_stream(url: &str, params: &ReqParams, offset: u64) -> Result<BoxStream<'static, Result<Bytes>>> {
    let (mut c, t) = connect(url, params).await?;
    let data = c.passive().await?;
    if offset > 0 {
        let (code, _) = c.cmd(&format!("REST {offset}")).await?;
        if code != 350 {
            return Err(Error::RangeNotSupported);
        }
    }
    c.expect(&format!("RETR {}", t.path), &[125, 150]).await?;
    let control = c;
    let s = tokio_util::io::ReaderStream::with_capacity(data, 64 * 1024).map(move |r| {
        let _keep_alive = &control;
        r.map_err(Error::Io)
    });
    Ok(s.boxed())
}
