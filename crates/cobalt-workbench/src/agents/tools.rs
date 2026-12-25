//! What each tool does. Every answer is text for the agent; an `Err` is one it can act on.

use super::run::{self, with_session, Limits, Rows};
use super::{Allowed, Inner, Outcome, Proposal, ProposalState};
use cobalt_core::*;
use cobalt_driver::ScriptKind;
use cobalt_store::{HistoryStatus, NewHistoryEntry};
use serde_json::{Map, Value};
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::{Duration, Instant};

type Args = Map<String, Value>;

/// The most names in one list.
const MAX_OBJECTS: usize = 500;

fn text<'a>(args: &'a Args, key: &str) -> Option<&'a str> {
    args.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
}

fn need<'a>(args: &'a Args, key: &str) -> Result<&'a str, String> {
    text(args, key).ok_or_else(|| format!("The argument {key} is missing."))
}

/// The start of a connection's id: a name can be used twice.
fn short_id(p: &ConnectionProfile) -> String {
    p.id.to_string().chars().take(8).collect()
}

/// The allowed connection `wanted` names. Others don't exist, as far as an agent can tell.
fn connection(inner: &Inner, wanted: &str) -> Result<Allowed, String> {
    let rules = inner.rules.read();
    let by_id = rules.allowed.iter().find(|a| short_id(&a.profile).eq_ignore_ascii_case(wanted));
    let mut named = rules.allowed.iter().filter(|a| a.profile.display_name().eq_ignore_ascii_case(wanted));
    match (by_id, named.next(), named.next()) {
        (Some(a), _, _) | (None, Some(a), None) => Ok(a.clone()),
        (None, Some(_), Some(_)) => Err(format!("More than one connection is named {wanted}. Use the id from list_connections.")),
        (None, None, _) => Err(format!("There is no connection named {wanted}. list_connections shows the ones the user allowed.")),
    }
}

/// One line of `s`, for a list.
fn line(s: &str) -> String {
    let one: String = s.split_whitespace().collect::<Vec<_>>().join(" ");
    match one.char_indices().nth(300) {
        Some((i, _)) => format!("{}…", &one[..i]),
        None => one,
    }
}

fn cut(mut s: String, max: usize) -> String {
    if let Some((i, _)) = s.char_indices().nth(max) {
        s.truncate(i);
        s.push_str("\n… The rest is cut: it passes the limit in Settings > Agents.");
    }
    s
}

/// Carry out one tool call, and note it for the user.
pub(super) async fn call(inner: &Arc<Inner>, agent: &str, tool: &str, args: &Args) -> Result<String, String> {
    let what = line(text(args, "sql").or(text(args, "script")).or(text(args, "name")).or(text(args, "filter")).unwrap_or(""));
    let mut note = Note { inner, id: inner.begin(agent, tool, text(args, "connection").unwrap_or(""), &what), outcome: Outcome::Failed("Stopped".into()) };
    let r = match tool {
        "list_connections" => Ok(list_connections(inner)),
        "list_objects" => list_objects(inner, args).await,
        "describe_object" => describe_object(inner, args).await,
        "query" => query(inner, agent, args, &mut note).await,
        "explain" => explain(inner, args, &mut note).await,
        "propose_script" => propose_script(inner, agent, args, &mut note),
        "proposal_status" => proposal_status(inner, args).await,
        _ => Err(format!("Cobalt has no tool named {tool}. Restart the agent's connection to it.")),
    };
    match &r {
        Ok(_) if matches!(note.outcome, Outcome::Done(_)) => {}
        Ok(_) => note.outcome = Outcome::Done(String::new()),
        Err(_) if matches!(note.outcome, Outcome::Refused(_)) => {}
        Err(e) => note.outcome = Outcome::Failed(line(e)),
    }
    r
}

/// Records the outcome when the call ends, also when it is dropped.
struct Note<'a> {
    inner: &'a Inner,
    id: u64,
    outcome: Outcome,
}

impl Drop for Note<'_> {
    fn drop(&mut self) {
        self.inner.end(self.id, self.outcome.clone());
    }
}

