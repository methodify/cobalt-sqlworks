//! Does a script write? The read-only guard asks before running one that does.
//!
//! The check reads tokens, so words in strings, comments and quoted names don't count, and it
//! leans towards asking: an unknown statement counts as a write. It can't see what a function or
//! a view does on the server, so it catches slips and doesn't replace permissions.
//!
//! T-SQL needs nothing between statements (`SELECT 1 DELETE FROM t` is two), but reserves its
//! writing words, so one of those anywhere is a write. The other engines separate statements with
//! `;` and let most words be names, so there the first word decides, and then the few ways a query
//! can write.
//!
//! Writing to a session's own temporary table is not a write.

use crate::batches::split_batches;
use crate::lexer::{tokenize_dialect, Dialect, Token, TokenKind};

/// The first statement of `script` that writes, shortened to a line for a message.
pub fn first_write(script: &str, dialect: Dialect) -> Option<String> {
    let at = match dialect {
        Dialect::Kql => crate::kql::first_write(script),
        Dialect::TSql => split_batches(script).iter().find_map(|b| tsql(&Words::new(&b.sql, dialect)).map(|p| b.start_offset + p)),
        _ => {
            let words = Words::new(script, dialect);
            let mut from = 0;
            loop {
                let to = (from..words.len()).find(|i| words.is(*i, ";")).unwrap_or(words.len());
                if let Some(p) = other(&words, from, to, dialect) {
                    break Some(p);
                }
                if to >= words.len() {
                    break None;
                }
                from = to + 1;
            }
        }
    }?;
    Some(preview(script, at))
}

