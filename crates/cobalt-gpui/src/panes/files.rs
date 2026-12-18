//! The Files pane: a folder browsed as a tree, every row doing what a dropped file does
//! (`docs/design/files_tab.md`). Actions go through `ops::files_action`, as in egui.

use super::{copy_eff, eff, header, icon_button, input_el, list, pane, para, run_op, state_eff, text_button, Eff, Line, Menu, Row};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_workbench::actions::{FileKind, FilesAction};
use cobalt_workbench::drop::{DropAction, QueryKind};
use cobalt_workbench::ops;
use cobalt_workbench::state::FilesState;
use gpui_kit::component::{theme::Theme, ActiveTheme as _};
use gpui_kit::*;
use std::path::{Path, PathBuf};

fn act(make: impl Fn() -> FilesAction + 'static) -> Eff {
    eff(move |v, window, cx| {
        let a = make();
        run_op(v, window, cx, |s, c| ops::files_action(s, c, a));
    })
}

pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    let root = v.wb.state.files.root.clone();
    let mut buttons = Vec::new();
    if let Some(root) = root.clone() {
        if let Some(parent) = root.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf) {
            buttons.push(icon_button("files-up", ph::ARROW_ELBOW_LEFT_UP, "files up", "Up: the parent folder becomes the root", true, act(move || FilesAction::SetRoot(parent.clone())), cx).into_any_element());
        }
        let show_all = v.wb.state.files.show_all;
        buttons.push(
            icon_button(
                "files-show-all",
                if show_all { ph::EYE } else { ph::EYE_SLASH },
                "files show all",
                if show_all { "Showing every file; click to list only the kinds Cobalt opens" } else { "Listing the kinds Cobalt opens; click to show every file" },
                true,
                state_eff(|s| {
                    s.files.show_all = !s.files.show_all;
                    s.files.cache.clear();
                }),
                cx,
            )
            .into_any_element(),
        );
        let r1 = root.clone();
        buttons.push(icon_button("files-new-file", ph::FILE_PLUS, "New .sql file in this folder", "New .sql file in this folder", true, act(move || FilesAction::NewFile(r1.clone())), cx).into_any_element());
        let r2 = root.clone();
        buttons.push(icon_button("files-new-notebook", ph::NOTEBOOK, "New notebook in this folder", "New notebook in this folder", true, act(move || FilesAction::NewNotebook(r2.clone())), cx).into_any_element());
        buttons.push(icon_button("files-refresh", ph::ARROWS_CLOCKWISE, "Refresh", "Refresh", true, act(|| FilesAction::Refresh), cx).into_any_element());
        buttons.push(icon_button("files-close", ph::X, "files close", "Close the folder (the sidebar forgets it)", true, act(|| FilesAction::CloseRoot), cx).into_any_element());
    }
    buttons.push(icon_button("files-open", ph::FOLDER_OPEN, "Open folder…", "Open folder…", true, act(|| FilesAction::PickRoot), cx).into_any_element());
    let mut out = vec![header("Files", buttons, cx)];
    let Some(root) = root else {
        out.push(para("Open a folder to browse it here: queries, notebooks, data files, database files and plans open as what they are. The folder is remembered.", cx));
        out.push(div().px_2().child(text_button("files-empty-open", &"Open folder…", "Open folder…", act(|| FilesAction::PickRoot), cx)).into_any_element());
        return pane(out);
    };
    let name = root.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_else(|| root.display().to_string());
    let full = root.display().to_string();
    out.push(
        gpui_kit::component::h_flex()
            .id("files-root")
            .px_2()
            .pb_1()
            .gap_1()
            .text_xs()
            .text_color(theme.muted_foreground)
            .child(crate::kit::icon(ph::FOLDER))
            .child(name)
            .tooltip(move |w, cx| gpui_kit::component::tooltip::Tooltip::new(full.clone()).build(w, cx))
            .into_any_element(),
    );
    let current = v.wb.state.files.filter.clone();
    let (input, typed) = super::bound_input(v, "files", "Filter files", &current, window, cx);
    if let Some(t) = typed {
        v.wb.state.files.filter = t;
    }
    out.push(input_el(&input, "files filter"));
    let filter = v.wb.state.files.filter.trim().to_lowercase();
    let mut lines = Vec::new();
    dir_children(&mut v.wb.state.files, &theme, &root, 0, &filter, &mut lines);
    out.push(list("files-tree", lines, cx));
    pane(out)
}

