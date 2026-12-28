//! A tab made from another one, or brought back after a restart, goes to the same database.

use cobalt_core::*;
use cobalt_notebook::CellLanguage;
use cobalt_workbench::host::Host;
use cobalt_workbench::state::ConnState;
use cobalt_workbench::workbench::Workbench;
use cobalt_workbench::{localq, notebook, ops};

// one test: the data folder is an environment variable of the whole process
#[test]
fn follows_the_tab_it_came_from() {
    let home = tempfile::tempdir().unwrap();
    std::env::set_var("COBALT_HOME", home.path());
    // no default database, so a tab that forgets its own lands in the server's
    let profile = ConnectionProfile::new("localhost", AuthMethod::SqlLogin { user: "sa".into(), password: None });
    let engine = EngineInfo { kind: EngineKind::SqlServer, version: "16.0".into(), product_level: String::new(), edition: String::new(), server_name: String::new(), version_text: String::new(), capabilities: EngineKind::SqlServer.capabilities() };

    let (mut wb, _) = Workbench::start(Host::none());
    wb.store.upsert_profile(&profile).unwrap();
    wb.with_cx(|state, cx| {
        ops::load_library(state, cx);
        let t = &mut state.tabs[0];
        t.text = "select 1".into();
        t.profile = Some(profile.clone());
        t.conn = ConnState::Connected { engine, spid: None, database: "sales".into() };

        let i = notebook::new_tab(state, cx, CellLanguage::Sql);
        assert_eq!(state.tabs[i].profile.as_ref().map(|p| p.id), Some(profile.id));
        assert_eq!(state.tabs[i].reconnect_database().as_deref(), Some("sales"), "a new notebook");
        // from a notebook that has not connected yet
        let i = notebook::new_tab_from_source(state, cx, CellLanguage::Sql, "select 2", "second");
        assert_eq!(state.tabs[i].reconnect_database().as_deref(), Some("sales"), "a notebook from a notebook");

        ops::close_tab(state, cx, i, true);
        ops::reopen_closed_tab(state, cx);
        let t = state.active().unwrap();
        assert!(t.is_notebook());
        assert_eq!(t.reconnect_database().as_deref(), Some("sales"), "a reopened notebook");

        localq::new_tab(state, cx, Some("select 3".into()));
        ops::snapshot_tabs(state, cx, true);
    });
    drop(wb);

    let (wb, _) = Workbench::start(Host::none());
    let (local, others): (Vec<_>, Vec<_>) = wb.state.tabs.iter().partition(|t| t.local.is_some());
    assert_eq!(others.len(), 3);
    for t in others {
        assert!(!t.conn.is_connected());
        assert_eq!(t.reconnect_database().as_deref(), Some("sales"), "{} after a restart", t.title);
    }
    assert_eq!(local.len(), 1, "the local tab is still local");
    assert_eq!(local[0].reconnect_database(), None);
}
