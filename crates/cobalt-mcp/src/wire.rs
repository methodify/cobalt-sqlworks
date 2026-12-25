//! What `cobalt mcp` and the app say to each other: one JSON document per line.
//!
//! Every tool call is its own connection: a [`Hello`] with the call, then one [`Reply`]. Closing it
//! early cancels the call. One more connection without a call stays open for as long as the agent
//! runs, so that the app can show that it is there.

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWrite, AsyncWriteExt, BufReader};

/// Changes when either side would misunderstand the other.
pub const PROTOCOL: u32 = 1;

/// No line is longer than this.
const MAX_LINE: u64 = 8 * 1024 * 1024;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hello {
    pub protocol: u32,
    /// One per `cobalt mcp` process.
    pub session: uuid::Uuid,
    /// What the agent calls itself. It isn't proof of anything.
    pub agent: String,
    /// The tool call; `None` on the connection that stays open.
    #[serde(default)]
    pub call: Option<Call>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Call {
    pub tool: String,
    #[serde(default)]
    pub args: serde_json::Map<String, serde_json::Value>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reply {
    pub ok: bool,
    pub text: String,
}

/// Read one line as `T`. `None` at the end of the stream.
pub async fn read<T: serde::de::DeserializeOwned, R: tokio::io::AsyncRead + Unpin>(r: &mut BufReader<R>) -> std::io::Result<Option<T>> {
    let mut line = Vec::new();
    r.take(MAX_LINE).read_until(b'\n', &mut line).await?;
    if line.is_empty() {
        return Ok(None);
    }
    if line.last() != Some(&b'\n') {
        return Err(std::io::ErrorKind::UnexpectedEof.into());
    }
    serde_json::from_slice(&line).map(Some).map_err(std::io::Error::other)
}

pub async fn write<T: Serialize, W: AsyncWrite + Unpin>(w: &mut W, v: &T) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(v).map_err(std::io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await
}
