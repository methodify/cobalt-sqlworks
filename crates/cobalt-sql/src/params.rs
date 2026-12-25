//! Parameters a script uses without defining them: `@name` in T-SQL (not declared in its batch),
//! `:name` and `?` elsewhere. The editor asks for their values and [`bind`] puts them in.

use crate::batches::split_batches;
use crate::lexer::{tokenize_dialect, Dialect, Token, TokenKind};

/// One parameter of a script.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// As written: `@from`, `:from`, or `?1` for the first `?`.
    pub name: String,
}

/// The parameters `script` uses, in order of first use (each name once).
pub fn find(script: &str, dialect: Dialect) -> Vec<Param> {
    let mut out: Vec<Param> = Vec::new();
    let mut push = |name: String| {
        if !out.iter().any(|p| p.name.eq_ignore_ascii_case(&name)) {
            out.push(Param { name });
        }
    };
    match dialect {
        Dialect::TSql => {
            for b in split_batches(script) {
                for name in undeclared(&b.sql) {
                    push(name);
                }
            }
        }
        Dialect::Dax | Dialect::Spark | Dialect::Kql => {}
        _ => {
            for (_, name) in placeholders(script, dialect) {
                push(name);
            }
        }
    }
    out
}

/// The `@names` of a T-SQL batch that nothing in it declares. A batch that defines a procedure,
/// function or trigger has none: its `@names` are its own parameters.
fn undeclared(batch: &str) -> Vec<String> {
    let toks: Vec<Token> = tokenize_dialect(batch, Dialect::TSql).into_iter().filter(|t| !t.kind.is_trivia()).collect();
    let up = |t: &Token| t.text(batch).to_ascii_uppercase();
    let first: Vec<String> = toks.iter().take(4).map(up).collect();
    let defines = matches!(first.first().map(String::as_str), Some("CREATE" | "ALTER"))
        && first.iter().any(|w| matches!(w.as_str(), "PROCEDURE" | "PROC" | "FUNCTION" | "TRIGGER"));
    if defines {
        return Vec::new();
    }
    let mut declared: Vec<String> = Vec::new();
    // `EXEC p @arg = value`: a named argument, not a parameter (token indices)
    let mut named_args: Vec<usize> = Vec::new();
    let mut in_exec = false;
    let mut in_declare = false;
    let mut depth = 0usize;
    for (k, t) in toks.iter().enumerate() {
        let text = t.text(batch);
        match text {
            "(" => depth += 1,
            ")" => depth = depth.saturating_sub(1),
            ";" => {
                in_declare = false;
                in_exec = false;
            }
            _ => {}
        }
        if t.kind == TokenKind::Keyword && matches!(up(t).as_str(), "EXEC" | "EXECUTE") {
            in_exec = true;
            continue;
        }
        if in_exec && t.kind == TokenKind::Keyword && matches!(up(t).as_str(), "SELECT" | "SET" | "INSERT" | "UPDATE" | "DELETE" | "IF" | "WHILE" | "DECLARE" | "BEGIN" | "END" | "WITH" | "PRINT" | "RETURN") {
            in_exec = false;
        }
        if in_exec && t.kind == TokenKind::Variable && toks.get(k + 1).is_some_and(|n| n.text(batch) == "=") {
            named_args.push(k);
            continue;
        }
        if t.kind == TokenKind::Keyword && up(t) == "DECLARE" {
            in_declare = true;
            depth = 0;
            continue;
        }
        if t.kind == TokenKind::Keyword && depth == 0 && in_declare && matches!(up(t).as_str(), "SELECT" | "SET" | "INSERT" | "UPDATE" | "DELETE" | "IF" | "WHILE" | "EXEC" | "EXECUTE" | "BEGIN" | "WITH" | "PRINT" | "RETURN") {
            in_declare = false;
        }
        if t.kind == TokenKind::Variable && !text.starts_with("@@") && text.len() > 1 {
            // `DECLARE @a int, @b int` — a variable right after DECLARE or a top-level comma in it
            let prev = k.checked_sub(1).map(|p| &toks[p]);
            let after_declare = prev.is_some_and(|p| up(p) == "DECLARE" || (in_declare && depth == 0 && p.text(batch) == ","));
            if after_declare {
                declared.push(text.to_ascii_lowercase());
            }
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (k, t) in toks.iter().enumerate() {
        let text = t.text(batch);
        if named_args.contains(&k) {
            continue;
        }
        if t.kind == TokenKind::Variable && !text.starts_with("@@") && text.len() > 1 {
            let low = text.to_ascii_lowercase();
            if !declared.contains(&low) && !out.iter().any(|o| o.eq_ignore_ascii_case(text)) {
                out.push(text.to_string());
            }
        }
    }
    out
}

/// `:name` and `?` placeholders outside strings and comments: (byte range, name). The `?`s are
/// numbered `?1`, `?2` … in order.
fn placeholders(script: &str, dialect: Dialect) -> Vec<((usize, usize), String)> {
    let toks: Vec<Token> = tokenize_dialect(script, dialect);
    let mut out = Vec::new();
    let mut q = 0;
    for (k, t) in toks.iter().enumerate() {
        let text = t.text(script);
        if text == "?" {
            q += 1;
            out.push(((t.start, t.end), format!("?{q}")));
        } else if text == ":" {
            // `:name` right after the colon, and the colon not part of `::` or `a:b`
            let next = toks.get(k + 1).filter(|n| n.start == t.end && matches!(n.kind, TokenKind::Identifier | TokenKind::Keyword));
            let glued_before = k > 0 && toks[k - 1].end == t.start && !toks[k - 1].kind.is_trivia() && !matches!(toks[k - 1].text(script), "(" | "," | "=");
            if let (Some(n), false) = (next, glued_before) {
                out.push(((t.start, n.end), format!(":{}", n.text(script))));
            }
        }
    }
    out
}

/// `script` with each parameter's value put in. A value of `None` or an empty string is NULL.
/// T-SQL: one `DECLARE` per batch that uses parameters, on the batch's first line (line numbers
/// stay the same), the type taken from the value. Other dialects: the literal replaces the
/// placeholder.
pub fn bind(script: &str, dialect: Dialect, values: &[(String, Option<String>)]) -> String {
    let value_of = |name: &str| values.iter().find(|(n, _)| n.eq_ignore_ascii_case(name)).and_then(|(_, v)| v.clone()).filter(|v| !v.is_empty());
    match dialect {
        Dialect::TSql => {
            let mut out = String::with_capacity(script.len() + 64);
            let mut last = 0;
            for b in split_batches(script) {
                let names = undeclared(&b.sql);
                if names.is_empty() {
                    continue;
                }
                let decls: Vec<String> = names
                    .iter()
                    .map(|n| match value_of(n) {
                        Some(v) => {
                            let (ty, lit) = tsql_typed(&v);
                            format!("{n} {ty} = {lit}")
                        }
                        None => format!("{n} sql_variant = NULL"),
                    })
                    .collect();
                out.push_str(&script[last..b.start_offset]);
                out.push_str(&format!("DECLARE {}; ", decls.join(", ")));
                last = b.start_offset;
            }
            out.push_str(&script[last..]);
            out
        }
        Dialect::Dax | Dialect::Spark | Dialect::Kql => script.to_string(),
        _ => {
            let mut out = String::with_capacity(script.len());
            let mut last = 0;
            for ((s, e), name) in placeholders(script, dialect) {
                out.push_str(&script[last..s]);
                out.push_str(&match value_of(&name) {
                    Some(v) => plain_literal(&v),
                    None => "NULL".into(),
                });
                last = e;
            }
            out.push_str(&script[last..]);
            out
        }
    }
}

/// A T-SQL type and literal for a typed-in value: whole numbers `int` / `bigint`, decimals
/// `decimal`, dates and times `date` / `datetime2`, everything else `nvarchar` (`N'…'`).
fn tsql_typed(v: &str) -> (String, String) {
    let t = v.trim();
    if let Ok(n) = t.parse::<i64>() {
        let ty = if i32::try_from(n).is_ok() { "int" } else { "bigint" };
        return (ty.into(), t.to_string());
    }
    if is_decimal(t) {
        let digits = t.trim_start_matches(['-', '+']);
        let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
        let scale = frac.len().min(18);
        let precision = (int.len() + scale).clamp(scale.max(1), 38);
        return (format!("decimal({precision}, {scale})"), t.to_string());
    }
    if looks_like_date(t) {
        let ty = if t.len() == 10 { "date" } else { "datetime2" };
        return (ty.into(), format!("'{}'", t.replace('\'', "''")));
    }
    let len = v.chars().count().max(1);
    let ty = if len > 4000 { "nvarchar(max)".to_string() } else { format!("nvarchar({len})") };
    (ty, format!("N'{}'", v.replace('\'', "''")))
}

/// A number stays bare; anything else is quoted.
fn plain_literal(v: &str) -> String {
    let t = v.trim();
    if t.parse::<i64>().is_ok() || is_decimal(t) {
        t.to_string()
    } else {
        format!("'{}'", v.replace('\'', "''"))
    }
}

fn is_decimal(t: &str) -> bool {
    let d = t.strip_prefix(['-', '+']).unwrap_or(t);
    let mut parts = d.splitn(2, '.');
    let (a, b) = (parts.next().unwrap_or(""), parts.next());
    b.is_some() && !(a.is_empty() && b == Some("")) && a.chars().all(|c| c.is_ascii_digit()) && b.unwrap_or("").chars().all(|c| c.is_ascii_digit())
}

/// `2024-01-31`, optionally followed by a time (`T` or a space).
fn looks_like_date(t: &str) -> bool {
    let b = t.as_bytes();
    b.len() >= 10
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[4] == b'-'
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7] == b'-'
        && b[8..10].iter().all(u8::is_ascii_digit)
        && (b.len() == 10 || ((b[10] == b'T' || b[10] == b' ') && b.len() >= 16 && b[11..13].iter().all(u8::is_ascii_digit) && b[13] == b':'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(s: &str, d: Dialect) -> Vec<String> {
        find(s, d).into_iter().map(|p| p.name).collect()
    }

    #[test]
    fn tsql_undeclared_variables_per_batch() {
        assert_eq!(names("SELECT * FROM t WHERE a = @from AND b < @To AND c = @from", Dialect::TSql), vec!["@from", "@To"]);
        assert_eq!(names("DECLARE @x int = 1, @y int; SELECT @x, @y, @z", Dialect::TSql), vec!["@z"]);
        assert_eq!(names("DECLARE @t TABLE (a int); INSERT @t SELECT @n", Dialect::TSql), vec!["@n"]);
        // a declaration in another batch doesn't count
        assert_eq!(names("DECLARE @x int = 1\nGO\nSELECT @x", Dialect::TSql), vec!["@x"]);
        // system values, strings and procedure bodies are not parameters
        assert!(names("SELECT @@ROWCOUNT, '@notme' -- @nor_me", Dialect::TSql).is_empty());
        assert!(names("CREATE PROCEDURE p @a int AS SELECT @a", Dialect::TSql).is_empty());
        assert!(names("CREATE OR ALTER PROC p @a int AS SELECT @a", Dialect::TSql).is_empty());
        // named arguments of EXEC aren't, their values may be
        assert_eq!(names("EXEC dbo.p @CustomerId = 5, @From = @start; SELECT @x = 1", Dialect::TSql), vec!["@start", "@x"]);
        assert_eq!(names("EXECUTE sp_executesql N'SELECT @a', N'@a int', @a = @v", Dialect::TSql), vec!["@v"]);
    }

    #[test]
    fn colon_and_question_placeholders() {
        assert_eq!(names("SELECT * FROM t WHERE a = :from AND b = ? AND c = ?", Dialect::Postgres), vec![":from", "?1", "?2"]);
        // casts, strings and comments are not placeholders
        assert!(names("SELECT x::int, 'a:b ?', y FROM t -- :c ?", Dialect::Postgres).is_empty());
        assert_eq!(names("SELECT * FROM t WHERE id = :id", Dialect::Sqlite), vec![":id"]);
        assert!(names("EVALUATE t", Dialect::Dax).is_empty());
    }

    #[test]
    fn bind_tsql_declares_on_the_first_line() {
        let v = vec![("@from".to_string(), Some("2024-01-01".to_string())), ("@n".to_string(), Some("5".to_string())), ("@name".to_string(), Some("O'Neil".to_string()))];
        let out = bind("SELECT * FROM t\nWHERE d >= @from AND n = @n AND nm = @name AND x = @missing", Dialect::TSql, &v);
        assert_eq!(out, "DECLARE @from date = '2024-01-01', @n int = 5, @name nvarchar(6) = N'O''Neil', @missing sql_variant = NULL; SELECT * FROM t\nWHERE d >= @from AND n = @n AND nm = @name AND x = @missing");
        // each batch gets its own, and a batch without parameters is left alone
        let out = bind("SELECT 1\nGO\nSELECT @a", Dialect::TSql, &[("@a".into(), Some("1.50".into()))]);
        assert_eq!(out, "SELECT 1\nGO\nDECLARE @a decimal(3, 2) = 1.50; SELECT @a");
        assert_eq!(bind("SELECT 1", Dialect::TSql, &[]), "SELECT 1");
    }

    #[test]
    fn bind_other_dialects_substitutes_literals() {
        let v = vec![(":from".to_string(), Some("2024-01-01".to_string())), ("?1".to_string(), Some("42".to_string())), ("?2".to_string(), None)];
        assert_eq!(bind("SELECT * FROM t WHERE d >= :from AND a = ? AND b = ?", Dialect::Postgres, &v), "SELECT * FROM t WHERE d >= '2024-01-01' AND a = 42 AND b = NULL");
    }

    #[test]
    fn typed_values() {
        assert_eq!(tsql_typed("3000000000").0, "bigint");
        assert_eq!(tsql_typed("-2.5"), ("decimal(2, 1)".into(), "-2.5".into()));
        assert_eq!(tsql_typed("2024-01-02T10:00:00").0, "datetime2");
        assert_eq!(tsql_typed("abc").0, "nvarchar(3)");
        assert_eq!(tsql_typed(".").0, "nvarchar(1)");
    }
}