/// Sorted entries of a directory (folders first, hidden names skipped) with their kinds,
/// cached until Refresh.
// TODO(shared): a copy of `entries` in `cobalt-app/src/ui/files.rs`.
fn entries(fs: &mut FilesState, dir: &Path) -> Vec<(PathBuf, bool, FileKind)> {
    if let Some(e) = fs.cache.get(dir) {
        return e.clone();
    }
    let show_all = fs.show_all;
    let mut out: Vec<(PathBuf, bool, FileKind)> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.filter_map(|e| e.ok())
                .filter(|e| !e.file_name().to_string_lossy().starts_with('.'))
                .map(|e| {
                    let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                    let path = e.path();
                    let kind = FileKind::of(&path, is_dir);
                    (path, is_dir, kind)
                })
                .filter(|(_, is_dir, kind)| *is_dir || show_all || *kind != FileKind::Other)
                .collect()
        })
        .unwrap_or_default();
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.file_name().cmp(&b.0.file_name())));
    fs.cache.insert(dir.to_path_buf(), out.clone());
    out
}

fn dir_children(fs: &mut FilesState, theme: &Theme, dir: &Path, depth: usize, filter: &str, lines: &mut Vec<Line>) {
    for (path, is_dir, kind) in entries(fs, dir) {
        let name = path.file_name().map(|s| s.to_string_lossy().to_string()).unwrap_or_default();
        let p = path.clone();
        if is_dir && kind == FileKind::Folder {
            // with a filter on, every folder is open so matches anywhere show up
            let expanded = !filter.is_empty() || fs.expanded.contains(&path);
            let toggle = if filter.is_empty() {
                let p = p.clone();
                Some(state_eff(move |s| {
                    if !s.files.expanded.remove(&p) {
                        s.files.expanded.insert(p.clone());
                    }
                }))
            } else {
                None
            };
            let menu = vec![
                Menu::item("Open as the root", act({ let p = p.clone(); move || FilesAction::SetRoot(p.clone()) })),
                Menu::item("New .sql file here…", act({ let p = p.clone(); move || FilesAction::NewFile(p.clone()) })),
                Menu::item("New notebook here…", act({ let p = p.clone(); move || FilesAction::NewNotebook(p.clone()) })),
                Menu::Sep,
                Menu::item("Reveal in file manager", act({ let p = p.clone(); move || FilesAction::Reveal(p.clone()) })),
                Menu::item("Copy path", copy_eff(p.display().to_string())),
            ];
            lines.push(Line::Row(Row { chevron: Some(expanded), icon: Some(ph::FOLDER_SIMPLE), icon_color: Some(theme.warning), click: toggle, menu, ..Row::tree(depth, "folder", name) }));
            if expanded {
                dir_children(fs, theme, &path, depth + 1, filter, lines);
            }
            continue;
        }
        if !filter.is_empty() && !name.to_lowercase().contains(filter) {
            continue;
        }
        let detail = kind.label(&path);
        let icon_color = if kind == FileKind::Other { theme.muted_foreground.opacity(0.6) } else if kind.is_data() { theme.primary } else { theme.muted_foreground };
        let open = |preview: bool| act({ let p = p.clone(); move || FilesAction::Open(p.clone(), preview) });
        let mut menu = vec![Menu::Label(if detail.is_empty() { "File".to_string() } else { detail.to_string() }), Menu::Sep];
        match &kind {
            FileKind::Drop(DropAction::LocalTable | DropAction::DeltaFolder) => {
                menu.push(Menu::item("Query as a local table", act({ let p = p.clone(); move || FilesAction::Query(p.clone()) })));
                if !is_dir {
                    menu.push(Menu::item("Import into a table…", act({ let p = p.clone(); move || FilesAction::Import(p.clone()) })));
                }
            }
            FileKind::Drop(DropAction::Import) => menu.push(Menu::item("Import into a table…", act({ let p = p.clone(); move || FilesAction::Import(p.clone()) }))),
            FileKind::Drop(DropAction::SqliteDb | DropAction::DuckDb) => menu.push(Menu::item("Open as a connection", open(false))),
            FileKind::Drop(DropAction::Notebook) => menu.push(Menu::item("Open the notebook", open(false))),
            FileKind::Drop(DropAction::PythonNotebook) => menu.push(Menu::item("Open as a PySpark notebook", open(false))),
            FileKind::Drop(DropAction::Plan) => menu.push(Menu::item("Open the plan", open(false))),
            FileKind::Drop(DropAction::Dashboard | DropAction::Explore | DropAction::Connections | DropAction::AdsSettings) => menu.push(Menu::item("Open", open(false))),
            _ => {
                menu.push(Menu::item("Open", open(true)));
                menu.push(Menu::item("Open in a new tab", open(false)));
            }
        }
        if !kind.is_text() && !is_dir {
            menu.push(Menu::item("Open as text", act({ let p = p.clone(); move || FilesAction::OpenText(p.clone()) })));
        }
        menu.push(Menu::Sep);
        menu.push(Menu::item("Reveal in file manager", act({ let p = p.clone(); move || FilesAction::Reveal(p.clone()) })));
        menu.push(Menu::item("Copy path", copy_eff(p.display().to_string())));
        lines.push(Line::Row(Row {
            icon: Some(kind.icon()),
            icon_color: Some(icon_color),
            detail: if detail.is_empty() { None } else { Some(detail.to_string()) },
            tip: Some(open_hint(&kind).to_string()),
            click: Some(open(true)),
            dbl: Some(open(false)),
            menu,
            ..Row::tree(depth, if is_dir { "folder" } else { "file" }, name)
        }));
    }
}

