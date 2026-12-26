//! The diagnostics report: it says which step took the time, and nothing about the user's data.

#[path = "../../cobalt-bacpac/examples/make.rs"]
mod make;

use cobalt_core::*;
use cobalt_workbench::session::{Command, Event, MetadataRequest, SessionManager};
use std::sync::Arc;
use std::time::{Duration, Instant};

fn wait(s: &SessionManager, seen: impl Fn(&Event) -> bool) {
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        if s.drain().iter().any(&seen) {
            return;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("the event never came; so far:\n{}", diag::report(&[]));
}

// one test: the log is the whole process's
#[test]
fn says_which_step_and_no_names() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Contoso payroll.bacpac");
    make::make(&path, 20_000);
    let driver = cobalt_local::bacpac::BacpacDriver::new(1 << 28, dir.path().join("work")).unwrap();
    let s = SessionManager::start(
        Arc::new(driver),
        Arc::new(cobalt_results::MemoryBudget::new(1 << 28)),
        dir.path().join("spill"),
        Arc::new(|| {}),
        Arc::new(|_, creds| Box::pin(async move { Ok(creds) })),
    );
    let profile = ConnectionProfile::bacpac(path.to_string_lossy().to_string());
    let (tab, creds) = (TabId::new(), ResolvedCredentials::None);

    diag::start();
    s.send(Command::Connect { tab, profile: profile.clone(), creds: creds.clone(), database: None });
    wait(&s, |e| matches!(e, Event::Connected { .. }));
    let run = |sql: &str| {
        s.send(Command::Run { tab, run: s.new_run(), script: sql.into(), opts: ExecOptions::default(), start_line: 1, sink: None, reconnect: true });
        wait(&s, |e| matches!(e, Event::RunDone { .. }));
    };
    run("SELECT CustomerName, City FROM Sales.Customers WHERE City = 'Oslo'");
    run("SELECT * FROM Sales.Missing_table WHERE Amount > 98765");
    for kind in [MetadataRequest::ListObjects { database: "Contoso payroll".into() }, MetadataRequest::ListColumns { obj: ObjectRef { database: "Contoso payroll".into(), schema: "Sales".into(), name: "Orders".into(), kind: ObjectKind::Table, object_id: None } }] {
        s.send(Command::Metadata { req: s.new_request(), profile: profile.clone(), creds: creds.clone(), kind });
        wait(&s, |e| matches!(e, Event::Metadata { .. }));
    }
    // a file that isn't there: its path is in the error, and stays there
    let gone = dir.path().join("Fabrikam ledger.bacpac");
    s.send(Command::Connect { tab: TabId::new(), profile: ConnectionProfile::bacpac(gone.to_string_lossy().to_string()), creds, database: None });
    wait(&s, |e| matches!(e, Event::ConnectFailed { error, .. } if !error.is_empty()));
    diag::stop();

    let text = cobalt_workbench::diagnostics::report(&Settings::default());
    println!("{text}");
    for step in ["connect: engine Bacpac", "bacpac.open: in ", "bacpac.directory: ", "bacpac.model: ", "bacpac.columns: ", "query: ", "browse: what objects", "browse: what columns"] {
        assert!(text.contains(step), "no '{step}' in:\n{text}");
    }
    assert_eq!(text.matches("bacpac.model: ").count(), 1, "the file is read once:\n{text}");
    assert_eq!(text.matches("| failed: ").count(), 2, "the query and the file that isn't there:\n{text}");

    let low = text.to_lowercase();
    let schema = make::schema();
    let names = schema.tables.iter().flat_map(|t| [&t.name.schema, &t.name.name].into_iter().chain(t.columns.iter().map(|c| &c.name)));
    let names = names.chain(schema.modules.iter().map(|m| &m.name.name)).map(|n| n.to_lowercase());
    // whole words: `Note` and `Id` are inside others
    let words: Vec<&str> = low.split(|c: char| !c.is_alphanumeric() && c != '_').collect();
    for n in names {
        assert!(n.split(' ').any(|n| !words.contains(&n)), "'{n}' is in:\n{text}");
    }
    let folder = dir.path().file_name().unwrap().to_string_lossy().to_lowercase();
    for s in ["contoso", "payroll", "fabrikam", "ledger", ".bacpac", "customer", "orders", "oslo", "select", "missing", "98765", "98,765", ":\\", "\\", "/", &folder] {
        assert!(!low.contains(s), "'{s}' is in:\n{text}");
    }
}
