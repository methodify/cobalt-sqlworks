//! A DuckDB server, over DuckDB's own Quack protocol (docs/design/duckdb_server.md). The client is
//! the same library the files use, with an in-memory database per connection and the `quack`
//! extension. Every statement goes to the server as text: in DuckDB 1.5 an attached server lists
//! no tables, can't update or delete, and can't read outside the `main` schema.
//!
//! `quack_query_by_name` keeps one session on the server, but needs the server attached, and
//! attaching fails when the server has a foreign key. `quack_query` always works, with a new
//! session for each statement. So a connection tries the first and falls back to the second,
//! where it refuses the statements that only make sense in a session.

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

/// How statements reach the server.
#[derive(Clone, Debug)]
pub struct Remote {
    pub address: Address,
    /// Plain HTTP to a server on another computer.
    pub no_tls: bool,
    /// One session for the whole connection.
    pub session: bool,
}

impl Remote {
    /// The local statement that runs `sql` on the server.
    pub fn wrap(&self, sql: &str) -> String {
        if self.session {
            format!("SELECT * FROM quack_query_by_name({}, {})", lit(NAME), lit(sql))
        } else {
            format!("SELECT * FROM quack_query({}, {}{})", lit(&self.address.uri()), lit(sql), if self.no_tls { ", disable_ssl = true" } else { "" })
        }
    }

    /// An in-memory client connected to the server.
    pub fn open(root: &Path, address: &Address, no_tls: bool, token: &str, want_session: bool) -> std::result::Result<(cobalt_duckdb::Connection, Self), String> {
        let db = cobalt_duckdb::open_memory(root)?;
        let conn = cobalt_duckdb::Connection::new(&db)?;
        // quack loads httpfs by itself, and two connections that download it together collide
        for name in ["httpfs", "quack"] {
            cobalt_duckdb::ensure_extension(&conn, root, name)?;
        }
        let uri = address.uri();
        // the secret keeps the token out of the statements, whose text errors repeat
        conn.execute("SET allow_persistent_secrets = false")?;
        conn.query(&format!("CREATE SECRET cobalt (TYPE quack, TOKEN {}, SCOPE {})", lit(token), lit(&uri))).map_err(|_| "DuckDB didn't take the token.".to_string())?;
        let mut remote = Self { address: address.clone(), no_tls, session: false };
        if want_session {
            let attach = format!("ATTACH {} AS {NAME} (TYPE quack{})", lit(&uri), if no_tls { ", DISABLE_SSL true" } else { "" });
            match conn.execute(&attach) {
                Ok(_) => remote.session = true,
                Err(e) if unreachable(&e) => return Err(connect_error(&e, address)),
                Err(e) => tracing::info!(error = %e, "the DuckDB server can't be attached; each statement gets its own session"),
            }
        }
        conn.query(&remote.wrap("SELECT 1")).map_err(|e| connect_error(&e, address))?;
        Ok((conn, remote))
    }
}

/// The server didn't answer, or refused the token: no other way in would work.
fn unreachable(e: &str) -> bool {
    e.contains("Authentication failed") || e.starts_with("IO Error") || e.starts_with("HTTP Error")
}

fn connect_error(e: &str, address: &Address) -> String {
    if e.contains("Authentication failed") {
        return "The server refused the token.".into();
    }
    let e = tidy(e);
    if e.contains("Could not connect") {
        return format!("No DuckDB server answers at {}:{}. Check that quack_serve runs there.", address.host, address.port);
    }
    if !address.is_local() && (e.contains("SSL") || e.contains("certificate")) {
        return format!("{e}\nA DuckDB server makes its own certificate unless it is given one, and Cobalt can't check that kind. Put the server behind a proxy with a certificate, or turn off TLS under Advanced on a network you trust.");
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
pub fn run_script(c: &mut cobalt_duckdb::Connection, remote: &Remote, sql: &str, plan: PlanMode, text_plans: bool, tx: &tokio::sync::mpsc::Sender<StreamItem>, cancel: &CancelHandle, rows_arrive: &std::sync::atomic::AtomicBool) {
    use std::sync::atomic::Ordering;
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
                    &format!("Cobalt didn't run {what}: on this server, each statement runs in a session of its own, so it wouldn't apply to the next one. DuckDB {} can't keep a session with a server that has foreign keys.", cobalt_duckdb::VERSION),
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
        rows_arrive.store(false, Ordering::SeqCst);
        let r = run_items(c, &wrapped, plan, text_plans, &[one_line(text)], &mut |item| match item {
            StreamItem::ResultSetStart { columns } => {
                rows_arrive.store(true, Ordering::SeqCst);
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
        rows_arrive.store(false, Ordering::SeqCst);
        if let Some(mut m) = r.error {
            if !r.cancelled {
                m = server_error(&tidy(&m.message), false);
                m.line = line + m.line.saturating_sub(1);
            }
            send(StreamItem::Message(m.clone()));
            cancelled |= r.cancelled;
            error = Some(m);
            break;
        }
    }
    send(StreamItem::Done { error, cancelled: cancelled || cancel.is_cancelled() });
}

fn one_line(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// What a tab says when Cobalt stops waiting for a query it can't stop.
pub fn gave_up(session: bool) -> ServerMessage {
    info(format!(
        "Cobalt stopped waiting. The server may go on with the query: DuckDB {} can't stop one before its first rows arrive.{}",
        cobalt_duckdb::VERSION,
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
        assert_eq!(connect_error("Invalid Input Error: Authentication failed", &Address::parse("localhost", None).unwrap()), "The server refused the token.");
    }
}
