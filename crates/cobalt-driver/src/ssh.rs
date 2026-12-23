//! SSH tunnels: one SSH session per database connection, and `direct-tcpip` channels in it used as
//! the database's socket. No local port is opened, so no other program can use the tunnel.
//!
//! A server's host key is checked before anything is sent to it. The caller learns the key with
//! [`host_key`], asks the user, and pins it in [`SshOptions::host_key`]; `open` refuses any other.

use crate::{DriverError, Result};
use cobalt_core::{SshAuth, SshOptions};
use parking_lot::Mutex;
use russh::client::{self, AuthResult, DisconnectReason, Handle, KeyboardInteractiveAuthResponse};
use russh::keys::{agent::client::AgentClient, HashAlg, PrivateKeyWithHashAlg, PublicKey, PublicKeyOrCertificate};
use russh::{ChannelOpenFailure, ChannelStream, MethodKind};
use std::future::Future;
use std::io;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite, ReadBuf};

/// A silent server is given up after this many unanswered keepalives, this far apart.
const KEEPALIVE: Duration = Duration::from_secs(15);
const KEEPALIVE_MAX: usize = 3;
/// How long the end of a channel waits for the end of its session: the two arrive separately, and
/// only the second tells a dropped tunnel from a database that closed its connection.
const END_GRACE: Duration = Duration::from_millis(300);

/// An SSH server's host key, as seen before it is trusted.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HostKey {
    /// `ssh-ed25519`, `ssh-rsa`, …
    pub algorithm: String,
    /// `SHA256:…`, as `ssh-keygen -l` prints it.
    pub fingerprint: String,
    /// The user's own `known_hosts` file lists this key for this server.
    pub known: bool,
}

impl HostKey {
    pub fn pin(&self) -> String {
        SshOptions::pin(&self.algorithm, &self.fingerprint)
    }
}

fn pin_of(key: &PublicKey) -> String {
    SshOptions::pin(key.algorithm().as_str(), &key.fingerprint(HashAlg::Sha256).to_string())
}

#[derive(Default)]
struct Shared {
    /// The key the server presented.
    seen: Mutex<Option<PublicKey>>,
    /// Why the session ended.
    ended: Mutex<Option<String>>,
}

struct Client {
    /// The only key to accept; `None` accepts none (the key is only being looked at).
    pinned: Option<String>,
    shared: Arc<Shared>,
}

impl client::Handler for Client {
    type Error = russh::Error;

    async fn check_server_key(&mut self, key: &PublicKeyOrCertificate) -> std::result::Result<bool, Self::Error> {
        let key = key.public_key();
        let ok = self.pinned.as_deref() == Some(pin_of(&key).as_str());
        *self.shared.seen.lock() = Some(key);
        Ok(ok)
    }

    async fn disconnected(&mut self, reason: DisconnectReason<Self::Error>) -> std::result::Result<(), Self::Error> {
        let (why, out) = match reason {
            DisconnectReason::ReceivedDisconnect(info) if info.message.is_empty() => ("the server ended the session".to_string(), Ok(())),
            DisconnectReason::ReceivedDisconnect(info) => (format!("the server said: {}", info.message), Ok(())),
            DisconnectReason::Error(e) => (describe(&e), Err(e)),
        };
        self.shared.ended.lock().get_or_insert(why);
        out
    }
}

fn describe(e: &russh::Error) -> String {
    match e {
        russh::Error::KeepaliveTimeout => "the server stopped answering".into(),
        russh::Error::HUP | russh::Error::Disconnect | russh::Error::SendError | russh::Error::RecvError => "the server closed the connection".into(),
        russh::Error::IO(e) if e.kind() == io::ErrorKind::UnexpectedEof => "the server closed the connection".into(),
        e => e.to_string(),
    }
}