fn list_connections(inner: &Inner) -> String {
    let rules = inner.rules.read();
    if rules.allowed.is_empty() {
        return "The user hasn't allowed any connection yet. Ask them to turn on Let coding agents query this connection, in a connection's settings in Cobalt.".into();
    }
    let list: Vec<Value> = rules
        .allowed
        .iter()
        .map(|a| {
            let p = &a.profile;
            let mut v = serde_json::json!({ "name": p.display_name(), "id": short_id(p), "engine": engine_name(p) });
            if let (Some(d), false) = (&p.database, p.is_file()) {
                v["database"] = d.as_str().into();
            }
            // known once a session is open
            if let Some(version) = inner.sessions.lock().get(&p.id).and_then(|s| s.try_lock().ok()?.as_ref().map(|l| l.conn.engine().short_label())) {
                v["engine"] = version.into();
            }
            v
        })
        .collect();
    serde_json::to_string_pretty(&list).unwrap_or_default()
}

fn engine_name(p: &ConnectionProfile) -> &'static str {
    match p.engine {
        EngineFamily::Tds if p.looks_like_fabric() => "Microsoft Fabric (T-SQL)",
        EngineFamily::Tds if p.looks_like_azure() => "Azure SQL",
        e => e.label(),
    }
}

fn timeout(inner: &Inner) -> Duration {
    Duration::from_secs(inner.rules.read().settings.timeout_secs.max(1).into())
}

fn kind_name(k: ObjectKind) -> &'static str {
    match k {
        ObjectKind::Table => "table",
        ObjectKind::View => "view",
        ObjectKind::Procedure => "procedure",
        ObjectKind::ScalarFunction | ObjectKind::TableFunction | ObjectKind::AggregateFunction => "function",
        ObjectKind::Synonym => "synonym",
        ObjectKind::Sequence => "sequence",
        ObjectKind::TableType => "table type",
        _ => "object",
    }
}

/// Every object of the database a call names, and that database.
async fn objects(live: &mut run::Live, limit: Duration, stop: &mut tokio::sync::oneshot::Receiver<()>) -> Result<Vec<ObjectRef>, String> {
    let db = live.conn.current_database().to_string();
    run::catalog(live, limit, stop, move |c| Box::pin(async move { c.list_objects(&db).await })).await
}

async fn list_objects(inner: &Arc<Inner>, args: &Args) -> Result<String, String> {
    let a = connection(inner, need(args, "connection")?)?;
    let limit = timeout(inner);
    let mut all = with_session(inner, a, text(args, "database").map(str::to_string), Box::new(move |l, stop| Box::pin(objects(l, limit, stop)))).await?;
    let filter = text(args, "filter").map(str::to_lowercase);
    let kind = text(args, "kind");
    all.retain(|o| {
        let k = kind_name(o.kind);
        (match kind {
            Some(want) => k == want,
            None => matches!(k, "table" | "view" | "procedure" | "function"),
        }) && filter.as_ref().is_none_or(|f| o.qualified().to_lowercase().contains(f))
    });
    all.sort_by_key(|o| (kind_name(o.kind) != "table", kind_name(o.kind), o.qualified().to_lowercase()));
    if all.is_empty() {
        return Ok("Nothing matches.".into());
    }
    let mut out = String::new();
    for o in all.iter().take(MAX_OBJECTS) {
        let _ = writeln!(out, "{} {}", kind_name(o.kind), o.qualified());
    }
    if all.len() > MAX_OBJECTS {
        let _ = writeln!(out, "… and {} more. Use filter or kind.", all.len() - MAX_OBJECTS);
    }
    Ok(cut(out, inner.rules.read().settings.max_chars as usize))
}

