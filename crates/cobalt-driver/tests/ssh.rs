//! SQL Server and PostgreSQL through an SSH tunnel.
//!
//! Gated on `COBALT_TEST_SSH=1`; needs the server `scripts/test-sshd.sh` starts and the two test
//! databases of `mssql.rs` and `postgres.rs`. The tests don't share state, so they run at once.

use cobalt_core::*;
use cobalt_driver::mssql::MssqlDriver;
use cobalt_driver::postgres::PostgresDriver;
use cobalt_driver::{ssh, Connection, Driver, DriverError, StreamItem};
use futures_util::StreamExt;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

const DATABASES: &str = "host.docker.internal";
const PASSWORD: &str = "Cobalt!Dev2026pw";

macro_rules! require_server {
    () => {
        if !std::env::var("COBALT_TEST_SSH").is_ok_and(|v| v == "1") {
            eprintln!("skipped (set COBALT_TEST_SSH=1 after scripts/test-sshd.sh)");
            return;
        }
    };
}

fn key(name: &str) -> SshAuth {
    SshAuth::Key { path: format!("{}/../../target/sshd/{name}", env!("CARGO_MANIFEST_DIR")) }
}

async fn trusted(auth: SshAuth, secret: Option<&str>) -> SshOptions {
    let mut s = SshOptions { host: "127.0.0.1".into(), port: 2262, user: "cobalt".into(), auth, typed: secret.map(Secret::new), ..Default::default() };
    s.host_key = Some(ssh::host_key(&s, Duration::from_secs(10)).await.expect("host key").pin());
    s
}

fn mssql(ssh: &SshOptions) -> ConnectionProfile {
    let mut p = ConnectionProfile::new(format!("{DATABASES},1433"), AuthMethod::SqlLogin { user: "sa".into(), password: None });
    p.database = Some("cobalt_test".into());
    p.options.trust_server_certificate = true;
    p.options.connect_timeout_secs = 15;
    p.options.ssh = Some(ssh.clone());
    p
}

fn postgres(ssh: &SshOptions) -> ConnectionProfile {
    let mut p = ConnectionProfile::postgres(format!("{DATABASES}:5433"), Some("cobalt_test".into()), "postgres");
    p.options.trust_server_certificate = true;
    p.options.encrypt = Encrypt::Optional;
    p.options.connect_timeout_secs = 15;
    p.options.ssh = Some(ssh.clone());
    p
}

fn login(p: &ConnectionProfile) -> ResolvedCredentials {
    ResolvedCredentials::SqlLogin { user: p.auth.user_name().unwrap().into(), password: Secret::new(PASSWORD) }
}

async fn try_connect(p: &ConnectionProfile) -> Result<Box<dyn Connection>, DriverError> {
    match p.engine {
        EngineFamily::Postgres => PostgresDriver.connect(p, &login(p), ConnectionRole::Query).await,
        _ => MssqlDriver::new().connect(p, &login(p), ConnectionRole::Query).await,
    }
}

async fn connect(p: &ConnectionProfile) -> Box<dyn Connection> {
    try_connect(p).await.unwrap_or_else(|e| panic!("{:?}: {e}", p.engine))
}

async fn refused(p: &ConnectionProfile) -> DriverError {
    try_connect(p).await.err().expect("a refusal")
}

/// Rows and the first error of a script.
async fn run(c: &mut dyn Connection, sql: &str) -> (u64, Option<String>) {
    let mut stream = match c.execute(sql, &ExecOptions::default()).await {
        Ok(s) => s,
        Err(e) => return (0, Some(e.to_string())),
    };
    let (mut rows, mut error) = (0, None);
    while let Some(item) = stream.next().await {
        match item {
            StreamItem::Rows(b) => rows += b.num_rows() as u64,
            StreamItem::Done { error: Some(e), .. } => error = Some(e.message),
            _ => {}
        }
    }
    (rows, error)
}

/// The SSH server behind a port that can be cut off, as a network can.
struct Link {
    port: u16,
    open: Arc<AtomicUsize>,
    cut: tokio::sync::watch::Sender<bool>,
}

impl Link {
    async fn new() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let open = Arc::new(AtomicUsize::new(0));
        let (cut, mut gone) = tokio::sync::watch::channel(false);
        let count = Arc::clone(&open);
        tokio::spawn(async move {
            loop {
                let mut client = tokio::select! {
                    c = listener.accept() => c.unwrap().0,
                    _ = gone.changed() => return,
                };
                let (count, mut gone) = (Arc::clone(&count), gone.clone());
                tokio::spawn(async move {
                    let mut server = tokio::net::TcpStream::connect("127.0.0.1:2262").await.unwrap();
                    count.fetch_add(1, Ordering::SeqCst);
                    tokio::select! {
                        _ = tokio::io::copy_bidirectional(&mut client, &mut server) => {}
                        _ = gone.changed() => {}
                    }
                    count.fetch_sub(1, Ordering::SeqCst);
                });
            }
        });
        Self { port, open, cut }
    }

    async fn trusted(&self) -> SshOptions {
        SshOptions { host: "127.0.0.1".into(), port: self.port, ..trusted(key("id_ed25519"), None).await }
    }
}