/// Connect up to the host key check. `pinned` decides which key passes it.
async fn session(ssh: &SshOptions, pinned: Option<String>) -> (Arc<Shared>, std::result::Result<Handle<Client>, russh::Error>) {
    let shared = Arc::new(Shared::default());
    let mut config = client::Config::default();
    config.keepalive_interval = Some(KEEPALIVE);
    config.keepalive_max = KEEPALIVE_MAX;
    config.nodelay = true;
    if let Some(algorithm) = pinned.as_deref().and_then(|p| p.split(' ').next()) {
        // a server has a key per algorithm: ask for the one that was trusted
        let mut keys = config.preferred.key.to_vec();
        keys.sort_by_key(|k| !same_family(k.as_str(), algorithm));
        config.preferred.key = keys.into();
    }
    let handler = Client { pinned, shared: Arc::clone(&shared) };
    let r = client::connect(Arc::new(config), (ssh.host.as_str(), ssh.port), handler).await;
    (shared, r)
}

/// RSA keys (`ssh-rsa`) sign as `rsa-sha2-512` and `rsa-sha2-256`.
fn same_family(offered: &str, key: &str) -> bool {
    offered == key || (key == "ssh-rsa" && offered.starts_with("rsa-"))
}

fn unreachable(ssh: &SshOptions, e: &russh::Error) -> DriverError {
    DriverError::Tunnel(format!("could not reach {}: {}", ssh.address(), describe(e)))
}

/// Ask the server for its host key and hang up. Nothing about the user is sent.
///
/// `Err` when the user's `known_hosts` has another key for this server.
pub async fn host_key(ssh: &SshOptions, timeout: Duration) -> Result<HostKey> {
    host_key_against(ssh, timeout, None).await
}

async fn host_key_against(ssh: &SshOptions, timeout: Duration, known_hosts: Option<&std::path::Path>) -> Result<HostKey> {
    use russh::keys::{check_known_hosts, check_known_hosts_path, Error};
    let (shared, r) = tokio::time::timeout(timeout, session(ssh, None)).await.map_err(|_| DriverError::Tunnel(format!("{} did not answer within {} s", ssh.address(), timeout.as_secs())))?;
    let Some(key) = shared.seen.lock().take() else {
        return Err(match r {
            Err(e) => unreachable(ssh, &e),
            Ok(_) => DriverError::Tunnel(format!("{} presented no host key", ssh.address())),
        });
    };
    let known = match known_hosts {
        Some(p) => check_known_hosts_path(&ssh.host, ssh.port, &key, p),
        None => check_known_hosts(&ssh.host, ssh.port, &key),
    };
    let fingerprint = key.fingerprint(HashAlg::Sha256).to_string();
    let known = match known {
        Ok(k) => k,
        Err(Error::KeyChanged { line }) => {
            return Err(DriverError::Tunnel(format!("the host key of {} is not the one on line {line} of your known_hosts file. Another server may be answering in its place. It presented {fingerprint}.", ssh.address())))
        }
        Err(e) => {
            tracing::info!("could not read known_hosts: {e}");
            false
        }
    };
    Ok(HostKey { algorithm: key.algorithm().as_str().to_string(), fingerprint, known })
}

/// An SSH session, signed in. It ends when the last stream and reference to it are gone.
pub struct Tunnel {
    handle: Handle<Client>,
    address: String,
    shared: Arc<Shared>,
}

impl Tunnel {
    pub async fn open(ssh: &SshOptions) -> Result<Arc<Self>> {
        let Some(pinned) = &ssh.host_key else {
            return Err(DriverError::Tunnel(format!("the host key of {} isn't trusted yet", ssh.address())));
        };
        let (shared, r) = session(ssh, Some(pinned.clone())).await;
        let mut handle = match r {
            Ok(h) => h,
            Err(e) => {
                return Err(match shared.seen.lock().as_ref().map(pin_of) {
                    Some(seen) if seen != *pinned => DriverError::Tunnel(format!("the host key of {} changed. Another server may be answering in its place. Trusted: {pinned}. Presented: {seen}.", ssh.address())),
                    _ => unreachable(ssh, &e),
                });
            }
        };
        sign_in(&mut handle, ssh).await?;
        tracing::debug!("SSH session with {} open", ssh.address());
        Ok(Arc::new(Self { handle, address: ssh.address(), shared }))
    }