/// From the start of the line that holds byte `at`, on one line.
fn preview(script: &str, at: usize) -> String {
    const MAX: usize = 100;
    let from = script[..at].rfind(['\n', '\r']).map_or(0, |i| i + 1);
    let mut out = String::new();
    // a long line may reach the word only after the cut: start at the word then
    let from = if script[from..at].chars().count() > MAX / 2 { at } else { from };
    for word in script[from..].split_whitespace() {
        if out.chars().count() + word.chars().count() > MAX {
            if out.is_empty() {
                out = word.chars().take(MAX).collect();
            }
            out.push('…');
            break;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(word);
    }
    out
}

/// The tokens that carry syntax, with their words in upper case.
struct Words {
    tokens: Vec<(Token, String)>,
}

impl Words {
    fn new(src: &str, dialect: Dialect) -> Self {
        Self { tokens: tokenize_dialect(src, dialect).into_iter().filter(|t| !t.kind.is_trivia()).map(|t| (t, t.text(src).to_ascii_uppercase())).collect() }
    }
    fn len(&self) -> usize {
        self.tokens.len()
    }
    fn kind(&self, i: usize) -> Option<TokenKind> {
        self.tokens.get(i).map(|t| t.0.kind)
    }
    /// The bare word or punctuation at `i`; "" for strings, quoted names and past the end.
    fn word(&self, i: usize) -> &str {
        match self.tokens.get(i) {
            Some((t, w)) if !matches!(t.kind, TokenKind::String | TokenKind::QuotedIdentifier | TokenKind::BracketedIdentifier) => w,
            _ => "",
        }
    }
    fn is(&self, i: usize, w: &str) -> bool {
        self.word(i) == w
    }
    fn any(&self, i: usize, set: &[&str]) -> bool {
        set.contains(&self.word(i))
    }
    fn at(&self, i: usize) -> usize {
        self.tokens[i].0.start
    }
    /// A name, quoted or not.
    fn is_name(&self, i: usize) -> bool {
        self.kind(i).is_some_and(|k| k.is_name() || matches!(k, TokenKind::Keyword | TokenKind::Type | TokenKind::Function))
    }
}

/// Reserved in T-SQL: none of these can be a bare name.
const TSQL_WRITES: &[&str] = &[
    "INSERT", "UPDATE", "DELETE", "MERGE", "INTO", "CREATE", "ALTER", "DROP", "TRUNCATE", "EXEC", "EXECUTE", "GRANT", "DENY", "REVOKE", "BACKUP", "RESTORE", "DBCC", "KILL", "SHUTDOWN",
    "RECONFIGURE", "CHECKPOINT", "WRITETEXT", "UPDATETEXT", "DUMP", "LOAD",
];

/// Writes whose first word can also be a name.
const TSQL_PAIRS: &[(&str, &str)] =
    &[("DISABLE", "TRIGGER"), ("ENABLE", "TRIGGER"), ("SEND", "ON"), ("BEGIN", "DIALOG"), ("BEGIN", "CONVERSATION"), ("END", "CONVERSATION"), ("MOVE", "CONVERSATION"), ("GET", "CONVERSATION"), ("ADD", "SIGNATURE"), ("ADD", "SENSITIVITY"), ("RENAME", "OBJECT"), ("NEXT", "VALUE")];

/// What a batch can start with. Anything else there is a procedure called without `EXEC`.
const TSQL_STARTS: &[&str] = &[
    "SELECT", "WITH", "DECLARE", "SET", "IF", "WHILE", "BEGIN", "END", "PRINT", "USE", "RETURN", "WAITFOR", "RAISERROR", "THROW", "COMMIT", "ROLLBACK", "SAVE", "OPEN", "FETCH", "CLOSE",
    "DEALLOCATE", "GOTO", "BREAK", "CONTINUE", "REVERT", "SETUSER", "READTEXT", "(", ";",
];

/// The byte where a batch first writes.
fn tsql(w: &Words) -> Option<usize> {
    if w.len() > 0 && !w.any(0, TSQL_STARTS) && !w.any(0, TSQL_WRITES) && w.word(1) != ":" {
        return Some(w.at(0));
    }
    (0..w.len()).find(|&i| tsql_writes(w, i)).map(|i| w.at(i))
}

fn tsql_writes(w: &Words, i: usize) -> bool {
    let word = w.word(i);
    if TSQL_PAIRS.iter().any(|(a, b)| word == *a && w.is(i + 1, b)) || (word == "RECEIVE" && !w.is(i + 1, ",") && w.kind(i) != Some(TokenKind::Variable)) {
        return true;
    }
    if !TSQL_WRITES.contains(&word) {
        return false;
    }
    // `#t` (not the shared `##t`), or a table variable
    let temp = |i: usize| match w.kind(i) {
        Some(TokenKind::TempTable) => !w.word(i).starts_with("##"),
        Some(TokenKind::Variable) => true,
        _ => false,
    };
    let skip = |i: usize, words: &[&str]| words.iter().fold(i, |i, x| if w.is(i, x) { i + 1 } else { i });
    let own = match word {
        "INTO" => temp(i + 1),
        // INTO decides
        "INSERT" => temp(i + 1) || w.is(i + 1, "INTO"),
        // join hints
        "MERGE" if w.any(i + 1, &["JOIN", "UNION"]) => true,
        "MERGE" => temp(skip(i + 1, &["INTO"])),
        "UPDATE" => temp(i + 1),
        "DELETE" => temp(skip(i + 1, &["FROM"])),
        "TRUNCATE" => temp(skip(i + 1, &["TABLE"])),
        "CREATE" => {
            let j = skip(i + 1, &["UNIQUE", "CLUSTERED", "NONCLUSTERED"]);
            (w.is(j, "TABLE") && temp(j + 1)) || (w.is(j, "INDEX") && w.is(j + 2, "ON") && temp(j + 3))
        }
        // `DROP TABLE #a, dbo.b` drops both
        "DROP" => w.is(i + 1, "TABLE") && {
            let j = skip(i + 2, &["IF", "EXISTS"]);
            temp(j) && !w.is(j + 1, ",")
        },
        _ => false,
    };
    !own
}

const COMMON_READS: &[&str] = &["SELECT", "WITH", "VALUES", "EXPLAIN", "BEGIN", "COMMIT", "END", "ROLLBACK", "SAVEPOINT", "RELEASE", "("];

fn reads(dialect: Dialect) -> &'static [&'static str] {
    match dialect {
        Dialect::Postgres => &["TABLE", "SHOW", "SET", "RESET", "START", "ABORT", "DECLARE", "FETCH", "MOVE", "CLOSE", "LISTEN", "UNLISTEN", "DISCARD", "DEALLOCATE", "PREPARE"],
        Dialect::DuckDb => &["FROM", "TABLE", "SHOW", "DESCRIBE", "DESC", "SUMMARIZE", "PRAGMA", "SET", "RESET", "USE", "START", "ABORT", "PIVOT", "UNPIVOT", "ATTACH", "DETACH", "LOAD", "PREPARE", "DEALLOCATE"],
        Dialect::Sqlite => &["PRAGMA", "ATTACH", "DETACH"],
        _ => &["TABLE", "FROM", "SHOW", "DESCRIBE", "DESC", "SET", "RESET", "USE"],
    }
}

