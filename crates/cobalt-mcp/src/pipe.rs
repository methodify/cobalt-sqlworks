//! The pipe between `cobalt mcp` and the app, open to this user's account only.
//!
//! Windows lets every account read a named pipe unless told otherwise, so the listener sets who may
//! open it. Any account can also create a pipe under any free name, so the client checks that the
//! process at the other end belongs to this user.
//!
//! On Linux and macOS it is a socket in a folder only the user can enter.

use std::io;
use std::path::Path;

pub use imp::{connect, Listener, ServerStream};

/// The pipe of the Cobalt whose data is in `data_dir`: a test copy with its own data has its own.
#[cfg(windows)]
pub fn address(data_dir: &Path) -> String {
    let dir = data_dir.to_string_lossy().to_lowercase().replace('/', "\\");
    let id = uuid::Uuid::new_v5(&uuid::Uuid::NAMESPACE_URL, dir.trim_end_matches('\\').as_bytes());
    format!(r"\\.\pipe\cobalt-sqlworks-agents-{}", id.simple())
}

#[cfg(unix)]
pub fn address(data_dir: &Path) -> String {
    data_dir.join("agents").join("socket").to_string_lossy().into_owned()
}

#[cfg(windows)]
mod imp {
    use super::io;
    use std::os::windows::io::AsRawHandle;
    use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};
    use windows_sys::Win32::Foundation::{CloseHandle, LocalFree, ERROR_PIPE_BUSY, HANDLE};
    use windows_sys::Win32::Security::Authorization::{ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1};
    use windows_sys::Win32::Security::{GetTokenInformation, TokenUser, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER};
    use windows_sys::Win32::System::Pipes::GetNamedPipeServerProcessId;
    use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION};

    pub type ServerStream = NamedPipeServer;

    /// Closes a handle this module opened.
    struct Owned(HANDLE);
    impl Drop for Owned {
        fn drop(&mut self) {
            unsafe { CloseHandle(self.0) };
        }
    }

    /// The account a process runs as, as `S-1-…`.
    fn account(process: HANDLE) -> io::Result<String> {
        unsafe {
            let mut token: HANDLE = std::ptr::null_mut();
            if OpenProcessToken(process, TOKEN_QUERY, &mut token) == 0 {
                return Err(io::Error::last_os_error());
            }
            let token = Owned(token);
            let mut len = 0u32;
            GetTokenInformation(token.0, TokenUser, std::ptr::null_mut(), 0, &mut len);
            // u64s, for the alignment TOKEN_USER needs
            let mut buf = vec![0u64; (len as usize).div_ceil(8).max(1)];
            if GetTokenInformation(token.0, TokenUser, buf.as_mut_ptr().cast(), len, &mut len) == 0 {
                return Err(io::Error::last_os_error());
            }
            let user = &*(buf.as_ptr() as *const TOKEN_USER);
            let mut text: *mut u16 = std::ptr::null_mut();
            if ConvertSidToStringSidW(user.User.Sid, &mut text) == 0 {
                return Err(io::Error::last_os_error());
            }
            let n = (0..).take_while(|i| *text.add(*i) != 0).count();
            let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
            LocalFree(text.cast());
            Ok(sid)
        }
    }

    fn my_account() -> io::Result<String> {
        account(unsafe { GetCurrentProcess() })
    }

    fn create(address: &str, first: bool) -> io::Result<NamedPipeServer> {
        // protected, so nothing is inherited: no one over the network, then everything for this user
        let sddl = format!("D:P(D;;GA;;;NU)(A;;GA;;;{})", my_account()?);
        let wide: Vec<u16> = sddl.encode_utf16().chain([0]).collect();
        unsafe {
            let mut sd = std::ptr::null_mut();
            if ConvertStringSecurityDescriptorToSecurityDescriptorW(wide.as_ptr(), SDDL_REVISION_1, &mut sd, std::ptr::null_mut()) == 0 {
                return Err(io::Error::last_os_error());
            }
            let mut attrs = SECURITY_ATTRIBUTES { nLength: std::mem::size_of::<SECURITY_ATTRIBUTES>() as u32, lpSecurityDescriptor: sd, bInheritHandle: 0 };
            let made = ServerOptions::new().first_pipe_instance(first).reject_remote_clients(true).create_with_security_attributes_raw(address, (&mut attrs as *mut SECURITY_ATTRIBUTES).cast());
            LocalFree(sd);
            made
        }
    }

    pub struct Listener {
        address: String,
        next: NamedPipeServer,
    }

    impl Listener {
        /// Fails when the pipe exists: another Cobalt has it, or something else took the name.
        pub fn bind(address: &str) -> io::Result<Self> {
            Ok(Self { address: address.into(), next: create(address, true)? })
        }

        /// The next connection. Safe to drop while it waits.
        pub async fn accept(&mut self) -> io::Result<ServerStream> {
            self.next.connect().await?;
            // the one after exists before this one is handed out, so the name is never free
            let next = create(&self.address, false)?;
            Ok(std::mem::replace(&mut self.next, next))
        }
    }

    /// Connect to the running Cobalt. `NotFound` = none is listening.
    pub async fn connect(address: &str) -> io::Result<NamedPipeClient> {
        let mut tries = 0;
        let pipe = loop {
            match ClientOptions::new().open(address) {
                Ok(p) => break p,
                // every instance is taken for the moment
                Err(e) if e.raw_os_error() == Some(ERROR_PIPE_BUSY as i32) && tries < 40 => {
                    tries += 1;
                    tokio::time::sleep(std::time::Duration::from_millis(50)).await;
                }
                Err(e) => return Err(e),
            }
        };
        let owner = unsafe {
            let mut pid = 0u32;
            if GetNamedPipeServerProcessId(pipe.as_raw_handle(), &mut pid) == 0 {
                return Err(io::Error::last_os_error());
            }
            let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if process.is_null() {
                return Err(io::Error::last_os_error());
            }
            account(Owned(process).0)?
        };
        if owner != my_account()? {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "another account's program answers on Cobalt's pipe"));
        }
        Ok(pipe)
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use windows_sys::Win32::Security::Authorization::{ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SE_KERNEL_OBJECT};
        use windows_sys::Win32::Security::DACL_SECURITY_INFORMATION;

        #[tokio::test]
        async fn only_this_account_is_on_the_list() {
            let address = super::super::address(&std::env::temp_dir().join(uuid::Uuid::new_v4().to_string()));
            let l = Listener::bind(&address).unwrap();
            let sddl = unsafe {
                let (mut sd, mut text, mut len) = (std::ptr::null_mut(), std::ptr::null_mut(), 0u32);
                assert_eq!(GetSecurityInfo(l.next.as_raw_handle(), SE_KERNEL_OBJECT, DACL_SECURITY_INFORMATION, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut(), &mut sd), 0);
                assert_ne!(ConvertSecurityDescriptorToStringSecurityDescriptorW(sd, SDDL_REVISION_1, DACL_SECURITY_INFORMATION, &mut text, &mut len), 0);
                let n = (0..).take_while(|i| *text.add(*i) != 0).count();
                String::from_utf16_lossy(std::slice::from_raw_parts(text, n))
            };
            let me = my_account().unwrap();
            assert!(sddl.starts_with("D:P(D;;"), "{sddl}");
            assert_eq!(sddl.matches("(A;").count(), 1, "{sddl}");
            assert!(sddl.contains(&format!(";;;{me})")), "{sddl}");
        }
    }
}