    /// A connection from the SSH server to `host:port`.
    pub async fn stream(self: &Arc<Self>, host: &str, port: u16) -> Result<TunnelStream> {
        // the originator is this computer, which has no address the server would know
        let channel = self.handle.channel_open_direct_tcpip(host, port as u32, "127.0.0.1", 0).await.map_err(|e| {
            DriverError::Tunnel(match e {
                russh::Error::ChannelOpenFailure(ChannelOpenFailure::ConnectFailed) => format!("{} could not connect to {host}:{port}", self.address),
                russh::Error::ChannelOpenFailure(ChannelOpenFailure::AdministrativelyProhibited) => format!("{} does not allow a tunnel to {host}:{port}", self.address),
                e => self.dropped().unwrap_or_else(|| format!("{} refused a tunnel to {host}:{port}: {e}", self.address)),
            })
        })?;
        Ok(TunnelStream { inner: channel.into_stream(), tunnel: Arc::clone(self), ending: None })
    }

    /// Why the tunnel is gone; `None` while it is up.
    pub fn dropped(&self) -> Option<String> {
        let why = self.shared.ended.lock().clone();
        match why {
            Some(why) => Some(format!("the SSH tunnel through {} dropped: {why}", self.address)),
            None if self.handle.is_closed() => Some(format!("the SSH tunnel through {} dropped", self.address)),
            None => None,
        }
    }

    /// `e`, or the dropped tunnel that caused it.
    pub(crate) fn explain(&self, e: DriverError) -> DriverError {
        match self.dropped() {
            Some(why) => DriverError::Connect(why),
            None => e,
        }
    }
}

async fn sign_in(handle: &mut Handle<Client>, ssh: &SshOptions) -> Result<()> {
    let at = ssh.address();
    let user = ssh.user.as_str();
    let failed = |e: russh::Error| DriverError::Tunnel(format!("signing in to {at} failed: {}", describe(&e)));
    let secret = ssh.typed.as_ref().map(|s| s.expose()).filter(|s| !s.is_empty());
    let (what, result) = match &ssh.auth {
        SshAuth::Password => {
            let password = secret.ok_or_else(|| DriverError::Tunnel(format!("no password is saved for {user} on {at}")))?;
            let mut r = handle.authenticate_password(user, password).await.map_err(failed)?;
            // many servers ask for the password as a prompt instead
            if matches!(&r, AuthResult::Failure { remaining_methods, .. } if remaining_methods.contains(&MethodKind::KeyboardInteractive)) {
                r = prompted(handle, user, password).await.map_err(failed)?;
            }
            ("the password", r)
        }
        SshAuth::Key { path } => {
            let key = load_key(path, secret).await?;
            let hash = rsa_hash(handle, key.algorithm().is_rsa()).await.map_err(failed)?;
            ("the key", handle.authenticate_publickey(user, PrivateKeyWithHashAlg::new(Arc::new(key), hash)).await.map_err(failed)?)
        }
        SshAuth::Agent => ("the SSH agent's keys", with_agent(handle, ssh).await?),
    };
    match result {
        AuthResult::Success => Ok(()),
        AuthResult::Failure { remaining_methods, partial_success } => {
            let methods = remaining_methods.iter().map(<&'static str>::from).collect::<Vec<_>>().join(", ");
            Err(DriverError::Tunnel(if partial_success {
                format!("{at} accepted {what} for {user} and asks for a second step ({methods}), which Cobalt does not support")
            } else {
                format!("{at} did not accept {what} for {user} (it takes: {methods})")
            }))
        }
    }
}

/// Answer the server's prompts with the password: once, so a wrong one isn't sent again and again.
async fn prompted(handle: &mut Handle<Client>, user: &str, password: &str) -> std::result::Result<AuthResult, russh::Error> {
    let mut r = handle.authenticate_keyboard_interactive_start(user, None::<String>).await?;
    let mut answered = false;
    loop {
        match r {
            KeyboardInteractiveAuthResponse::Success => return Ok(AuthResult::Success),
            KeyboardInteractiveAuthResponse::Failure { remaining_methods, partial_success } => return Ok(AuthResult::Failure { remaining_methods, partial_success }),
            KeyboardInteractiveAuthResponse::InfoRequest { prompts, .. } => {
                // a prompt that shows what is typed, or a second one, wants something else
                if !prompts.is_empty() && (answered || prompts.len() > 1 || prompts[0].echo) {
                    return Ok(AuthResult::Failure { remaining_methods: (&[MethodKind::KeyboardInteractive][..]).into(), partial_success: answered });
                }
                answered |= !prompts.is_empty();
                r = handle.authenticate_keyboard_interactive_respond(prompts.iter().map(|_| password.to_string()).collect()).await?;
            }
        }
    }
}

async fn rsa_hash(handle: &Handle<Client>, rsa: bool) -> std::result::Result<Option<HashAlg>, russh::Error> {
    if !rsa {
        return Ok(None);
    }
    // a server that doesn't say takes SHA-256 at least (OpenSSH 7.2 and later)
    Ok(handle.best_supported_rsa_hash().await?.unwrap_or(Some(HashAlg::Sha256)))
}

/// `~` is the user's home folder.
fn expand(path: &str) -> std::path::PathBuf {
    let path = path.trim();
    match path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\")) {
        Some(rest) => std::env::home_dir().unwrap_or_default().join(rest),
        None => path.into(),
    }
}

