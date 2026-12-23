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
    fn the_preview_is_the_line() {
        let p = |s: &str| first_write(s, Dialect::TSql).unwrap();
        assert_eq!(p("SELECT 1;\n  DELETE\nFROM t"), "DELETE FROM t");
        assert_eq!(p("SELECT 1\nGO\nSELECT * INTO dbo.x\nFROM t"), "SELECT * INTO dbo.x FROM t");
        assert!(p(&format!("SELECT '{}' DROP TABLE t", "é".repeat(200))).starts_with("DROP TABLE t"));
        assert!(p(&format!("DELETE FROM t WHERE a = '{}'", "x".repeat(500))).ends_with('…'));
    }
}