/// `[a].[b]`, `"a"."b"` and `a.b` as they are stored. A dot inside quotes belongs to the name.
fn parts(name: &str) -> Vec<String> {
    let (mut out, mut cur, mut close) = (Vec::new(), String::new(), None);
    let mut it = name.chars().peekable();
    while let Some(c) = it.next() {
        match close {
            Some(q) if c == q => {
                if it.peek() == Some(&q) {
                    it.next();
                    cur.push(q);
                } else {
                    close = None;
                }
            }
            Some(_) => cur.push(c),
            None => match c {
                '[' => close = Some(']'),
                '"' | '`' => close = Some(c),
                '.' => out.push(std::mem::take(&mut cur)),
                c => cur.push(c),
            },
        }
    }
    out.push(cur);
    out
}

fn find(all: &[ObjectRef], name: &str) -> Result<ObjectRef, String> {
    let p = parts(name);
    let (schema, object) = match p.as_slice() {
        [n] => (None, n),
        [.., s, n] => (Some(s), n),
        [] => (None, &p[0]),
    };
    let hits: Vec<&ObjectRef> = all.iter().filter(|o| o.name.eq_ignore_ascii_case(object) && schema.is_none_or(|s| s.is_empty() || o.schema.is_empty() || o.schema.eq_ignore_ascii_case(s))).collect();
    // the same letters in another case are another object on some servers
    let exact: Vec<&&ObjectRef> = hits.iter().filter(|o| &o.name == object && schema.is_none_or(|s| &o.schema == s)).collect();
    match (hits.as_slice(), exact.as_slice()) {
        ([one], _) => Ok((*one).clone()),
        (_, [one]) => Ok((**one).clone()),
        ([], _) => Err(format!("There is no object named {name}. list_objects shows the names.")),
        (many, _) => Err(format!("More than one object is named {name}: {}.", many.iter().map(|o| o.qualified()).collect::<Vec<_>>().join(", "))),
    }
}

struct Description {
    object: ObjectRef,
    columns: Vec<ColumnInfo>,
    parameters: Vec<ParameterInfo>,
    keys: Vec<KeyInfo>,
    indexes: Vec<IndexInfo>,
    definition: Option<String>,
}

async fn describe_object(inner: &Arc<Inner>, args: &Args) -> Result<String, String> {
    let a = connection(inner, need(args, "connection")?)?;
    let name = need(args, "name")?.to_string();
    let limit = timeout(inner);
    let d = with_session(
        inner,
        a,
        text(args, "database").map(str::to_string),
        Box::new(move |l, stop| {
            Box::pin(async move {
                let object = find(&objects(l, limit, stop).await?, &name)?;
                run::catalog(l, limit, stop, move |c| {
                    Box::pin(async move {
                        let mut d = Description { object, columns: vec![], parameters: vec![], keys: vec![], indexes: vec![], definition: None };
                        let o = &d.object;
                        match o.kind {
                            ObjectKind::Table | ObjectKind::View => {
                                d.columns = c.list_columns(o).await?;
                                // not every engine has these for every kind of object
                                d.keys = c.list_keys(o).await.unwrap_or_default();
                                d.indexes = c.list_indexes(o).await.unwrap_or_default();
                            }
                            _ => d.parameters = c.list_parameters(o).await.unwrap_or_default(),
                        }
                        if o.kind != ObjectKind::Table {
                            d.definition = c.script(o, ScriptKind::Create).await.ok();
                        }
                        Ok(d)
                    })
                })
                .await
            })
        }),
    )
    .await?;
    Ok(cut(describe(&d), inner.rules.read().settings.max_chars as usize))
}