async fn load_key(path: &str, passphrase: Option<&str>) -> Result<russh::keys::PrivateKey> {
    use russh::keys::Error;
    let file = expand(path);
    let shown = file.display().to_string();
    let pass = passphrase.map(str::to_string);
    // deriving the key from a passphrase is slow on purpose
    let loaded = tokio::task::spawn_blocking(move || {
        let text = std::fs::read_to_string(&file)?;
        if text.trim_start().starts_with("ssh-") || text.trim_start().starts_with("ecdsa-") {
            return Ok(None);
        }
        russh::keys::decode_secret_key(&text, pass.as_deref()).map(Some)
    })
    .await
    .map_err(|e| DriverError::Tunnel(format!("could not read the key {shown}: {e}")))?;
    match loaded {
        Ok(Some(key)) => Ok(key),
        Ok(None) => Err(DriverError::Tunnel(format!("{shown} is a public key; choose the private key (the file without .pub)"))),
        Err(Error::KeyIsEncrypted) => Err(DriverError::Tunnel(format!("the key {shown} needs its passphrase"))),
        Err(Error::IO(e)) => Err(DriverError::Tunnel(format!("could not read the key {shown}: {e}"))),
        Err(_) if passphrase.is_some() => Err(DriverError::Tunnel(format!("could not read the key {shown}: the passphrase may be wrong"))),
        Err(e) => Err(DriverError::Tunnel(format!("could not read the key {shown}: {e}"))),
    }
}

type Agent = AgentClient<Box<dyn russh::keys::agent::client::AgentStream + Send + Unpin>>;

/// The agent `SSH_AUTH_SOCK` names; on Windows, else the OpenSSH agent service, else Pageant.
async fn agent() -> std::result::Result<Agent, String> {
    #[cfg(unix)]
    {
        AgentClient::connect_env().await.map(|a| a.dynamic()).map_err(|e| e.to_string())
    }
    #[cfg(windows)]
    {
        let pipe = std::env::var("SSH_AUTH_SOCK").ok().filter(|p| p.starts_with(r"\\")).unwrap_or_else(|| r"\\.\pipe\openssh-ssh-agent".into());
        match AgentClient::connect_named_pipe(&pipe).await {
            Ok(a) => Ok(a.dynamic()),
            Err(e) => match AgentClient::connect_pageant().await {
                Ok(a) => Ok(a.dynamic()),
                Err(_) => Err(format!("neither the OpenSSH agent ({pipe}: {e}) nor Pageant is running")),
            },
        }
    }
}

