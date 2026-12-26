//! A DuckDB server, over DuckDB's own Quack protocol (docs/design/duckdb_server.md). The client is
//! the same library the files use, with an in-memory database per connection and the `quack`
//! extension. Every statement goes to the server as text.
//!
//! `quack_query_by_name` keeps one session on the server, but needs the server attached, and
//! `quack_cancel` stops what runs in that session. `quack_query` works without attaching, with a
//! new session for each statement: browsing uses it, and so does a tab whose server can't be
//! attached. Such a tab refuses the statements that only make sense in a session.

use super::{cell, info, lit, run_items, server_error, text_rows};
use crate::*;
use cobalt_core::ServerMessage;
use cobalt_sql::Dialect;
use std::path::Path;

pub const DEFAULT_PORT: u16 = 9494;
/// The attached server's name on the client.
const NAME: &str = "cobalt_server";

/// `host:port`, from what the connection dialog holds. A whole `quack:host:port` works too.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Address {
    pub host: String,
    pub port: u16,
}

impl Address {
    pub fn parse(server: &str, port: Option<u16>) -> std::result::Result<Self, String> {
        let s = server.trim();
        let s = s.strip_prefix("quack:").unwrap_or(s).trim_start_matches('/').trim_end_matches('/');
        let bad = || format!("{server} isn't a server address. Enter a name, such as localhost or duck.example.com.");
        // an IPv6 address is in brackets, or has more than one colon
        let (host, inline) = if let Some(rest) = s.strip_prefix('[') {
            let (h, tail) = rest.split_once(']').ok_or_else(bad)?;
            (h, tail.strip_prefix(':'))
        } else if s.matches(':').count() == 1 {
            let (h, p) = s.split_once(':').ok_or_else(bad)?;
            (h, Some(p))
        } else {
            (s, None)
        };
        if host.is_empty() || !host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_' | ':')) {
            return Err(bad());
        }
        let port = match inline {
            Some(p) => p.parse().map_err(|_| bad())?,
            None => port.unwrap_or(DEFAULT_PORT),
        };
        Ok(Self { host: host.to_string(), port })
    }

    /// On this computer, where Quack uses plain HTTP.
    pub fn is_local(&self) -> bool {
        self.host.eq_ignore_ascii_case("localhost") || self.host == "::1" || self.host.starts_with("127.")
    }

    pub fn uri(&self) -> String {
        if self.host.contains(':') { format!("quack:[{}]:{}", self.host, self.port) } else { format!("quack:{}:{}", self.host, self.port) }
    }
}

/// The way to a server.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Target {
    pub address: Address,
    /// Plain HTTP to a server on another computer.
    pub no_tls: bool,
    /// The certificate to accept, for a server whose certificate this computer doesn't trust.
    pub fingerprint: Option<String>,
}

impl Target {
    /// The options after `TYPE quack`, or after `quack_query`'s statement, with `sep` between a
    /// name and its value.
    fn options(&self, sep: &str) -> String {
        let mut o = String::new();
        if self.no_tls {
            o.push_str(&format!(", disable_ssl{sep}true"));
        } else if let Some(f) = &self.fingerprint {
            o.push_str(&format!(", ssl_fingerprint{sep}{}", lit(f)));
        }
        o
    }
}

/// A certificate's SHA-256 fingerprint as DuckDB writes it, from what someone pastes: with or
/// without colons, in either case.
pub fn fingerprint(typed: &str) -> std::result::Result<Option<String>, String> {
    let s = typed.trim();
    if s.is_empty() {
        return Ok(None);
    }
    let s = if s.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("sha256:")) { &s[7..] } else { s };
    let hex: String = s.chars().filter(|c| !matches!(c, ':' | ' ')).collect::<String>().to_lowercase();
    if hex.len() != 64 || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("The certificate fingerprint has to be a SHA-256 fingerprint: 64 hexadecimal digits.".into());
    }
    Ok(Some(hex))
}

/// The cancels sent to a session.
#[derive(Default)]
pub struct Stops {
    /// One was sent since the session last settled.
    pub asked: std::sync::atomic::AtomicBool,
    /// How many are on their way.
    pub running: std::sync::atomic::AtomicUsize,
}

/// How statements reach the server.
#[derive(Clone, Debug)]
pub struct Remote {
    pub target: Target,
    /// One session for the whole connection.
    pub session: bool,
}