fn open_hint(kind: &FileKind) -> &'static str {
    match kind {
        FileKind::Drop(DropAction::LocalTable) => "Click: a Local tab over the file (a local table; nothing is copied). Drag onto an editor group to open it there.",
        FileKind::Drop(DropAction::DeltaFolder) => "Click: the Delta table as a local table in a Local tab.",
        FileKind::Drop(DropAction::SqliteDb) => "Click: a SQLite connection in the Servers tree and a query tab on it.",
        FileKind::Drop(DropAction::DuckDb) => "Click: a DuckDB connection in the Servers tree and a query tab on it.",
        FileKind::Drop(DropAction::Notebook) => "Click: the notebook editor.",
        FileKind::Drop(DropAction::PythonNotebook) => "Click: a PySpark notebook with the file as one cell.",
        FileKind::Drop(DropAction::Plan) => "Click: the plan viewer.",
        FileKind::Drop(DropAction::Dashboard) => "Click: the dashboard.",
        FileKind::Drop(DropAction::Explore) => "Click: the Explore builder.",
        FileKind::Drop(DropAction::Import) => "Click: the import dialog on the active connection.",
        FileKind::Drop(DropAction::Query { kind: QueryKind::Spark, .. }) => "Click: a Spark SQL tab (preview). Double-click keeps the tab.",
        FileKind::Drop(DropAction::Query { kind: QueryKind::Dax, .. }) => "Click: a DAX tab (preview). Double-click keeps the tab.",
        FileKind::Other => "Click: the text in a query tab (preview). Not a kind Cobalt recognises.",
        _ => "Click: a preview tab (replaced by the next click). Double-click keeps the tab. Drag onto an editor group to open it there.",
    }
}