fn describe(d: &Description) -> String {
    let mut out = format!("{} {}\n", kind_name(d.object.kind), d.object.qualified());
    if !d.columns.is_empty() {
        out.push_str("\nColumns:\n");
    }
    for c in &d.columns {
        let _ = write!(out, "  {} {}", c.name, c.type_label());
        for (on, word) in [(c.in_primary_key, "primary key"), (c.is_identity, "identity"), (c.is_computed, "computed")] {
            if on {
                let _ = write!(out, ", {word}");
            }
        }
        if let Some(def) = &c.default_definition {
            let _ = write!(out, ", default {}", line(def));
        }
        out.push('\n');
    }
    if !d.parameters.is_empty() {
        out.push_str("\nParameters:\n");
    }
    for p in &d.parameters {
        let _ = writeln!(out, "  {} {}{}{}", p.name, p.sql_type, if p.is_output { ", output" } else { "" }, if p.has_default { ", has a default" } else { "" });
    }
    if !d.keys.is_empty() {
        out.push_str("\nKeys and constraints:\n");
    }
    for k in &d.keys {
        let kind = match k.kind {
            KeyKind::PrimaryKey => "primary key",
            KeyKind::Unique => "unique",
            KeyKind::ForeignKey => "foreign key",
            KeyKind::Check => "check",
            KeyKind::Default => "default",
        };
        let _ = write!(out, "  {} {kind} ({})", k.name, k.columns.join(", "));
        if let Some((t, cols)) = &k.references {
            let _ = write!(out, " references {} ({})", t.qualified(), cols.join(", "));
        }
        if let Some(def) = &k.definition {
            let _ = write!(out, " {}", line(def));
        }
        out.push('\n');
    }
    if !d.indexes.is_empty() {
        out.push_str("\nIndexes:\n");
    }
    for i in &d.indexes {
        let keys = i.key_columns.iter().map(|(c, desc)| if *desc { format!("{c} desc") } else { c.clone() }).collect::<Vec<_>>().join(", ");
        let _ = write!(out, "  {} {}{} ({keys})", i.name, if i.is_unique { "unique " } else { "" }, i.index_type.to_lowercase());
        if !i.included_columns.is_empty() {
            let _ = write!(out, " include ({})", i.included_columns.join(", "));
        }
        if let Some(f) = &i.filter {
            let _ = write!(out, " where {}", line(f));
        }
        out.push('\n');
    }
    if let Some(def) = &d.definition {
        let _ = write!(out, "\nDefinition:\n{}\n", def.trim());
    }
    out
}

/// Rows as JSON, one to a line. `max_rows` is the most the agent can ask for.
pub(super) fn rows_text(columns: &[ColumnInfo], a: &Rows, limits: &Limits, max_rows: usize, messages: &[ServerMessage]) -> String {
    let columns: Vec<Value> = columns.iter().map(|c| serde_json::json!({ "name": c.name, "type": c.sql_type.to_string() })).collect();
    let mut out = format!("{{\"columns\":{},\n\"rows\":[", Value::from(columns));
    for (i, r) in a.rows.iter().enumerate() {
        out.push_str(if i == 0 { "\n" } else { ",\n" });
        out.push_str(r);
    }
    let _ = write!(out, "],\n\"row_count\":{}", a.rows.len());
    let mut notes = Vec::new();
    if let Some(c) = &a.cut {
        notes.push(c.clone());
        if a.rows.len() == limits.rows && limits.rows < max_rows {
            notes.push(format!("max_rows can be up to {max_rows}."));
        }
    }
    if a.cells_cut {
        notes.push(format!("Values longer than {} characters end in …", limits.cell_chars));
    }
    if !notes.is_empty() {
        let _ = write!(out, ",\n\"cut\":{}", Value::from(notes.join(" ")));
    }
    if !messages.is_empty() {
        let _ = write!(out, ",\n\"messages\":{}", Value::from(messages.iter().take(20).map(|m| Value::from(line(&m.message))).collect::<Vec<_>>()));
    }
    out.push('}');
    out
}

fn propose_script(inner: &Inner, agent: &str, args: &Args, note: &mut Note<'_>) -> Result<String, String> {
    let a = connection(inner, need(args, "connection")?)?;
    let (script, reason) = (need(args, "script")?, need(args, "reason")?);
    // shown in a bar above the editor
    let reason: String = reason.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(500).collect();
    let id = inner.propose(Proposal::new(agent, &reason, script, a.profile.id, a.profile.display_name(), text(args, "database").map(str::to_string)))?;
    note.outcome = Outcome::Done("opened in a tab".into());
    Ok(format!("The script is open in Cobalt, with the id {id}. It runs only if the user runs it. proposal_status tells you what they decided."))
}