/// PostgreSQL functions that change something a transaction doesn't hold, or that others see.
const WRITING_FUNCTIONS: &[&str] = &["NEXTVAL", "SETVAL", "PG_TERMINATE_BACKEND", "PG_CANCEL_BACKEND", "PG_RELOAD_CONF", "DBLINK_EXEC", "LO_IMPORT", "LO_EXPORT", "LO_UNLINK"];

/// The byte where the statement in `from..to` writes.
fn other(w: &Words, from: usize, to: usize, dialect: Dialect) -> Option<usize> {
    if from >= to {
        return None;
    }
    let temp = |i: usize| w.any(i, &["TEMP", "TEMPORARY"]);
    let start = w.word(from);
    let explain = start == "EXPLAIN";
    if explain && (dialect == Dialect::Sqlite || !(from..to).any(|i| w.any(i, &["ANALYZE", "ANALYSE"]))) {
        // only describes the statement
        return None;
    }
    if start == "PRAGMA" && (from..to).any(|i| w.is(i, "=")) && dialect == Dialect::Sqlite {
        return Some(w.at(from));
    }
    let own = start == "CREATE" && temp(from + 1) && w.any(from + 2, &["TABLE", "VIEW"]);
    if !own && !COMMON_READS.contains(&start) && !reads(dialect).contains(&start) {
        return Some(w.at(from));
    }
    let inner = explain || start == "PREPARE";
    (from..to)
        .find(|&i| {
            // `t.delete`: a column
            if i > from && w.is(i - 1, ".") {
                return false;
            }
            match w.word(i) {
                "DELETE" => w.is(i + 1, "FROM"),
                // not `FOR UPDATE`, nor a column of that name
                "UPDATE" => !w.any(i.wrapping_sub(1), &["FOR", "KEY"]) && w.is_name(i + 1) && !w.any(i + 1, &["FROM", "AS", "AND", "OR", "IS", "IN", "ASC", "DESC"]),
                "INTO" => !temp(i + 1),
                "CREATE" | "EXECUTE" | "REFRESH" | "CALL" => inner && w.is_name(i + 1),
                f if dialect == Dialect::Postgres && WRITING_FUNCTIONS.contains(&f) => w.is(i + 1, "("),
                _ => false,
            }
        })
        .map(|i| w.at(i))
}

// ------------------------------------------------------------------- what an agent may run

/// Reserved words of T-SQL that begin or belong to a statement other than a query. `FETCH` is left
/// out: a query ends in `OFFSET … FETCH`.
const TSQL_STATEMENTS: &[&str] = &[
    "COMMIT", "ROLLBACK", "SAVE", "BEGIN", "DECLARE", "SET", "USE", "IF", "WHILE", "GOTO", "RETURN", "WAITFOR", "PRINT", "RAISERROR", "REVERT", "SETUSER", "OPEN", "CLOSE", "DEALLOCATE", "READTEXT", "BREAK", "CONTINUE", "BULK",
    // hold others up
    "TABLOCKX", "XLOCK", "UPDLOCK",
];
/// The words of the other engines that write from inside a query, or end the transaction around it.
const STATEMENTS: &[&str] = &["INSERT", "UPDATE", "DELETE", "MERGE", "INTO", "CREATE", "DROP", "ALTER", "TRUNCATE", "COMMIT", "ROLLBACK", "CALL", "ATTACH", "PRAGMA", "COPY"];