impl Remote {
    /// The local statement that runs `sql` on the server.
    pub fn wrap(&self, sql: &str) -> String {
        if self.session {
            // without its own transaction around each statement, so that a script can have one
            format!("SELECT * FROM quack_query_by_name({}, {}, use_transaction = false)", lit(NAME), lit(sql))
        } else {
            format!("SELECT * FROM quack_query({}, {}{})", lit(&self.target.address.uri()), lit(sql), self.target.options(" = "))
        }
    }

    /// Stop what the session runs. `c` is another connection of the same client.
    pub fn cancel(c: &cobalt_duckdb::Connection) -> std::result::Result<(), String> {
        c.query(&format!("SELECT * FROM quack_cancel({0}, quack_connection_id({0}))", lit(NAME))).map(|_| ())
    }

    /// Clear a cancel that came too late for its query. DuckDB's server can keep it for the next
    /// statement of the session, so a statement of no importance takes it.
    pub fn settle(&self, c: &cobalt_duckdb::Connection, stops: &Stops) {
        use std::sync::atomic::Ordering;
        while self.session && stops.asked.swap(false, Ordering::SeqCst) {
            let started = std::time::Instant::now();
            while stops.running.load(Ordering::SeqCst) > 0 && started.elapsed() < std::time::Duration::from_secs(5) {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            for _ in 0..3 {
                if !c.query(&self.wrap("SELECT 1")).is_err_and(|e| e.contains("INTERRUPT")) {
                    break;
                }
            }
        }
    }

    /// An in-memory client connected to the server.
    pub fn open(root: &Path, target: &Target, token: &str, want_session: bool) -> std::result::Result<(cobalt_duckdb::Connection, Self), String> {
        let address = &target.address;
        let db = cobalt_duckdb::open_memory(root)?;
        let conn = cobalt_duckdb::Connection::new(&db)?;
        // first: downloading an extension uses the secret manager, and its settings are fixed after that
        conn.execute("SET allow_persistent_secrets = false")?;
        // quack loads httpfs by itself, and two connections that download it together collide
        for name in ["httpfs", "quack"] {
            cobalt_duckdb::ensure_extension(&conn, root, name)?;
        }
        let uri = address.uri();
        // With its usual many requests at once, DuckDB 2.0.1 overflows a stack of its own, and takes
        // the process with it, when a query is cancelled while its rows arrive.
        conn.execute("SET quack_fetch_read_ahead = 1")?;
        // the secret keeps the token out of the statements, whose text errors repeat
        conn.query(&format!("CREATE SECRET cobalt (TYPE quack, TOKEN {}, SCOPE {})", lit(token), lit(&uri))).map_err(|_| "DuckDB didn't take the token.".to_string())?;
        let mut remote = Self { target: target.clone(), session: false };
        if want_session {
            match conn.execute(&format!("ATTACH {} AS {NAME} (TYPE quack{})", lit(&uri), target.options(" "))) {
                Ok(_) => remote.session = true,
                Err(e) if unreachable(&e) => return Err(connect_error(&e, target)),
                Err(e) => tracing::info!(error = %e, "the DuckDB server can't be attached; each statement gets its own session"),
            }
        }
        conn.query(&remote.wrap("SELECT 1")).map_err(|e| connect_error(&e, target))?;
        Ok((conn, remote))
    }
}

/// The server didn't answer, or refused the token: no other way in would work.
fn unreachable(e: &str) -> bool {
    e.contains("Authentication failed") || e.starts_with("IO Error") || e.starts_with("HTTP Error")
}

fn connect_error(e: &str, target: &Target) -> String {
    let address = &target.address;
    if e.contains("Authentication failed") {
        return "The server refused the token.".into();
    }
    let e = tidy(e);
    if e.contains("Could not connect") {
        return format!("No DuckDB server answers at {}:{}. Check that quack_serve runs there.", address.host, address.port);
    }
    // DuckDB 1.5 speaks an older Quack, and answers this one so
    if e.contains("HTTP 500") || e.contains("Serialization Error") {
        return format!("The server at {}:{} doesn't understand DuckDB {}. It probably runs DuckDB 1.5: update it to 2.0 or later.", address.host, address.port, cobalt_duckdb::VERSION);
    }
    if !address.is_local() && (e.contains("SSL") || e.contains("certificate")) {
        return if target.fingerprint.is_some() {
            format!("{e}\nThe server's certificate may not be the one whose fingerprint is under Advanced.")
        } else {
            format!("{e}\nA DuckDB server makes its own certificate unless it is given one. To accept it, enter its fingerprint under Advanced.")
        };
    }
    e
}

/// The server's message without the client's own statement, which DuckDB adds at the end.
pub fn tidy(message: &str) -> String {
    let m = match message.rfind("LINE 1: SELECT * FROM quack_query") {
        Some(at) => &message[..at],
        None => message,
    };
    m.trim_end().trim_start_matches("Invalid Input Error: ").to_string()
}

/// The first words of a statement, upper case, without its comments.
fn words(sql: &str) -> Vec<String> {
    cobalt_sql::tokenize_dialect(sql, Dialect::DuckDb).into_iter().filter(|t| !t.kind.is_trivia()).take(5).map(|t| sql[t.start..t.end].to_uppercase()).collect()
}

/// A statement that has no effect on the next one when each gets its own session.
pub fn needs_session(sql: &str) -> Option<String> {
    let w = words(sql);
    let first = w.first()?.as_str();
    let temp = first == "CREATE" && w.iter().skip(1).take(3).any(|w| w == "TEMP" || w == "TEMPORARY");
    if temp {
        return Some("CREATE TEMP".into());
    }
    matches!(first, "BEGIN" | "START" | "COMMIT" | "END" | "ROLLBACK" | "ABORT" | "USE" | "SET" | "RESET" | "PREPARE" | "EXECUTE" | "DEALLOCATE").then(|| first.to_string())
}

/// A statement whose answer is a count or nothing, which Quack sends as a one-column result.
fn answers_with_a_count(sql: &str, columns: &[ColumnInfo]) -> bool {
    let name = |n: &str| columns.len() == 1 && columns[0].name == n;
    let reads = words(sql).first().is_none_or(|w| matches!(w.as_str(), "SELECT" | "FROM" | "WITH" | "VALUES" | "TABLE" | "(" | "SHOW" | "DESCRIBE" | "SUMMARIZE" | "EXPLAIN" | "PIVOT" | "UNPIVOT" | "CALL" | "PRAGMA" | "EXECUTE"));
    !reads && (name("Count") || name("Success"))
}

/// Run a script on the server, statement by statement.
pub fn run_script(c: &mut cobalt_duckdb::Connection, remote: &Remote, sql: &str, plan: PlanMode, text_plans: bool, tx: &tokio::sync::mpsc::Sender<StreamItem>, cancel: &CancelHandle, stops: &Stops) {
    remote.settle(c, stops);
    let send = |item: StreamItem| tx.blocking_send(item).is_ok();
    let mut error: Option<ServerMessage> = None;
    let mut cancelled = false;
    for span in cobalt_sql::statements::statements_dialect(sql, Dialect::DuckDb) {
        if cancel.is_cancelled() {
            cancelled = true;
            break;
        }
        let text = sql[span.start..span.end].trim().trim_end_matches(';').trim_end();
        if text.is_empty() || words(text).is_empty() {
            continue;
        }
        let line = cobalt_sql::statements::line_of(sql, span.start);
        if let Some(what) = needs_session(text).filter(|_| !remote.session) {
            let m = ServerMessage {
                line,
                ..server_error(
                    &format!("Cobalt didn't run {what}: on this server, each statement runs in a session of its own, so it wouldn't apply to the next one. DuckDB can't attach this server's catalog."),
                    false,
                )
            };
            send(StreamItem::Message(m.clone()));
            error = Some(m);
            break;
        }
        let prefix = super::plan_prefix(plan, text_plans);
        let wrapped = remote.wrap(&format!("{prefix}{text}"));
        let mut counting = false;
        let mut count: Option<u64> = None;
        let r = run_items(c, &wrapped, plan, text_plans, &[one_line(text)], &mut |item| match item {
            StreamItem::ResultSetStart { columns } => {
                counting = answers_with_a_count(text, &columns);
                counting || send(StreamItem::ResultSetStart { columns })
            }
            StreamItem::Rows(b) if counting => {
                count = text_rows(std::slice::from_ref(&b)).first().and_then(|r| cell(r, 0).parse().ok());
                true
            }
            StreamItem::ResultSetEnd { .. } if counting => count.is_none_or(|n| send(StreamItem::RowsAffected(n))),
            StreamItem::Message(m) if m.is_error => true,
            item => send(item),
        });
        if let Some(mut m) = r.error {
            let stopped = r.cancelled || cancel.is_cancelled();
            if stopped {
                m = server_error("", true);
            } else {
                m = server_error(&tidy(&m.message), false);
                m.line = line + m.line.saturating_sub(1);
            }
            send(StreamItem::Message(m.clone()));
            cancelled |= stopped;
            error = Some(m);
            break;
        }
    }
    remote.settle(c, stops);
    send(StreamItem::Done { error, cancelled: cancelled || cancel.is_cancelled() });
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a tab says when Cobalt stops waiting for a query it can't stop.
pub fn gave_up(session: bool) -> ServerMessage {
    info(format!(
        "Cobalt stopped waiting. The server may go on with the query.{}",
        if session { " This tab has a new session, so its temporary tables and any open transaction are gone." } else { "" }
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        let a = |s: &str, p| Address::parse(s, p).map(|a| a.uri());
        assert_eq!(a("localhost", None).unwrap(), "quack:localhost:9494");
        assert_eq!(a(" quack:duck.example.com:9000 ", Some(1)).unwrap(), "quack:duck.example.com:9000");
        assert_eq!(a("10.0.0.5", Some(9000)).unwrap(), "quack:10.0.0.5:9000");
        assert_eq!(a("[::1]:1234", None).unwrap(), "quack:[::1]:1234");
        assert_eq!(a("::1", None).unwrap(), "quack:[::1]:9494");
        for bad in ["", "quack:", "a b", "x'y", "host:port", "https://h"] {
            assert!(a(bad, None).is_err(), "{bad}");
        }
        assert!(Address::parse("127.0.0.1", None).unwrap().is_local() && !Address::parse("duck.example.com", None).unwrap().is_local());
    }

    #[test]
    fn session_statements() {
        for s in ["BEGIN", "-- x\nbegin transaction", "/* a */ ROLLBACK", "USE shop", "SET threads = 2", "CREATE TEMP TABLE t(a INT)", "create or replace temporary view v as select 1", "PREPARE p AS SELECT 1"] {
            assert!(needs_session(s).is_some(), "{s}");
        }
        for s in ["SELECT 1", "CREATE TABLE temp_x(a INT)", "UPDATE t SET a = 1", "FROM t", "WITH temp AS (SELECT 1) FROM temp"] {
            assert!(needs_session(s).is_none(), "{s}");
        }
    }

    #[test]
    fn errors_lose_the_wrapper() {
        assert_eq!(tidy("Invalid Input Error: syntax error at or near \"SELEC\"\n\nLINE 1: SELEC 1\n        ^\n\nLINE 1: SELECT * FROM quack_query_by_name('r', 'SELEC 1')\n                      ^"), "syntax error at or near \"SELEC\"\n\nLINE 1: SELEC 1\n        ^");
        let there = |fingerprint: Option<&str>| Target { address: Address::parse("duck.example.com", None).unwrap(), no_tls: false, fingerprint: fingerprint.map(str::to_string) };
        assert_eq!(connect_error("Invalid Input Error: Authentication failed", &there(None)), "The server refused the token.");
        assert!(connect_error("IO Error: Failed to send message: HTTP Error: Request returned HTTP 500 for HTTP POST to 'x'", &there(None)).contains("update it to 2.0"));
        assert!(connect_error("IO Error: SSL server verification failed", &there(None)).contains("enter its fingerprint"));
        assert!(connect_error("IO Error: SSL server verification failed", &there(Some("ab"))).contains("may not be the one"));
    }

    #[test]
    fn fingerprints() {
        let f = "AB".repeat(32);
        let with_colons = vec!["AB"; 32].join(":");
        for typed in [f.clone(), with_colons.clone(), format!(" SHA256:{with_colons} ")] {
            assert_eq!(fingerprint(&typed).unwrap(), Some("ab".repeat(32)), "{typed}");
        }
        assert_eq!(fingerprint("  ").unwrap(), None);
        for bad in ["abcd", "sha1:ab", "é2345678"] {
            assert!(fingerprint(bad).is_err(), "{bad}");
        }
    }
}