const ROWS: u64 = 200_000;

#[tokio::test]
async fn both_engines_connect_with_a_key_and_stream_a_large_result() {
    require_server!();
    let ssh = trusted(key("id_ed25519"), None).await;
    let mut c = connect(&mssql(&ssh)).await;
    assert_eq!(c.current_database(), "cobalt_test");
    let sql = format!("SELECT TOP ({ROWS}) a.object_id, a.name, b.name AS other FROM sys.all_objects a CROSS JOIN sys.all_objects b");
    assert_eq!(run(&mut *c, &sql).await, (ROWS, None));
    assert!(!c.list_databases().await.unwrap().is_empty());
    c.close().await.unwrap();

    let mut c = connect(&postgres(&ssh)).await;
    assert_eq!(run(&mut *c, &format!("SELECT i, repeat('x', 60) FROM generate_series(1, {ROWS}) i")).await, (ROWS, None));
}

#[tokio::test]
async fn every_way_to_sign_in() {
    require_server!();
    for (auth, secret) in [(SshAuth::Password, Some("tunnel-pw")), (key("id_locked"), Some("open sesame")), (key("id_rsa"), None)] {
        let ssh = trusted(auth, secret).await;
        for p in [mssql(&ssh), postgres(&ssh)] {
            assert_eq!(run(&mut *connect(&p).await, "SELECT 1 AS one").await, (1, None), "{ssh:?}");
        }
    }
}

/// An agent of the test's own, so the user's is left alone.
#[cfg(windows)]
#[tokio::test]
async fn the_agent_signs_in() {
    require_server!();
    use russh::keys::agent::{client::AgentClient, server};
    use tokio::net::windows::named_pipe::ServerOptions;
    #[derive(Clone)]
    struct Yes;
    impl server::Agent for Yes {}
    let pipe = format!(r"\\.\pipe\cobalt-agent-{}", std::process::id());
    let first = ServerOptions::new().first_pipe_instance(true).create(&pipe).unwrap();
    let name = pipe.clone();
    let clients = futures_util::stream::unfold(first, move |p| {
        let name = name.clone();
        async move {
            p.connect().await.ok()?;
            let next = ServerOptions::new().create(&name).ok()?;
            Some((Ok(p), next))
        }
    });
    tokio::spawn(server::serve(Box::pin(clients), Yes));
    // SAFETY: only this test's agent sign-in reads it
    unsafe { std::env::set_var("SSH_AUTH_SOCK", &pipe) };
    let ssh = trusted(SshAuth::Agent, None).await;
    let e = refused(&mssql(&ssh)).await.to_string();
    assert!(e.contains("holds no key"), "{e}");

    let mut agent = AgentClient::connect_named_pipe(&pipe).await.unwrap();
    // the first one doesn't fit; the next does
    for name in ["id_stranger", "id_rsa"] {
        let SshAuth::Key { path } = key(name) else { unreachable!() };
        agent.add_identity(&russh::keys::load_secret_key(path, None).unwrap(), &[]).await.unwrap();
    }
    for p in [mssql(&ssh), postgres(&ssh)] {
        assert_eq!(run(&mut *connect(&p).await, "SELECT 1 AS one").await, (1, None));
    }
}