/// Functions, by the start of their name, that reach files or other servers, run SQL from a string,
/// or have an effect that a transaction doesn't undo.
fn outside(dialect: Dialect) -> &'static [&'static str] {
    match dialect {
        Dialect::TSql => &["OPENROWSET", "OPENQUERY", "OPENDATASOURCE", "FN_XE_FILE_TARGET_READ_FILE", "FN_TRACE_GETTABLE", "FN_GET_AUDIT_FILE", "DM_OS_FILE_EXISTS", "DM_OS_ENUMERATE_FILESYSTEM", "AI_GENERATE"],
        Dialect::Postgres => &[
            "NEXTVAL", "SETVAL", "SET_CONFIG", "DBLINK", "LO_", "LOREAD", "LOWRITE", "QUERY_TO_XML", "CURSOR_TO_XML", "PG_READ_", "PG_LS_", "PG_STAT_FILE", "PG_SLEEP", "PG_ADVISORY", "PG_TRY_ADVISORY", "PG_NOTIFY", "PG_TERMINATE",
            "PG_CANCEL", "PG_RELOAD", "PG_ROTATE", "PG_SWITCH", "PG_CREATE", "PG_DROP", "PG_COPY", "PG_LOGICAL", "PG_REPLICATION", "PG_PROMOTE", "PG_WAL_REPLAY", "PG_STAT_RESET", "PG_BACKUP", "PG_START", "PG_STOP", "PG_IMPORT", "PG_FILE",
        ],
        Dialect::Sqlite => &["LOAD_EXTENSION", "READFILE", "WRITEFILE", "EDIT", "FTS3_TOKENIZER"],
        Dialect::DuckDb => &["READ_", "GLOB", "PARQUET_", "SNIFF_CSV", "QUERY", "GETENV", "NEXTVAL", "WHICH_SECRET", "DUCKDB_SECRETS"],
        _ => &[],
    }
}

