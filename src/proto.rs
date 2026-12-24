//! Wire formats shared by the CLI, the per-sandbox daemon and the guest agent.
//!
//! Every connection is opened by the guest; the guest never listens on vsock,
//! so other local users cannot reach into a sandbox.

use anyhow::{bail, Result};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const MAX_MSG: usize = 4 << 20;

/// First message on each guest -> host vsock connection.
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum Hello {
    Control,
    Tcp { host: String, port: u16 },
    Session { id: u64 },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum ToGuest {
    Boot(BootConfig),
    Exec { id: u64, spec: ExecSpec },
    Dial { id: u64, port: u16 },
    Time { unix_ms: i64 },
    Shutdown,
}

#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "t", rename_all = "snake_case")]
pub enum FromGuest {
    Ready,
    Failed { error: String },
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct BootConfig {
    pub hostname: String,
    pub mounts: Vec<GuestMount>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct GuestMount {
    pub tag: String,
    pub target: String,
    pub read_only: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct ExecSpec {
    /// Empty means "the user's shell".
    pub argv: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<String>,
    pub user: Option<String>,
    pub tty: bool,
    pub rows: u16,
    pub cols: u16,
}

/// CLI -> daemon, over the control socket.
#[derive(Serialize, Deserialize, Debug)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Ctl {
    Exec { spec: ExecSpec },
    Stop,
    /// Answered with one `Stats`.
    Stats,
    /// Run without anyone waiting for it. Answered with a `Job`.
    Job { spec: ExecSpec },
    /// Answered with `()` when it has ended.
    StopJob { id: u64 },
}

/// A command that runs in the background; stored as `jobs/ID.json`.
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct Job {
    pub id: u64,
    pub command: Vec<String>,
    pub state: JobState,
    pub code: Option<i32>,
    pub started: String,
    pub ended: Option<String>,
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    Running,
    Exited,
    /// By you, or because the sandbox stopped.
    Stopped,
    /// It could not be started.
    Failed,
}

/// What a VM uses, measured on the host.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Stats {
    pub uptime_seconds: u64,
    /// Of all its CPUs together, over the last few seconds.
    pub cpu_percent: f64,
    /// What it was started with; its definition may have changed since.
    pub cpus: u32,
    pub memory_limit_bytes: u64,
    pub memory_bytes: u64,
    /// What the sandbox changed since the image.
    pub disk_bytes: u64,
    pub received_bytes: u64,
    pub sent_bytes: u64,
    /// Oldest first, one every `SAMPLE_SECS`.
    pub history: Vec<Sample>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Default)]
pub struct Sample {
    pub cpu_percent: f64,
    pub memory_bytes: u64,
    /// Received and sent.
    pub network_bytes_per_second: u64,
}

pub const SAMPLE_SECS: u64 = 5;

pub async fn send<T: Serialize>(w: &mut (impl AsyncWrite + Unpin), m: &T) -> Result<()> {
    let b = serde_json::to_vec(m)?;
    let mut out = Vec::with_capacity(b.len() + 4);
    out.extend((b.len() as u32).to_be_bytes());
    out.extend(b);
    w.write_all(&out).await?;
    w.flush().await?;
    Ok(())
}

pub async fn recv<T: DeserializeOwned>(r: &mut (impl AsyncRead + Unpin)) -> Result<T> {
    let n = r.read_u32().await? as usize;
    if n > MAX_MSG {
        bail!("message too large ({n} bytes)");
    }
    let mut b = vec![0; n];
    r.read_exact(&mut b).await?;
    Ok(serde_json::from_slice(&b)?)
}

/// Frames on an exec session: kind, big-endian length, payload.
pub mod frame {
    use super::*;
    /// Empty payload = EOF.
    pub const STDIN: u8 = 0;
    pub const STDOUT: u8 = 1;
    pub const STDERR: u8 = 2;
    /// i32 exit code.
    pub const EXIT: u8 = 3;
    /// u16 rows, u16 cols.
    pub const RESIZE: u8 = 4;
    /// Text: the command could not be started.
    pub const ERROR: u8 = 5;

    pub async fn write(w: &mut (impl AsyncWrite + Unpin), kind: u8, data: &[u8]) -> Result<()> {
        let mut out = Vec::with_capacity(data.len() + 5);
        out.push(kind);
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(data);
        w.write_all(&out).await?;
        w.flush().await?;
        Ok(())
    }

    pub async fn read(r: &mut (impl AsyncRead + Unpin)) -> Result<(u8, Vec<u8>)> {
        let kind = r.read_u8().await?;
        let n = r.read_u32().await? as usize;
        if n > MAX_MSG {
            bail!("frame too large ({n} bytes)");
        }
        let mut b = vec![0; n];
        r.read_exact(&mut b).await?;
        Ok((kind, b))
    }
}