/// The longest one call waits: agents give up on a tool after a minute or so.
const MAX_WAIT: u64 = 50;

async fn proposal_status(inner: &Inner, args: &Args) -> Result<String, String> {
    let id = need(args, "id")?;
    let wait = args.get("wait_seconds").and_then(Value::as_u64).unwrap_or(0).min(MAX_WAIT);
    let until = Instant::now() + Duration::from_secs(wait);
    loop {
        let state = inner.proposal_state(id).ok_or("There is no proposal with this id. Cobalt forgets them when it closes.")?;
        let waiting = match state {
            ProposalState::Dismissed => return Ok("The user dismissed it. Nothing ran.".into()),
            ProposalState::Done(text) => return Ok(text),
            ProposalState::Waiting => "It waits for the user. Nothing has run.",
            ProposalState::Running => "It is running.",
        };
        if Instant::now() >= until {
            return Ok(waiting.into());
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
}

/// The connection, database, and query of a call, checked.
fn checked(inner: &Inner, args: &Args, note: &mut Note<'_>) -> Result<(Allowed, Option<String>, String), String> {
    let a = connection(inner, need(args, "connection")?)?;
    let sql = need(args, "sql")?;
    if let Err(e) = cobalt_sql::readonly::agent_may_run(sql, crate::ops::dialect_of(a.profile.engine)) {
        note.outcome = Outcome::Refused(e.clone());
        return Err(e);
    }
    Ok((a, text(args, "database").map(str::to_string), sql.to_string()))
}

async fn query(inner: &Arc<Inner>, agent: &str, args: &Args, note: &mut Note<'_>) -> Result<String, String> {
    let (a, database, sql) = checked(inner, args, note)?;
    let (settings, capture) = {
        let r = inner.rules.read();
        (r.settings.clone(), r.capture_history)
    };
    let max_rows = settings.max_rows.max(settings.rows).max(1) as usize;
    let rows = args.get("max_rows").and_then(Value::as_u64).map_or(settings.rows.max(1) as usize, |n| (n.max(1) as usize).min(max_rows));
    let limits = move || Limits { rows, chars: settings.max_chars.max(1000) as usize, cell_chars: settings.max_cell_chars.max(10) as usize, timeout: Duration::from_secs(settings.timeout_secs.max(1).into()) };
    let started = Instant::now();
    let mut history = History { inner, id: None, started, rows: None, status: HistoryStatus::Cancelled, error: None };
    if capture {
        let mut e = NewHistoryEntry::new(a.profile.display_name(), sql.clone());
        e.profile_id = Some(a.profile.id);
        e.database = database.clone().or_else(|| a.profile.database.clone());
        e.agent = Some(agent.to_string());
        history.id = inner.store.add_history(&e).ok();
    }
    let l = limits();
    let r = with_session(inner, a, database, Box::new(move |live, stop| Box::pin(async move { run::read(live, &sql, PlanMode::None, &l, stop).await }))).await;
    match r {
        Ok(answer) => {
            let n = answer.rows.rows.len();
            note.outcome = Outcome::Done(format!("{n} row{}{}", if n == 1 { "" } else { "s" }, if answer.rows.cut.is_some() { ", cut" } else { "" }));
            (history.rows, history.status) = (Some(n as u64), HistoryStatus::Success);
            Ok(rows_text(&answer.columns, &answer.rows, &limits(), max_rows, &answer.messages))
        }
        Err(e) => {
            (history.error, history.status) = (Some(e.clone()), HistoryStatus::Error);
            Err(e)
        }
    }
}

/// Closes the history entry when the query ends, also when it is dropped.
struct History<'a> {
    inner: &'a Inner,
    id: Option<i64>,
    started: Instant,
    rows: Option<u64>,
    status: HistoryStatus,
    error: Option<String>,
}

impl Drop for History<'_> {
    fn drop(&mut self) {
        if let Some(id) = self.id {
            let _ = self.inner.store.finish_history(id, chrono::Utc::now(), Some(self.started.elapsed().as_millis() as u64), self.rows, self.status, self.error.as_deref());
            self.inner.history.store(true, std::sync::atomic::Ordering::Relaxed);
        }
    }
}

