//! What a TDS session runs over: TCP, an SSH tunnel, or a Windows named pipe (`np:` servers and
//! LocalDB).

use crate::{DriverError, Result};
use std::io;
use std::pin::Pin;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};
use tokio::net::TcpStream;

pub(crate) enum Transport {
    Tcp(TcpStream),
    Ssh(crate::ssh::TunnelStream),
    #[cfg(windows)]
    Pipe(tokio::net::windows::named_pipe::NamedPipeClient),
}

macro_rules! each {
    ($self:expr, $s:ident => $e:expr) => {
        match $self.get_mut() {
            Transport::Tcp($s) => $e,
            Transport::Ssh($s) => $e,
            #[cfg(windows)]
            Transport::Pipe($s) => $e,
        }
    };
}

impl AsyncRead for Transport {
    fn poll_read(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        each!(self, s => Pin::new(s).poll_read(cx, buf))
    }
}

impl AsyncWrite for Transport {
    fn poll_write(self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        each!(self, s => Pin::new(s).poll_write(cx, buf))
    }
    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        each!(self, s => Pin::new(s).poll_flush(cx))
    }
    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        each!(self, s => Pin::new(s).poll_shutdown(cx))
    }
}

/// Open a pipe. Every instance of it can be taken for a moment while the server makes another, so
/// a busy pipe is tried again until the caller's connection timeout.
#[cfg(windows)]
pub(crate) async fn open_pipe(path: &str) -> Result<Transport> {
    const ERROR_PIPE_BUSY: i32 = 231;
    loop {
        match tokio::net::windows::named_pipe::ClientOptions::new().open(path) {
            Ok(p) => return Ok(Transport::Pipe(p)),
            Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY) => tokio::time::sleep(Duration::from_millis(50)).await,
            Err(e) => return Err(DriverError::Connect(format!("{path}: {e}"))),
        }
    }
}

#[cfg(not(windows))]
pub(crate) async fn open_pipe(_path: &str) -> Result<Transport> {
    Err(DriverError::Unsupported("named pipes and LocalDB are only available on Windows"))
}

/// The longest wait for a LocalDB instance. The first start of an automatic instance creates it,
/// which takes longer than a connection should.
const LOCALDB_START: Duration = Duration::from_secs(90);

/// The pipe of a LocalDB instance, started (and an automatic one created) if it has to be.
pub(crate) async fn start_localdb(instance: &str) -> Result<String> {
    let name = instance.to_string();
    let started = tokio::task::spawn_blocking(move || localdb::start(&name));
    match tokio::time::timeout(LOCALDB_START, started).await {
        Ok(Ok(r)) => r.map_err(|e| DriverError::Connect(format!("LocalDB instance {instance}: {e}"))),
        Ok(Err(e)) => Err(DriverError::Connect(format!("LocalDB instance {instance}: {e}"))),
        Err(_) => Err(DriverError::Timeout(LOCALDB_START.as_secs() as u32)),
    }
}

/// `np:\\.\pipe\LOCALDB#1A2B\tsql\query`, as the API writes it, without what comes before the path.
#[cfg_attr(not(windows), allow(dead_code))]
fn pipe_of(connection: &str) -> Option<&str> {
    connection.find(r"\\").map(|i| connection[i..].trim_end_matches(['\0', ';', ' ']))
}

#[cfg(windows)]
mod localdb {
    use libloading::{Library, Symbol};

    // msoledbsql.h
    type StartInstance = unsafe extern "C" fn(name: *const u16, flags: u32, connection: *mut u16, len: *mut u32) -> i32;
    type FormatMessage = unsafe extern "C" fn(hr: i32, flags: u32, language: u32, message: *mut u16, len: *mut u32) -> i32;

    /// The newest installed version's API library; it starts instances of older versions too.
    fn library_path() -> Option<String> {
        let versions = winreg::RegKey::predef(winreg::enums::HKEY_LOCAL_MACHINE).open_subkey(r"SOFTWARE\Microsoft\Microsoft SQL Server Local DB\Installed Versions").ok()?;
        let newest = versions.enum_keys().flatten().max_by_key(|v| v.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>())?;
        versions.open_subkey(newest).ok()?.get_value("InstanceAPIPath").ok()
    }

    pub fn start(instance: &str) -> Result<String, String> {
        let path = library_path().ok_or("SQL Server Express LocalDB isn't installed on this computer")?;
        let name: Vec<u16> = instance.encode_utf16().chain([0]).collect();
        // SAFETY: the library is the one LocalDB's installer registered, the signatures are the
        // documented ones, and each buffer is passed with its length in characters.
        unsafe {
            let lib = Library::new(&path).map_err(|e| format!("could not load {path}: {e}"))?;
            let start: Symbol<StartInstance> = lib.get(b"LocalDBStartInstance\0").map_err(|e| e.to_string())?;
            let mut buf = [0u16; 512];
            let mut len = buf.len() as u32;
            let hr = start(name.as_ptr(), 0, buf.as_mut_ptr(), &mut len);
            if hr < 0 {
                return Err(message(&lib, hr));
            }
            let text = text(&buf);
            super::pipe_of(&text).map(str::to_string).ok_or_else(|| format!("unexpected address {text:?}"))
        }
    }

    unsafe fn message(lib: &Library, hr: i32) -> String {
        let code = format!("error 0x{:08X}", hr as u32);
        let Ok(format) = lib.get::<FormatMessage>(b"LocalDBFormatMessage\0") else { return code };
        let mut buf = [0u16; 2048];
        let mut len = buf.len() as u32;
        if format(hr, 0, 0, buf.as_mut_ptr(), &mut len) < 0 {
            return code;
        }
        format!("{} ({code})", text(&buf).trim())
    }

    fn text(buf: &[u16]) -> String {
        String::from_utf16_lossy(&buf[..buf.iter().position(|c| *c == 0).unwrap_or(buf.len())])
    }
}

#[cfg(not(windows))]
mod localdb {
    pub fn start(_instance: &str) -> Result<String, String> {
        Err("LocalDB is only available on Windows".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pipe_in_a_localdb_address() {
        assert_eq!(pipe_of(r"np:\\.\pipe\LOCALDB#1A2B\tsql\query"), Some(r"\\.\pipe\LOCALDB#1A2B\tsql\query"));
        assert_eq!(pipe_of(r"server=np:\\.\pipe\LOCALDB#1A2B\tsql\query"), Some(r"\\.\pipe\LOCALDB#1A2B\tsql\query"));
        assert_eq!(pipe_of("nothing"), None);
    }
}