async fn with_agent(handle: &mut Handle<Client>, ssh: &SshOptions) -> Result<AuthResult> {
    let at = ssh.address();
    let mut agent = agent().await.map_err(|e| DriverError::Tunnel(format!("could not reach the SSH agent: {e}")))?;
    let keys = agent.request_identities().await.map_err(|e| DriverError::Tunnel(format!("the SSH agent did not list its keys: {e}")))?;
    let mut last = None;
    for key in keys {
        let key = key.public_key().into_owned();
        let hash = rsa_hash(handle, key.algorithm().is_rsa()).await.map_err(|e| DriverError::Tunnel(format!("signing in to {at} failed: {}", describe(&e))))?;
        match handle.authenticate_publickey_with(ssh.user.as_str(), key, hash, &mut agent).await {
            Ok(r @ (AuthResult::Success | AuthResult::Failure { partial_success: true, .. })) => return Ok(r),
            Ok(r) => last = Some(r),
            // servers hang up after a few keys that don't fit
            Err(_) if handle.is_closed() => return Err(DriverError::Tunnel(format!("{at} hung up before the SSH agent had offered all its keys; use a key file instead"))),
            Err(e) => tracing::info!("the SSH agent did not sign: {e}"),
        }
    }
    last.ok_or_else(|| DriverError::Tunnel("the SSH agent holds no key that it can use; add one with ssh-add".into()))
}

/// A connection made by the SSH server, as a socket. When the tunnel drops, reading fails with the
/// reason instead of ending quietly.
pub struct TunnelStream {
    inner: ChannelStream<client::Msg>,
    tunnel: Arc<Tunnel>,
    /// The channel ended; waiting to learn whether its session did too.
    ending: Option<Pin<Box<dyn Future<Output = ()> + Send>>>,
}

impl TunnelStream {
    fn dropped(&self) -> Option<io::Error> {
        self.tunnel.dropped().map(|why| io::Error::new(io::ErrorKind::ConnectionAborted, why))
    }
}

impl AsyncRead for TunnelStream {
    fn poll_read(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &mut ReadBuf<'_>) -> Poll<io::Result<()>> {
        if self.ending.is_none() {
            let before = buf.filled().len();
            match std::task::ready!(Pin::new(&mut self.inner).poll_read(cx, buf)) {
                Ok(()) if buf.filled().len() > before || buf.remaining() == 0 => return Poll::Ready(Ok(())),
                Err(e) => return Poll::Ready(Err(self.dropped().unwrap_or(e))),
                Ok(()) => {
                    let tunnel = Arc::clone(&self.tunnel);
                    self.ending = Some(Box::pin(async move {
                        let until = tokio::time::Instant::now() + END_GRACE;
                        while tunnel.dropped().is_none() && tokio::time::Instant::now() < until {
                            tokio::time::sleep(Duration::from_millis(10)).await;
                        }
                    }));
                }
            }
        }
        if let Some(wait) = &mut self.ending {
            std::task::ready!(wait.as_mut().poll(cx));
            self.ending = None;
        }
        Poll::Ready(self.dropped().map_or(Ok(()), Err))
    }
}

impl AsyncWrite for TunnelStream {
    fn poll_write(mut self: Pin<&mut Self>, cx: &mut Context<'_>, buf: &[u8]) -> Poll<io::Result<usize>> {
        let r = std::task::ready!(Pin::new(&mut self.inner).poll_write(cx, buf));
        Poll::Ready(r.map_err(|e| self.dropped().unwrap_or(e)))
    }
    fn poll_flush(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        let r = std::task::ready!(Pin::new(&mut self.inner).poll_flush(cx));
        Poll::Ready(r.map_err(|e| self.dropped().unwrap_or(e)))
    }
    fn poll_shutdown(mut self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.inner).poll_shutdown(cx)
    }
}