#[cfg(unix)]
mod imp {
    use super::io;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
    use std::path::{Path, PathBuf};
    use tokio::net::{UnixListener, UnixStream};

    pub type ServerStream = UnixStream;

    fn me() -> u32 {
        unsafe { libc::getuid() }
    }

    pub struct Listener {
        path: PathBuf,
        inner: UnixListener,
    }

    impl Listener {
        /// Fails when another Cobalt listens there.
        pub fn bind(address: &str) -> io::Result<Self> {
            let path = PathBuf::from(address);
            let dir = path.parent().unwrap_or(Path::new("."));
            std::fs::DirBuilder::new().recursive(true).mode(0o700).create(dir)?;
            if std::fs::metadata(dir)?.uid() != me() {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "the folder for the agents' socket belongs to someone else"));
            }
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
            if std::os::unix::net::UnixStream::connect(&path).is_ok() {
                return Err(io::ErrorKind::AddrInUse.into());
            }
            // left behind by a Cobalt that didn't close
            let _ = std::fs::remove_file(&path);
            let inner = UnixListener::bind(&path)?;
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
            Ok(Self { path, inner })
        }

        /// The next connection. Safe to drop while it waits.
        pub async fn accept(&mut self) -> io::Result<ServerStream> {
            loop {
                let (s, _) = self.inner.accept().await?;
                // no answer when the other end has gone already
                if s.peer_cred().is_ok_and(|c| c.uid() == me()) {
                    return Ok(s);
                }
            }
        }
    }

    impl Drop for Listener {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.path);
        }
    }

    /// Connect to the running Cobalt. `NotFound` = none is listening.
    pub async fn connect(address: &str) -> io::Result<UnixStream> {
        let s = UnixStream::connect(address).await?;
        if s.peer_cred()?.uid() != me() {
            return Err(io::Error::new(io::ErrorKind::PermissionDenied, "another account's program answers on Cobalt's socket"));
        }
        Ok(s)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wire::{self, Hello, Reply};
    use tokio::io::BufReader;

    #[tokio::test]
    async fn a_line_each_way_and_one_listener_per_name() {
        let dir = tempfile::tempdir().unwrap();
        let address = address(dir.path());
        assert!(connect(&address).await.is_err(), "nothing listens yet");
        let mut l = Listener::bind(&address).unwrap();
        assert!(Listener::bind(&address).is_err(), "the name is taken");
        let server = tokio::spawn(async move {
            let mut answered = 0;
            while answered < 3 {
                let mut s = BufReader::new(l.accept().await.unwrap());
                // on Unix, the second `bind` above looked whether anyone listens, and said nothing
                let Some(h) = wire::read::<Hello, _>(&mut s).await.unwrap() else { continue };
                answered += 1;
                wire::write(s.get_mut(), &Reply { ok: true, text: h.agent }).await.unwrap();
                // the client reads before the pipe goes away
                assert_eq!(wire::read::<Hello, _>(&mut s).await.ok().flatten(), None);
            }
        });
        for name in ["one", "two", "three\nlines"] {
            let mut c = BufReader::new(connect(&address).await.unwrap());
            wire::write(c.get_mut(), &Hello { protocol: wire::PROTOCOL, session: uuid::Uuid::new_v4(), agent: name.into(), call: None }).await.unwrap();
            let r: Reply = wire::read(&mut c).await.unwrap().unwrap();
            assert_eq!(r.text, name);
        }
        server.await.unwrap();
    }
}