/// Whether a coding agent may run `script`: one query that reads, and nothing else. Says why not.
///
/// This is stricter than [`first_write`], which asks a person: what it doesn't know, it refuses. It
/// is one of two layers. The other is a transaction that is rolled back, or that the server or the
/// file keeps read-only (`docs/design/mcp_server.md`).
pub fn agent_may_run(script: &str, dialect: Dialect) -> Result<(), String> {
    if matches!(dialect, Dialect::Spark | Dialect::Local | Dialect::Dax) {
        return Err("Agents can't query this kind of connection.".into());
    }
    if dialect == Dialect::Kql {
        return crate::kql::agent_may_run(script);
    }
    let w = Words::new(script, dialect);
    let mut len = w.len();
    while len > 0 && w.is(len - 1, ";") {
        len -= 1;
    }
    if (0..len).any(|i| w.is(i, ";")) || (dialect == Dialect::TSql && split_batches(script).iter().any(|b| b.sql.trim() != script.trim())) {
        return Err("Send one statement at a time.".into());
    }
    let first = (0..len).find(|i| !w.is(*i, "("));
    if !first.is_some_and(|i| w.any(i, &["SELECT", "WITH"])) {
        return Err("Only a query that starts with SELECT or WITH can run.".into());
    }
    let refuse = |i: usize| Err(format!("{} can't be part of a query that only reads.", w.tokens[i].0.text(script)));
    // `..` and `...` can be one token
    let dots_at = |i: usize| Some(w.word(i)).filter(|x| x.bytes().all(|b| b == b'.')).map_or(0, str::len);
    for i in 0..len {
        let after_dot = i > 0 && dots_at(i - 1) > 0;
        let word = w.word(i);
        let writes = if dialect == Dialect::TSql {
            // reserved, so never a name, wherever they are; a join hint is the one exception
            (TSQL_WRITES.contains(&word) && !(word == "MERGE" && w.any(i + 1, &["JOIN", "UNION"]))) || TSQL_STATEMENTS.contains(&word) || TSQL_PAIRS.iter().any(|(a, b)| word == *a && w.is(i + 1, b))
        } else {
            STATEMENTS.contains(&word) && !after_dot
        };
        if writes {
            return refuse(i);
        }
        // a function can be quoted
        if w.is(i + 1, "(") {
            let name = w.tokens[i].1.trim_matches(['[', ']', '"', '`']);
            if outside(dialect).iter().any(|f| name.starts_with(f)) || (dialect == Dialect::DuckDb && (name.ends_with("_SCAN") || name.ends_with("_QUERY"))) {
                return refuse(i);
            }
        }
        match dialect {
            // `server.database.schema.table`, where the parts between can be empty
            Dialect::TSql if !after_dot && w.is_name(i) => {
                let (mut j, mut dots) = (i + 1, 0);
                while j < len && (dots_at(j) > 0 || (dots_at(j - 1) > 0 && w.is_name(j))) {
                    dots += dots_at(j);
                    j += 1;
                }
                if dots > 2 {
                    return Err("A name with four parts can reach another server. Use an alias, or at most three parts.".into());
                }
            }
            // a name spelled with escapes says something else than it reads
            Dialect::Postgres if word == "U" && w.is(i + 1, "&") && matches!(w.kind(i + 2), Some(TokenKind::QuotedIdentifier)) => return Err("Write names without U& escapes.".into()),
            // a file as a table
            Dialect::DuckDb if w.any(i, &["FROM", "JOIN"]) && w.kind(i + 1) == Some(TokenKind::String) => return Err("A file can't be read here, only the database's tables.".into()),
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asks(dialect: Dialect, scripts: &[&str]) {
        for s in scripts {
            assert!(first_write(s, dialect).is_some(), "{dialect:?} should ask: {s:?}");
        }
    }
    fn runs(dialect: Dialect, scripts: &[&str]) {
        for s in scripts {
            assert_eq!(first_write(s, dialect), None, "{dialect:?} should run: {s:?}");
        }
    }

    #[test]
    fn tsql_writes_ask() {
        asks(Dialect::TSql, &[
            "INSERT INTO t VALUES (1)", "insert t select 1", "UPDATE t SET a = 1", "DELETE\nFROM t", "delete\tt", "DELETE\r\nFROM t", "DELETE/**/FROM t", "DELETE\u{a0}FROM\u{a0}t", "MERGE t USING s ON 1=1 WHEN MATCHED THEN DELETE;",
            "SELECT * INTO dbo.copy FROM t", "SELECT 1 a INTO [copy]", "SELECT 1 a INTO ##shared",
            "sp_rename 'a', 'b'", "dbo.usp_Load", "[dbo].[usp_Load] 1", "-- go\nsp_who", "SELECT 1\nGO\nsp_rename 'a', 'b'", "EXEC sp_who", "DECLARE @p sysname = 'x'; EXEC @p",
            "SELECT 1 DELETE FROM t", "SELECT 1DELETE FROM t", "SELECT 1 EXEC('DROP TABLE t')", "WITH c AS (SELECT 1 a) DELETE FROM c", "IF 1 = 1 DROP TABLE t", "BEGIN TRY UPDATE t SET a = 1 END TRY BEGIN CATCH END CATCH",
            "BACKUP DATABASE d TO DISK = 'x'", "RESTORE DATABASE d FROM DISK = 'x'", "DBCC CHECKDB", "TRUNCATE TABLE t", "KILL 55", "SHUTDOWN", "DISABLE TRIGGER x ON t", "GRANT SELECT ON t TO u",
            "SELECT NEXT VALUE FOR s", "BULK INSERT t FROM 'x'", "COPY INTO t FROM 'x'", "SELECT 'it''s' DROP TABLE t", "/* /* a */ b */ DROP TABLE t", "-- a\rDROP TABLE t",
            "DROP TABLE #a, dbo.b", "INSERT #t EXEC dbo.p", "DELETE #t OUTPUT deleted.* INTO dbo.log", "UPDATE STATISTICS t", "CREATE INDEX i ON t (a)",
        ]);
    }

    #[test]
    fn tsql_reads_run() {
        runs(Dialect::TSql, &[
            "", "-- DELETE FROM t", "/* DROP TABLE t */ SELECT 1", "SELECT 'delete from t', N'drop table t'", "SELECT [delete], \"update\" FROM [insert into]", "SELECT last_update, is_deleted FROM t",
            ";WITH c AS (SELECT 1 a) SELECT * FROM c", "DECLARE @a int = 1; SET @a = 2; SELECT @a", "USE master\nGO\nSELECT 1\nGO 5", "SELECT * FROM a INNER MERGE JOIN b ON 1 = 1 OPTION (MERGE JOIN)", "SELECT * FROM t WITH (UPDLOCK)",
            "SELECT 1 a INTO #t; CREATE INDEX i ON #t (a); INSERT INTO #t VALUES (2); UPDATE #t SET a = 3; DELETE FROM #t; DROP TABLE IF EXISTS #t", "DECLARE @t TABLE (a int); INSERT @t SELECT 1; SELECT * FROM @t",
            "again: PRINT 'x'", "SET NOCOUNT ON", "BEGIN TRAN; SELECT 1; ROLLBACK", "FETCH NEXT FROM c INTO @a",
        ]);
    }

    #[test]
    fn postgres_writes_ask() {
        asks(Dialect::Postgres, &[
            "INSERT INTO t VALUES (1)", "DELETE\nFROM t", "delete\tfrom t", "UPDATE t SET a = 1", "SELECT * INTO copy FROM t", "CREATE TABLE t (a int)", "DROP TABLE t", "TRUNCATE t",
            "CALL p()", "DO $$ BEGIN DELETE FROM t; END $$", "COPY t FROM STDIN", "COPY (SELECT 1) TO '/tmp/x'", "VACUUM", "REFRESH MATERIALIZED VIEW v", "LOCK TABLE t", "GRANT SELECT ON t TO u",
            "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d", "WITH d AS (SELECT 1) INSERT INTO t SELECT * FROM d", "WITH u AS (UPDATE t SET a = 1 RETURNING *) SELECT * FROM u", "WITH u AS (UPDATE ONLY \"t\" SET a = 1 RETURNING *) SELECT 1",
            "EXPLAIN ANALYZE DELETE FROM t", "EXPLAIN (ANALYZE, BUFFERS) UPDATE t SET a = 1", "EXPLAIN ANALYZE CREATE TABLE x AS SELECT 1", "PREPARE p AS DELETE FROM t", "EXECUTE p",
            "SELECT nextval('s')", "SELECT pg_terminate_backend(1)",
            "SELECT E'\\''; DROP TABLE t --'", "SELECT e'a\\\\'; DROP TABLE t", "SELECT a[length(']')]; DROP TABLE t --'", "SELECT $a$ ; $a$; DROP TABLE t", "SELECT 1 AS a$x$; DROP TABLE t --$x$",
        ]);
    }

    #[test]
    fn postgres_reads_run() {
        runs(Dialect::Postgres, &[
            "", ";;", "SELECT 'DELETE FROM t'", "-- DROP TABLE t\nSELECT 1", "/* /* DROP */ DELETE FROM t */ SELECT 1", "SELECT $$ DELETE FROM t $$", "SELECT E'\\'; DROP TABLE t --'", "SELECT \"delete\", t.update, t.delete FROM t", "SELECT * FROM t FOR UPDATE",
            "SELECT * FROM t FOR NO KEY UPDATE", "SELECT update, a FROM t", "WITH c AS (SELECT 1) SELECT * FROM c", "EXPLAIN DELETE FROM t", "EXPLAIN ANALYZE SELECT 1", "TABLE t", "VALUES (1)", "SHOW ALL", "SET search_path = x", "BEGIN; SELECT 1; ROLLBACK",
            "CREATE TEMP TABLE x AS SELECT 1", "SELECT 1 AS a INTO TEMP x", "SELECT 'C:\\'; SELECT 1",
        ]);
    }

    #[test]
    fn file_engines() {
        asks(Dialect::Sqlite, &["DELETE FROM t", "REPLACE INTO t VALUES (1)", "WITH c AS (SELECT 1) REPLACE INTO t SELECT * FROM c", "PRAGMA user_version = 5", "VACUUM", "/* /* */ DROP TABLE t", "SELECT 1 AS `it's`; DROP TABLE t"]);
        runs(Dialect::Sqlite, &["SELECT 1", "PRAGMA table_info(t)", "EXPLAIN QUERY PLAN DELETE FROM t", "SELECT replace(a, 'x', 'y') FROM t"]);
        asks(Dialect::DuckDb, &["COPY t TO 'x.csv'", "CREATE TABLE t AS SELECT 1", "INSERT INTO t VALUES (1)", "INSTALL httpfs", "EXPORT DATABASE 'x'"]);
        runs(Dialect::DuckDb, &["FROM t", "SUMMARIZE t", "SELECT [1, 2][1]", "DESCRIBE t"]);
    }

    #[test]
    fn an_agent_reads() {
        for (dialect, scripts) in [
            (Dialect::TSql, &[
                "SELECT 1", "select 1;", "WITH c AS (SELECT 1 a) SELECT * FROM c;", "(SELECT 1 a) UNION (SELECT 2)", "-- why\nSELECT 'DROP TABLE t; DELETE', [delete], \"update\" FROM [insert].[into]",
                "SELECT TOP 5 * FROM db.dbo.t WITH (NOLOCK) ORDER BY 1", "SELECT * FROM t ORDER BY a OFFSET 5 ROWS FETCH NEXT 5 ROWS ONLY", "SELECT CASE WHEN a = 1 THEN 2 END FROM a INNER MERGE JOIN b ON 1 = 1 OPTION (MERGE JOIN, HASH JOIN)",
                "SELECT dbo.t.a FROM db..t", "SELECT last_update, is_deleted FROM t", "SELECT * FROM t CROSS APPLY OPENJSON(t.j)", "SELECT a.b.value('(/x)[1]', 'int') FROM a", "SELECT 1.5, .5, t.a FROM t",
            ][..]),
            (Dialect::Postgres, &["SELECT t.update, 'delete' FROM t", "WITH c AS (SELECT 1) SELECT * FROM c", "SELECT $$ DROP TABLE t; $$", "SELECT E'\\'; DROP TABLE t --'", "SELECT count(*) FROM pg_stat_activity", "SELECT u & 1 FROM t"][..]),
            (Dialect::Sqlite, &["SELECT replace(a, 'x', 'y') FROM t", "SELECT `drop` FROM t"][..]),
            (Dialect::DuckDb, &["SELECT [1, 2][1] FROM t", "SELECT 'x.csv', a FROM t"][..]),
        ] {
            for s in scripts {
                assert_eq!(agent_may_run(s, dialect), Ok(()), "{dialect:?}: {s:?}");
            }
        }
    }

    #[test]
    fn an_agent_does_nothing_else() {
        for (dialect, scripts) in [
            (Dialect::TSql, &[
                "", ";", "-- nothing", "DELETE FROM t", "SELECT 1; SELECT 2", "SELECT 1; DROP TABLE t", "SELECT 1\nGO\nDROP TABLE t", "SELECT 1\nGO", "SELECT 1\nGO 5", "SELECT 1 DELETE\nFROM t", "SELECT 1DELETE FROM t", "SELECT 1 EXEC sp_who", "SELECT 1 EXEC('x')", "SELECT 1 COMMIT",
                "SELECT 1 COMMIT DROP TABLE t", "SELECT 1 ROLLBACK", "SELECT 1 BEGIN TRAN", "SELECT 1 SET IMPLICIT_TRANSACTIONS OFF", "SELECT 1 USE master", "SELECT 1 IF 1 = 1 PRINT 'x'", "SELECT 1 WAITFOR DELAY '1:00'", "SELECT * INTO x FROM t", "SELECT * INTO #x FROM t",
                "SELECT 1 a INTO [copy]", "WITH c AS (SELECT 1 a) DELETE FROM c", "WITH c AS (SELECT 1 a) MERGE t USING c ON 1 = 1 WHEN MATCHED THEN DELETE;", "SELECT NEXT VALUE FOR s", "SELECT * FROM OPENROWSET('x', 'y', 'z')", "SELECT * FROM OPENROWSET(BULK 'c:\\x', SINGLE_CLOB) a",
                "SELECT * FROM OPENQUERY(srv, 'DELETE t')", "SELECT * FROM srv.db.dbo.t", "SELECT * FROM srv...t", "SELECT * FROM [srv].[db].[dbo].[t]", "SELECT * FROM srv . db . dbo . t", "SELECT * FROM sys.fn_trace_gettable('x', 1)", "SELECT * FROM sys.[fn_xe_file_target_read_file]('x', null, null, null)",
                "SELECT * FROM t WITH (TABLOCKX)", "sp_who", "dbo.p", "DECLARE @a int; SELECT @a", "DISABLE TRIGGER a ON t", "SELECT 1 a DISABLE TRIGGER x ON t", "/* SELECT */ DROP TABLE t", "/* /* */ SELECT 1 */ DROP TABLE t", "SELECT 'it''s' DROP TABLE t", "-- a\rDROP TABLE t", "SELECT 1 KILL 55",
                "SELECT 1 SHUTDOWN", "SELECT 1 BACKUP DATABASE d TO DISK = 'x'", "SELECT 1 REVERT", "SELECT 1 DBCC CHECKDB",
            ][..]),
            (Dialect::Postgres, &[
                "WITH d AS (DELETE FROM t RETURNING *) SELECT * FROM d", "SELECT * INTO x FROM t", "SELECT 1; COMMIT; DROP TABLE t", "SELECT * FROM t FOR UPDATE", "SELECT pg_sleep(100)", "SELECT \"pg_sleep\"(100)", "SELECT pg_catalog.pg_read_file('x')", "SELECT U&\"\\0070g_sleep\"(100)",
                "SELECT dblink_exec('x', 'y')", "SELECT query_to_xml('DELETE FROM t', true, true, '')", "SELECT set_config('transaction_read_only', 'off', false)", "SELECT nextval('s')", "SELECT lo_unlink(1)", "TABLE t", "EXPLAIN ANALYZE DELETE FROM t", "SELECT E'\\''; DROP TABLE t --'",
                "SELECT $a$ ; $a$; DROP TABLE t", "DO $$ BEGIN END $$",
            ][..]),
            (Dialect::Sqlite, &["PRAGMA user_version = 5", "SELECT load_extension('x')", "WITH c AS (SELECT 1) REPLACE INTO t SELECT * FROM c", "ATTACH 'x' AS y", "SELECT writefile('x', 'y')"][..]),
            (Dialect::DuckDb, &["SELECT * FROM 'x.csv'", "SELECT * FROM read_csv('x')", "SELECT * FROM t JOIN 'x.parquet' ON true", "SELECT * FROM postgres_query('x', 'DROP TABLE t')", "SELECT * FROM query('x')", "SELECT getenv('HOME')", "FROM t", "COPY t TO 'x'"][..]),
            (Dialect::Local, &["SELECT 1"][..]),
        ] {
            for s in scripts {
                assert!(agent_may_run(s, dialect).is_err(), "{dialect:?}: {s:?}");
            }
        }
        assert_eq!(agent_may_run("SELECT 1 a Into x", Dialect::TSql).unwrap_err(), "Into can't be part of a query that only reads.");
    }

    #[test]
    fn the_preview_is_the_line() {
        let p = |s: &str| first_write(s, Dialect::TSql).unwrap();
        assert_eq!(p("SELECT 1;\n  DELETE\nFROM t"), "DELETE FROM t");
        assert_eq!(p("SELECT 1\nGO\nSELECT * INTO dbo.x\nFROM t"), "SELECT * INTO dbo.x FROM t");
        assert!(p(&format!("SELECT '{}' DROP TABLE t", "é".repeat(200))).starts_with("DROP TABLE t"));
        assert!(p(&format!("DELETE FROM t WHERE a = '{}'", "x".repeat(500))).ends_with('…'));
    }
}