/// What to do about a tunnel error (`text` in lower case).
pub(crate) fn hint(text: &str) -> Option<&'static str> {
    if text.contains("dropped") {
        return Some("The connection to the SSH server ended, and the database session with it. Run the query again to reconnect. An open transaction was rolled back.");
    }
    if text.contains("host key of") && (text.contains("changed") || text.contains("known_hosts")) {
        return Some("Ask whoever runs the server whether its key was replaced. If it was, forget the old key in the connection's SSH settings (or remove it from known_hosts), and connect again.");
    }
    if text.contains("isn't trusted yet") {
        return Some("Connect again to see the key and decide whether to trust it.");
    }
    if text.contains("could not connect to") {
        return Some("The SSH server looks up the database's name and port, not this computer. For a database on the SSH server itself, use localhost.");
    }
    if text.contains("does not allow a tunnel") {
        return Some("The SSH server's settings turn forwarding off (AllowTcpForwarding, PermitOpen).");
    }
    if text.contains("could not reach the ssh agent") {
        return Some("Start the agent, or use a key file.");
    }
    if text.contains("could not reach") && text.contains("closed the connection") {
        return Some("Something answered and hung up. SSH servers do that for a while after failed sign-ins; wait a minute and try again. Also check that the port is an SSH server's.");
    }
    if text.contains("could not reach") || text.contains("did not answer") {
        return Some("Check the SSH server's name and port, and that this computer can reach it (VPN, firewall).");
    }
    if text.contains("did not accept") {
        return Some("Check the SSH user name, and that the key or password belongs to it. These are the SSH server's, not the database's.");
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hints_speak_of_the_ssh_server() {
        let hint = |e: DriverError| e.hint().unwrap_or_default();
        assert!(hint(DriverError::Tunnel("could not reach bastion:22: connection refused".into())).contains("SSH server's name"));
        assert!(hint(DriverError::Disconnected("the SSH tunnel through bastion:22 dropped: x".into())).contains("reconnect"));
        assert!(hint(DriverError::Tunnel("the host key of b:22 changed. …".into())).contains("replaced"));
        assert!(hint(DriverError::Tunnel("could not reach the SSH agent: …".into())).contains("agent"));
    }

    #[test]
    fn an_rsa_pin_asks_for_an_rsa_signature() {
        assert!(same_family("rsa-sha2-512", "ssh-rsa"));
        assert!(same_family("ssh-ed25519", "ssh-ed25519"));
        assert!(!same_family("ssh-ed25519", "ssh-rsa"));
    }

    /// Needs `scripts/test-sshd.sh`.
    #[tokio::test]
    async fn known_hosts_vouches_for_a_key() {
        if !std::env::var("COBALT_TEST_SSH").is_ok_and(|v| v == "1") {
            return eprintln!("skipped (set COBALT_TEST_SSH=1)");
        }
        let ssh = SshOptions { host: "localhost".into(), port: 2262, ..Default::default() };
        let file = std::env::temp_dir().join(format!("cobalt-known-hosts-{}", std::process::id()));
        let ask = || host_key_against(&ssh, Duration::from_secs(10), Some(&file));
        assert!(!ask().await.expect("no file yet").known);
        let (shared, _) = session(&ssh, None).await;
        let key = shared.seen.lock().take().expect("a key");
        russh::keys::known_hosts::learn_known_hosts_path(&ssh.host, ssh.port, &key, &file).unwrap();
        assert!(ask().await.expect("listed").known);
        let other = PublicKey::from_openssh("ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIJdD7y3aLq454yWBdwLWbieU1ebz9/cu7/QEXn9OIeZJ").unwrap();
        std::fs::remove_file(&file).unwrap();
        russh::keys::known_hosts::learn_known_hosts_path(&ssh.host, ssh.port, &other, &file).unwrap();
        let e = ask().await.expect_err("another key").to_string();
        std::fs::remove_file(&file).unwrap();
        assert!(e.contains("known_hosts"), "{e}");
    }

    #[tokio::test]
    async fn an_untrusted_server_is_not_contacted() {
        let ssh = SshOptions { host: "nowhere.invalid".into(), ..Default::default() };
        let e = Tunnel::open(&ssh).await.err().expect("refused");
        assert!(e.to_string().contains("isn't trusted yet"), "{e}");
    }
}