async fn explain(inner: &Arc<Inner>, args: &Args, note: &mut Note<'_>) -> Result<String, String> {
    let (a, database, sql) = checked(inner, args, note)?;
    // a plan is read whole: its size is limited once it is a summary
    let limits = Limits { rows: 10, chars: 64 << 20, cell_chars: 64 << 20, timeout: timeout(inner) };
    let query = sql.clone();
    let answer = with_session(inner, a, database, Box::new(move |live, stop| Box::pin(async move { run::read(live, &query, PlanMode::Estimated, &limits, stop).await }))).await?;
    let max = inner.rules.read().settings.max_chars as usize;
    let mut plan = None;
    if cobalt_driver::is_showplan_result(&answer.columns) {
        let xml = answer.rows.rows.first().and_then(|r| serde_json::from_str::<Vec<String>>(r).ok()).and_then(|mut r| r.pop()).unwrap_or_default();
        plan = Some(cobalt_plan::parse(&xml));
    }
    let mut texts = Vec::new();
    for m in &answer.messages {
        let body = m.message.split_once('\n').map_or(m.message.as_str(), |(_, b)| b);
        match m.procedure.as_deref() {
            Some("plan:postgres") => plan = Some(cobalt_plan::from_postgres_json(body, &sql)),
            Some("plan:duckdb") => plan = Some(cobalt_plan::from_duckdb_json(body, &sql)),
            Some("plan") => texts.push(body.to_string()),
            _ => {}
        }
    }
    match plan {
        Some(Ok(p)) => Ok(cut(plan_text(&p), max)),
        Some(Err(e)) => Err(format!("Cobalt couldn't read the plan: {e}")),
        None if !texts.is_empty() => Ok(cut(texts.join("\n"), max)),
        None => Err("The server returned no plan.".into()),
    }
}

fn plan_text(p: &cobalt_plan::Plan) -> String {
    let mut out = String::new();
    for s in p.all_statements().into_iter().filter(|s| s.has_plan()) {
        let i = cobalt_plan::analyze(s);
        let _ = writeln!(out, "{}\n", i.verdict);
        if !i.findings.is_empty() {
            out.push_str("Findings:\n");
        }
        for f in &i.findings {
            let _ = writeln!(out, "- {}: {} {}\n  {}", f.severity.label(), f.title, f.detail, f.fix);
            if let Some(sql) = &f.sql {
                let _ = writeln!(out, "  {}", line(sql));
            }
        }
        out.push_str("\nOperators (estimated rows, share of the cost):\n");
        for n in s.preorder() {
            let node = &s.nodes[n];
            let _ = writeln!(out, "{}{} ({} rows, {:.0}%)", "  ".repeat(s.depth(n) + 1), cobalt_plan::node_label(s, n), cobalt_plan::fmt_thousands(node.est_rows), node.cost_pct);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_read_as_the_engines_quote_them() {
        assert_eq!(parts("dbo.Orders"), ["dbo", "Orders"]);
        assert_eq!(parts("[my schema].[a.b]]c]"), ["my schema", "a.b]c"]);
        assert_eq!(parts("\"Odd \"\" name\""), ["Odd \" name"]);
    }

    #[test]
    fn a_name_finds_one_object() {
        let o = |schema: &str, name: &str| ObjectRef { database: "d".into(), schema: schema.into(), name: name.into(), kind: ObjectKind::Table, object_id: None };
        let all = [o("dbo", "Orders"), o("sales", "Orders"), o("dbo", "People"), o("x", "case"), o("x", "Case")];
        assert_eq!(find(&all, "people").unwrap().qualified(), "dbo.People");
        assert_eq!(find(&all, "[SALES].orders").unwrap().qualified(), "sales.Orders");
        assert_eq!(find(&all, "x.Case").unwrap().name, "Case");
        assert!(find(&all, "Orders").unwrap_err().contains("dbo.Orders, sales.Orders"));
        assert!(find(&all, "nope").is_err());
    }
}
