// SPDX-License-Identifier: GPL-3.0-only

//! Minimal client for the `tailscaled` `LocalAPI` event bus.
//!
//! Used as a change signal rather than as the source of truth for everything.
//! `Notify` carries `State` and `Prefs` in a directly usable shape, but peers
//! arrive as a `NetMap` of `tailcfg.Node`, which is the daemon's internal
//! representation. Deriving `Online` and `ExitNodeOption` from that means
//! reimplementing what `ipnlocal` does internally, and that is the part most
//! likely to drift between releases. So the netmap is deliberately not
//! requested and peers keep coming from `tailscale status --json`, whose
//! `PeerStatus` shape is curated for exactly this purpose.
//!
//! Upstream is explicit that this API is "not necessarily stable and subject to
//! changes between releases", which is why every failure path here falls back
//! to polling rather than surfacing an error.

use serde::Deserialize;
use std::{io, time::Duration};
use tokio::{
    io::{AsyncBufRead, AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};

/// Standard location on Linux. `/run` is the real path on systemd systems and
/// `/var/run` is a compatibility symlink to it, so either resolves.
const SOCKET_PATHS: [&str; 2] = [
    "/var/run/tailscale/tailscaled.sock",
    "/run/tailscale/tailscaled.sock",
];

/// The Host header the `LocalAPI` insists on. No DNS lookup happens; the
/// connection is the Unix socket.
const HOST: &str = "local-tailscaled.sock";

/// `NotifyInitialState | NotifyInitialPrefs | NotifyRateLimit`.
///
/// `NotifyInitialNetMap` is deliberately absent, see the module docs. The rate
/// limit caps netmap churn we would otherwise parse only to throw away.
const MASK: u64 = (1 << 1) | (1 << 2) | (1 << 8);

/// How long to wait before reconnecting after the bus drops.
const RETRY_DELAY: Duration = Duration::from_secs(5);

#[derive(Clone, Debug)]
pub enum Event {
    /// The bus is live. The caller can stop polling.
    Connected,
    /// Something changed. Carries preferences when the notification had them.
    Notified(Option<Prefs>),
    /// The bus is unreachable. The caller should poll until [`Event::Connected`].
    Unavailable,
}

/// The subset of `ipn.Prefs` the popup acts on.
#[derive(Clone, Debug, Deserialize)]
pub struct Prefs {
    /// Whether the tailnet's DNS config is applied, i.e. `--accept-dns`.
    #[serde(rename = "CorpDNS", default)]
    pub accept_dns: bool,
}

#[derive(Debug, Deserialize)]
struct Notify {
    #[serde(rename = "Prefs", default)]
    prefs: Option<Prefs>,
}

/// Connect and stream events, reconnecting for as long as the caller listens.
pub fn events() -> impl futures::Stream<Item = Event> {
    futures::stream::unfold(Connection::Idle, |state| async move {
        match state {
            Connection::Idle => match Bus::connect().await {
                Ok(bus) => Some((Event::Connected, Connection::Live(Box::new(bus)))),
                Err(error) => {
                    tracing::debug!("localapi bus unavailable: {error}");
                    tokio::time::sleep(RETRY_DELAY).await;
                    Some((Event::Unavailable, Connection::Idle))
                }
            },
            Connection::Live(mut bus) => match bus.next_notify().await {
                Ok(Some(notify)) => {
                    Some((Event::Notified(notify.prefs), Connection::Live(bus)))
                }
                Ok(None) => {
                    tracing::debug!("localapi bus closed");
                    Some((Event::Unavailable, Connection::Idle))
                }
                Err(error) => {
                    tracing::debug!("localapi bus read failed: {error}");
                    Some((Event::Unavailable, Connection::Idle))
                }
            },
        }
    })
}

enum Connection {
    Idle,
    Live(Box<Bus>),
}

struct Bus {
    lines: Lines<BufReader<UnixStream>>,
}

impl Bus {
    async fn connect() -> io::Result<Self> {
        let mut stream = None;
        for path in SOCKET_PATHS {
            if let Ok(connected) = UnixStream::connect(path).await {
                stream = Some(connected);
                break;
            }
        }

        let mut stream = BufReader::new(stream.ok_or_else(|| {
            io::Error::new(io::ErrorKind::NotFound, "no tailscaled socket")
        })?);

        // No credentials: on Linux the `LocalAPI` authenticates by peer creds on
        // the socket. The Basic-auth token in the Go client is a macOS and
        // Windows mechanism. Reading is permitted unconditionally over the
        // Unix socket, so this works without the operator being set.
        let request = format!(
            "GET /localapi/v0/watch-ipn-bus?mask={MASK} HTTP/1.1\r\n\
             Host: {HOST}\r\n\
             Accept: application/json\r\n\
             \r\n"
        );
        stream.write_all(request.as_bytes()).await?;
        stream.flush().await?;

        let chunked = read_response_head(&mut stream).await?;

        Ok(Self {
            lines: Lines::new(stream, chunked),
        })
    }

    async fn next_notify(&mut self) -> io::Result<Option<Notify>> {
        loop {
            let Some(line) = self.lines.next_line().await? else {
                return Ok(None);
            };

            if line.iter().all(u8::is_ascii_whitespace) {
                continue;
            }

            // A payload we cannot parse is not fatal: it still means something
            // changed, which is all this stream promises.
            return Ok(Some(serde_json::from_slice(&line).unwrap_or(Notify {
                prefs: None,
            })));
        }
    }
}

/// Consume the status line and headers. Returns whether the body is chunked.
async fn read_response_head<R: AsyncBufRead + Unpin>(reader: &mut R) -> io::Result<bool> {
    let mut status = String::new();
    reader.read_line(&mut status).await?;

    if !status.contains(" 200 ") {
        return Err(io::Error::other(format!(
            "localapi refused the bus: {}",
            status.trim()
        )));
    }

    let mut chunked = false;
    loop {
        let mut header = String::new();
        if reader.read_line(&mut header).await? == 0 {
            return Err(io::Error::from(io::ErrorKind::UnexpectedEof));
        }

        let header = header.trim_end();
        if header.is_empty() {
            return Ok(chunked);
        }

        if let Some((name, value)) = header.split_once(':')
            && name.eq_ignore_ascii_case("transfer-encoding")
            && value.trim().eq_ignore_ascii_case("chunked")
        {
            chunked = true;
        }
    }
}

/// Newline-delimited body reader that understands chunked transfer encoding.
///
/// Chunk boundaries do not line up with JSON records, so decoded bytes are
/// accumulated and split on newlines separately.
struct Lines<R> {
    inner: R,
    chunked: bool,
    buffer: Vec<u8>,
    finished: bool,
}

impl<R: AsyncBufRead + Unpin> Lines<R> {
    fn new(inner: R, chunked: bool) -> Self {
        Self {
            inner,
            chunked,
            buffer: Vec::new(),
            finished: false,
        }
    }

    async fn next_line(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            if let Some(position) = self.buffer.iter().position(|byte| *byte == b'\n') {
                let mut line: Vec<u8> = self.buffer.drain(..=position).collect();
                line.pop();
                return Ok(Some(line));
            }

            if self.finished {
                if self.buffer.is_empty() {
                    return Ok(None);
                }

                return Ok(Some(std::mem::take(&mut self.buffer)));
            }

            self.fill().await?;
        }
    }

    async fn fill(&mut self) -> io::Result<()> {
        if !self.chunked {
            let mut block = [0_u8; 4096];
            let read = self.inner.read(&mut block).await?;

            if read == 0 {
                self.finished = true;
            } else {
                self.buffer.extend_from_slice(&block[..read]);
            }

            return Ok(());
        }

        let mut header = String::new();
        if self.inner.read_line(&mut header).await? == 0 {
            self.finished = true;
            return Ok(());
        }

        // "1a3\r\n" or "1a3;ext=value\r\n"
        let size = header
            .trim_end()
            .split(';')
            .next()
            .and_then(|size| usize::from_str_radix(size.trim(), 16).ok())
            .ok_or_else(|| io::Error::other(format!("bad chunk size {header:?}")))?;

        if size == 0 {
            self.finished = true;
            return Ok(());
        }

        let start = self.buffer.len();
        self.buffer.resize(start + size, 0);
        self.inner.read_exact(&mut self.buffer[start..]).await?;

        // Trailing CRLF after the chunk payload.
        let mut terminator = [0_u8; 2];
        self.inner.read_exact(&mut terminator).await?;

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn collect(body: &'static [u8], chunked: bool) -> Vec<String> {
        let mut lines = Lines::new(BufReader::new(body), chunked);
        let mut out = Vec::new();

        while let Some(line) = lines.next_line().await.expect("read should succeed") {
            out.push(String::from_utf8(line).unwrap());
        }

        out
    }

    #[tokio::test]
    async fn splits_records_across_chunk_boundaries() {
        // One JSON record deliberately straddles two chunks, which is what
        // tailscaled's flush-per-notification actually produces.
        let body: &[u8] = b"5\r\n{\"a\":\r\n8\r\n1}\n{\"b\":\r\n3\r\n2}\n\r\n0\r\n\r\n";

        assert_eq!(collect(body, true).await, [r#"{"a":1}"#, r#"{"b":2}"#]);
    }

    #[tokio::test]
    async fn handles_chunk_extensions_and_uppercase_hex() {
        let body: &[u8] = b"A;ext=1\r\n0123456789\r\n0\r\n\r\n";

        assert_eq!(collect(body, true).await, ["0123456789"]);
    }

    #[tokio::test]
    async fn reads_an_unchunked_body() {
        assert_eq!(collect(b"one\ntwo\n", false).await, ["one", "two"]);
    }

    #[tokio::test]
    async fn returns_a_trailing_line_without_a_newline() {
        assert_eq!(collect(b"only", false).await, ["only"]);
    }

    #[tokio::test]
    async fn rejects_a_non_200_response() {
        let head: &[u8] = b"HTTP/1.1 403 Forbidden\r\nContent-Type: text/plain\r\n\r\n";
        let error = read_response_head(&mut BufReader::new(head))
            .await
            .expect_err("403 should be an error");

        assert!(error.to_string().contains("403"), "{error}");
    }

    #[tokio::test]
    async fn detects_chunked_encoding_case_insensitively() {
        let head: &[u8] =
            b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nTRANSFER-ENCODING: Chunked\r\n\r\n";

        assert!(read_response_head(&mut BufReader::new(head)).await.unwrap());

        let head: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n";
        assert!(!read_response_head(&mut BufReader::new(head)).await.unwrap());
    }

    #[test]
    fn parses_prefs_out_of_a_notification() {
        // Trimmed from a real first message on tailscale 1.98.8.
        let notify: Notify = serde_json::from_str(
            r#"{"Version":"1.98.8","State":6,
                "Prefs":{"ControlURL":"https://controlplane.tailscale.com",
                         "CorpDNS":true,"WantRunning":true,"ExitNodeID":""}}"#,
        )
        .unwrap();

        assert!(notify.prefs.expect("prefs present").accept_dns);

        // Notifications without prefs are the common case and must still parse.
        let notify: Notify = serde_json::from_str(r#"{"Version":"1.98.8"}"#).unwrap();
        assert!(notify.prefs.is_none());
    }
}