#[tokio::test]
async fn refusals_say_what_is_wrong() {
    require_server!();
    let good = trusted(key("id_ed25519"), None).await;
    let with = |auth: SshAuth, secret: Option<&str>| SshOptions { auth, typed: secret.map(Secret::new), ..good.clone() };
    for (ssh, text) in [
        (with(SshAuth::Password, Some("nope")), "did not accept the password for cobalt"),
        (with(SshAuth::Password, None), "no password is saved"),
        (with(key("id_stranger"), None), "did not accept the key for cobalt"),
        (with(key("id_locked"), None), "needs its passphrase"),
        (with(key("id_locked"), Some("nope")), "the passphrase may be wrong"),
        (with(key("id_ed25519.pub"), None), "is a public key"),
        (with(key("id_missing"), None), "could not read the key"),
        (SshOptions { port: 9, ..good.clone() }, "could not reach 127.0.0.1:9"),
        (SshOptions { host_key: None, ..good.clone() }, "isn't trusted yet"),
        (SshOptions { host_key: Some("ssh-ed25519 SHA256:AAAA".into()), ..good.clone() }, "changed"),
    ] {
        for p in [mssql(&ssh), postgres(&ssh)] {
            let e = refused(&p).await;
            assert!(e.to_string().contains(text), "{text}: {e}");
            if !text.contains("key") && !text.contains("pass") {
                assert!(e.hint().is_some(), "{e}");
            }
        }
    }

    let mut p = postgres(&good);
    p.server = format!("{DATABASES}:9");
    let e = refused(&p).await.to_string();
    assert!(e.contains("could not connect to host.docker.internal:9"), "{e}");
    let mut p = mssql(&good);
    p.server = "elsewhere,1433".into();
    let e = refused(&p).await.to_string();
    assert!(e.contains("does not allow a tunnel to elsewhere:1433"), "{e}");
    p.server = r"elsewhere\SALES".into();
    let e = refused(&p).await.to_string();
    assert!(e.contains("enter it in Port"), "{e}");
    // the database's own refusal is still the database's
    let mut p = mssql(&good);
    p.auth = AuthMethod::SqlLogin { user: "nobody".into(), password: None };
    assert!(matches!(refused(&p).await, DriverError::Login(_)));
}

#[tokio::test]
async fn an_rsa_host_key_stays_trusted() {
    require_server!();
    // the server prefers its Ed25519 key; a pinned RSA one is asked for by name
    let mut ssh = trusted(key("id_ed25519"), None).await;
    let out = std::process::Command::new("docker").args(["exec", "cobalt-sshd", "ssh-keygen", "-lf", "/etc/ssh/ssh_host_rsa_key.pub"]).output().unwrap();
    let line = String::from_utf8(out.stdout).unwrap();
    ssh.host_key = Some(SshOptions::pin("ssh-rsa", line.split(' ').nth(1).unwrap()));
    connect(&postgres(&ssh)).await;
}

#[tokio::test]
async fn a_tunnel_dropped_mid_query_says_so() {
    require_server!();
    for (engine, sleep) in [(EngineFamily::Tds, "WAITFOR DELAY '00:00:30'"), (EngineFamily::Postgres, "SELECT pg_sleep(30)")] {
        let link = Link::new().await;
        let ssh = link.trusted().await;
        let p = if engine == EngineFamily::Postgres { postgres(&ssh) } else { mssql(&ssh) };
        let mut c = connect(&p).await;
        assert!(c.is_usable());
        let started = Instant::now();
        let (_, (_, error)) = tokio::join!(
            async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                link.cut.send(true).unwrap();
            },
            run(&mut *c, sleep)
        );
        let error = error.expect("an error");
        assert!(error.contains(&format!("the SSH tunnel through 127.0.0.1:{} dropped", link.port)), "{engine:?}: {error}");
        assert!(started.elapsed() < Duration::from_secs(5));
        assert!(!c.is_usable());
        // connecting again fails at the SSH server, not at the database
        let e = refused(&p).await;
        assert!(e.to_string().contains("could not reach 127.0.0.1"), "{e}");
    }
}

#[tokio::test]
async fn an_idle_connection_notices_and_a_closed_one_hangs_up() {
    require_server!();
    let link = Link::new().await;
    let ssh = link.trusted().await;
    for p in [mssql(&ssh), postgres(&ssh)] {
        let mut c = connect(&p).await;
        assert_eq!(link.open.load(Ordering::SeqCst), 1);
        c.close().await.unwrap();
        drop(c);
        wait("the session to end", || link.open.load(Ordering::SeqCst) == 0).await;
    }
    let (a, b) = (connect(&mssql(&ssh)).await, connect(&postgres(&ssh)).await);
    link.cut.send(true).unwrap();
    wait("both to notice", || !a.is_usable() && !b.is_usable()).await;
}

async fn wait(what: &str, done: impl Fn() -> bool) {
    for _ in 0..100 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("waited too long for {what}");
}

#[tokio::test]
async fn cancel_goes_through_the_tunnel() {
    require_server!();
    let ssh = trusted(key("id_ed25519"), None).await;
    for (p, sleep) in [(mssql(&ssh), "WAITFOR DELAY '00:00:30'"), (postgres(&ssh), "SELECT pg_sleep(30)")] {
        let mut c = connect(&p).await;
        let cancel = c.cancel_handle();
        let started = Instant::now();
        tokio::join!(
            async {
                tokio::time::sleep(Duration::from_millis(500)).await;
                cancel.cancel();
            },
            run(&mut *c, sleep)
        );
        assert!(started.elapsed() < Duration::from_secs(5), "{:?}", p.engine);
        cancel.reset();
        assert_eq!(run(&mut *c, "SELECT 1 AS one").await, (1, None));
    }
}
