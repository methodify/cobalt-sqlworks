//! The Fabric pane: sign-in state, recent and pinned items, workspaces → folders → SQL items,
//! notebooks and semantic models, each SQL item expandable into an inline object explorer and
//! each model into the model explorer. Actions go through `cobalt_workbench::fabric::action`.
//!
//! Sign-in starts only from the sign-in buttons (as in egui); showing the pane runs
//! `fabric::on_panel_shown`, which restores the cache and at most adopts an existing Entra
//! profile silently.

use super::{copy_eff, eff, header, icon_button, input_el, list, pane, run_op, url_eff, Eff, Line, Menu, Row};
use crate::app::CobaltView;
use crate::kit::{self, ph};
use cobalt_core::tabular::TabularTarget;
use cobalt_store::FabricPin;
use cobalt_workbench::actions::{ModelAction, TreeAction};
use cobalt_workbench::fabric::{self, FabricAction, FabricStatus};
use cobalt_workbench::state::{AppState, Loadable};
use cobalt_workbench::studio::Insights;
use gpui_kit::component::{button::{Button, ButtonVariants as _}, h_flex, spinner::Spinner, theme::Theme, v_flex, ActiveTheme as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::rc::Rc;

fn act(a: FabricAction) -> Eff {
    eff(move |v, window, cx| {
        let a = a.clone();
        run_op(v, window, cx, |s, c| fabric::action(s, c, a));
    })
}

/// A SQL item's fields the pane reads (`cobalt_fabric::SqlItem` is not nameable here yet).
struct Item {
    id: String,
    name: String,
    kind: &'static str,
    folder_id: Option<String>,
}

/// A notebook's or semantic model's fields (`cobalt_fabric::FabricItem`).
struct Other {
    id: String,
    name: String,
    folder_id: Option<String>,
    portal_url: String,
    target: TabularTarget,
}

macro_rules! item_of {
    ($i:expr) => {
        Item { id: $i.id.clone(), name: $i.display_name.clone(), kind: $i.kind.label(), folder_id: $i.folder_id.clone() }
    };
}

macro_rules! other_of {
    ($state:expr, $m:expr) => {
        Other { id: $m.id.clone(), name: $m.display_name.clone(), folder_id: $m.folder_id.clone(), portal_url: $m.portal_url(), target: $state.fabric.model_target($m) }
    };
}

// TODO(deps): `cobalt_fabric::SqlItemKind` by name once cobalt-gpui depends on cobalt-fabric;
// until then a kind travels as its `label()`.
const LAKEHOUSE: &str = "Lakehouse (SQL endpoint)";
const SQL_DATABASE: &str = "SQL database";
const SQL_ENDPOINT: &str = "SQL endpoint";

fn kind_icon(label: &str) -> &'static str {
    match label {
        "Warehouse" | "Warehouse snapshot" | "Mirrored warehouse" => ph::WAREHOUSE,
        LAKEHOUSE => ph::DROP,
        SQL_DATABASE => ph::DATABASE,
        "Mirrored database" | "Mirrored catalog" => ph::COPY,
        _ => ph::PLUG,
    }
}

/// A pin's kind label from its stored item type (`SqlItemKind::parse` plus the old spellings).
fn pin_kind(p: &FabricPin) -> Option<&'static str> {
    Some(match p.item_kind.as_str() {
        "Warehouse" => "Warehouse",
        "Lakehouse" => LAKEHOUSE,
        "SQLDatabase" | "SqlDatabase" => SQL_DATABASE,
        "MirroredDatabase" => "Mirrored database",
        "MirroredWarehouse" => "Mirrored warehouse",
        "MirroredCatalog" | "MirroredAzureDatabricksCatalog" => "Mirrored catalog",
        "WarehouseSnapshot" => "Warehouse snapshot",
        "SQLEndpoint" | "SqlEndpoint" => SQL_ENDPOINT,
        _ => return None,
    })
}

pub fn render(v: &mut CobaltView, window: &mut Window, cx: &mut Context<CobaltView>) -> AnyElement {
    // as the egui shell: restore pins and the cache once, refresh when stale (no sign-in prompt)
    let ((), toasts) = v.wb.with_cx(|s, c| fabric::on_panel_shown(s, c));
    v.add_toasts(toasts);
    let theme = cx.theme().clone();
    let studio = v.wb.settings.features.fabric_studio;
    let status = v.wb.state.fabric.status();
    let ready = status == FabricStatus::Ready;
    let mut buttons = Vec::new();
    if studio {
        buttons.push(icon_button("fabric-inventory-all", ph::LIST_BULLETS, "fabric inventory all", "Inventory of every workspace: each item with its type, folder and what Cobalt can do with it", ready, act(FabricAction::Inventory { workspace: None }), cx).into_any_element());
    }
    buttons.push(icon_button("fabric-refresh", ph::ARROWS_CLOCKWISE, "fabric refresh", "Refresh workspaces", ready, act(FabricAction::Refresh), cx).into_any_element());
    let mut out = vec![header("Fabric", buttons, cx)];

    match &status {
        FabricStatus::SignedOut => {
            let label = match &v.wb.state.fabric.account {
                Some(a) => format!("Continue as {}", a.username),
                None => "Sign in with Microsoft".to_string(),
            };
            out.push(
                v_flex()
                    .items_center()
                    .gap_2()
                    .px_3()
                    .pt_4()
                    .child(kit::icon(ph::CUBE).text_size(px(36.)).text_color(theme.muted_foreground))
                    .child(div().text_sm().font_weight(FontWeight::SEMIBOLD).child("Browse your Fabric workspaces"))
                    .child(div().text_xs().text_center().text_color(theme.muted_foreground).child("Warehouses, SQL analytics endpoints, SQL databases and mirrored databases you can reach, one click from a query."))
                    .child(
                        Button::new("fabric-sign-in")
                            .primary()
                            .small()
                            .accessibility_label("fabric sign in")
                            .child(h_flex().gap_1().child(kit::icon(ph::SIGN_IN)).child(label))
                            .on_click(cx.listener(|v, _, window, cx| run_op(v, window, cx, |s, c| fabric::action(s, c, FabricAction::SignIn)))),
                    )
                    .into_any_element(),
            );
            return pane(out);
        }
        FabricStatus::SigningIn => {
            out.push(v_flex().items_center().gap_2().pt_4().child(Spinner::new()).child(div().text_sm().text_color(theme.muted_foreground).child("Signing in…")).into_any_element());
            return pane(out);
        }
        FabricStatus::Error(e) => {
            out.push(h_flex().px_2().pt_2().gap_1().text_xs().text_color(theme.danger).child(kit::icon(ph::WARNING)).child(div().flex_1().min_w_0().child(e.clone())).into_any_element());
            out.push(
                h_flex()
                    .px_2()
                    .py_1()
                    .gap_1()
                    .child(Button::new("fabric-sign-in-again").xsmall().outline().label("Sign in again").on_click(cx.listener(|v, _, window, cx| run_op(v, window, cx, |s, c| fabric::action(s, c, FabricAction::SignIn)))))
                    .child(Button::new("fabric-retry").xsmall().outline().label("Retry").on_click(cx.listener(|v, _, window, cx| run_op(v, window, cx, |s, c| fabric::action(s, c, FabricAction::Refresh)))))
                    .into_any_element(),
            );
            if !matches!(v.wb.state.fabric.workspaces, Loadable::Loaded(_)) {
                return pane(out);
            }
        }
        FabricStatus::Ready => {}
    }
    // permissions banner: an older consent, or a 403 InsufficientScopes from any call
    if v.wb.state.fabric.consent_needed() {
        let f = &v.wb.state.fabric;
        let what = if f.missing_scopes.is_empty() { "a permission this sign-in does not carry".to_string() } else { f.missing_scopes_text() };
        let admin = f.admin_consent_url.clone();
        out.push(
            v_flex()
                .mx_2()
                .my_1()
                .p_2()
                .gap_1()
                .rounded(px(4.))
                .bg(theme.warning.opacity(0.12))
                .child(h_flex().gap_1().text_xs().child(kit::icon(ph::SHIELD_WARNING)).child(div().flex_1().min_w_0().child(format!("Cobalt needs new permissions: {what}."))))
                .child(div().text_xs().text_color(theme.muted_foreground).child("Your sign-in predates them. Approving takes one browser round; nothing else changes."))
                .child(
                    h_flex()
                        .gap_1()
                        .child(
                            Button::new("fabric-grant")
                                .primary()
                                .xsmall()
                                .accessibility_label("fabric grant permissions")
                                .child(h_flex().gap_1().child(kit::icon(ph::SIGN_IN)).child("Grant permissions…"))
                                .on_click(cx.listener(|v, _, window, cx| run_op(v, window, cx, |s, c| fabric::action(s, c, FabricAction::GrantPermissions)))),
                        )
                        .when_some(admin, |d, u| {
                            let tip = format!("Your organisation requires an administrator to approve the permissions. Send them this link:\n{u}");
                            d.child(Button::new("fabric-admin-link").xsmall().outline().label("Copy admin consent link").tooltip(tip).on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(u.clone()))))
                        }),
                )
                .into_any_element(),
        );
    }
    if let Some(a) = &v.wb.state.fabric.account {
        out.push(
            h_flex()
                .px_2()
                .gap_1()
                .text_xs()
                .text_color(theme.muted_foreground)
                .child(kit::icon(ph::USER_CIRCLE))
                .child(div().flex_1().min_w_0().truncate().child(a.username.clone()))
                .child(Button::new("fabric-sign-out").xsmall().ghost().label("Sign out").on_click(cx.listener(|v, _, window, cx| run_op(v, window, cx, |s, c| fabric::action(s, c, FabricAction::SignOut)))))
                .into_any_element(),
        );
    }
    let current = v.wb.state.fabric.search.clone();
    let (input, typed) = super::bound_input(v, "fabric", "Filter workspaces and items", &current, window, cx);
    if let Some(t) = typed {
        let ((), toasts) = v.wb.with_cx(|s, c| fabric::action(s, c, FabricAction::Search(t)));
        v.add_toasts(toasts);
    }
    out.push(input_el(&input, "fabric filter"));

    let mut lines = Vec::new();
    let mut pending = Vec::new();
    tree_lines(&v.wb.state, &theme, studio, &mut lines, &mut pending);
    // what the egui panel asks for while drawing (an expanded item's objects)
    for a in pending {
        let ((), toasts) = v.wb.with_cx(|s, c| fabric::action(s, c, a));
        v.add_toasts(toasts);
    }
    out.push(list("fabric-tree", lines, cx));
    pane(out)
}

fn tree_lines(state: &AppState, theme: &Theme, studio: bool, lines: &mut Vec<Line>, pending: &mut Vec<FabricAction>) {
    let filter = state.fabric.search.trim().to_lowercase();
    // recent
    let recent: Vec<FabricPin> = state.fabric.recent.iter().filter(|p| !state.fabric.is_pinned(&p.item_id)).cloned().collect();
    if !recent.is_empty() && filter.is_empty() {
        lines.push(Line::section("RECENT"));
        for p in recent {
            let known = state.fabric.item(&p.item_id).is_some();
            item_row(state, theme, studio, &p.item_id, &p.display_name, pin_kind(&p), Some(&p.workspace_name), false, known, 1, false, lines, pending);
        }
    }
    // pinned
    if !state.fabric.pins.is_empty() {
        lines.push(Line::section("PINNED"));
        for p in &state.fabric.pins {
            if !filter.is_empty() && !p.display_name.to_lowercase().contains(&filter) && !p.workspace_name.to_lowercase().contains(&filter) {
                continue;
            }
            let known = state.fabric.item(&p.item_id).is_some();
            item_row(state, theme, studio, &p.item_id, &p.display_name, pin_kind(p), Some(&p.workspace_name), true, known, 1, false, lines, pending);
        }
    }
    lines.push(Line::section("WORKSPACES"));
    match &state.fabric.workspaces {
        Loadable::NotLoaded | Loadable::Loading => lines.push(Line::loading(0, "Loading workspaces…")),
        Loadable::Failed(e) => lines.push(Line::error(0, e.clone())),
        Loadable::Loaded(ws) => {
            if ws.is_empty() {
                lines.push(Line::note(0, "No Fabric workspaces for this account."));
            }
            for w in ws {
                let items = state.fabric.items.get(&w.id);
                let matches_ws = filter.is_empty() || w.display_name.to_lowercase().contains(&filter);
                let matching_items: Vec<Item> = items
                    .and_then(|l| l.get())
                    .map(|v| v.iter().filter(|i| !i.kind.is_child_endpoint() && (matches_ws || i.display_name.to_lowercase().contains(&filter))).map(|i| item_of!(i)).collect())
                    .unwrap_or_default();
                if !filter.is_empty() && !matches_ws && matching_items.is_empty() {
                    continue;
                }
                let expanded = state.fabric.expanded.contains(&w.id) || (!filter.is_empty() && !matching_items.is_empty());
                let capacity = w.capacity_id.as_ref().and_then(|c| state.fabric.capacities.get(c));
                let personal = format!("{:?}", w.kind) == "Personal";
                let subtitle = match (personal, capacity, &w.capacity_region) {
                    (true, _, _) => "personal".to_string(),
                    (_, Some(c), Some(r)) => format!("{} · {r}", if c.sku.is_empty() { c.display_name.clone() } else { c.sku.clone() }),
                    (_, Some(c), None) => if c.sku.is_empty() { c.display_name.clone() } else { c.sku.clone() },
                    (_, None, Some(r)) => r.clone(),
                    _ => String::new(),
                };
                let loaded_empty = items.and_then(|l| l.get()).map(|v| v.iter().all(|i| i.kind.is_child_endpoint())).unwrap_or(false);
                let mut menu = Vec::new();
                if studio {
                    menu.push(Menu::named("Inventory", "fabric studio inventory", true, act(FabricAction::Inventory { workspace: Some(w.id.clone()) })));
                    menu.push(Menu::named("Lineage", "fabric studio lineage", true, act(FabricAction::Lineage { workspace: w.id.clone() })));
                }
                lines.push(Line::Row(Row {
                    chevron: Some(expanded),
                    icon: Some(ph::FOLDER),
                    detail: Some(if loaded_empty { "no SQL items".to_string() } else { subtitle }).filter(|s| !s.is_empty()),
                    click: Some(act(FabricAction::ToggleWorkspace(w.id.clone()))),
                    menu,
                    a11y: format!("fabric workspace {}", w.display_name),
                    ..Row::tree(0, "", w.display_name.clone())
                }));
                if !expanded {
                    continue;
                }
                match items {
                    Some(Loadable::Loaded(_)) => {
                        let keep = |n: &Other| matches_ws || n.name.to_lowercase().contains(&filter);
                        let notebooks: Vec<Other> = state.fabric.notebooks.get(&w.id).and_then(|l| l.get()).map(|v| v.iter().map(|m| other_of!(state, m)).filter(|n| keep(n)).collect()).unwrap_or_default();
                        let models: Vec<Other> = state.fabric.semantic_models.get(&w.id).and_then(|l| l.get()).map(|v| v.iter().map(|m| other_of!(state, m)).filter(|n| keep(n)).collect()).unwrap_or_default();
                        let folders: Vec<(String, String, Option<String>)> = state.fabric.folders.get(&w.id).map(|f| f.iter().map(|f| (f.id.clone(), f.display_name.clone(), f.parent_folder_id.clone())).collect()).unwrap_or_default();
                        let contents = FolderContents { folders: &folders, items: &matching_items, notebooks: &notebooks, models: &models, filtering: !filter.is_empty() && !matches_ws };
                        folder_children(state, theme, studio, &contents, None, 1, lines, pending);
                    }
                    Some(Loadable::Failed(e)) => lines.push(Line::error(1, e.clone())),
                    _ => lines.push(Line::loading(1, "")),
                }
            }
        }
    }
    if let Some((title, done, total)) = &state.fabric.studio {
        let text = if *total > 0 { format!("{title}: {done} of {total}") } else { format!("{title}…") };
        lines.push(Line::loading(0, text));
    }
    if let Some(t) = state.fabric.last_refresh {
        let s = t.elapsed().as_secs();
        let ago = if s < 60 { "just now".to_string() } else { format!("{} min ago", s / 60) };
        lines.push(Line::faint(0, format!("Refreshed {ago}")));
    }
}


/// A workspace's folders and the items that belong in them (already filtered by the search box).
struct FolderContents<'a> {
    /// `(id, name, parent id)`
    folders: &'a [(String, String, Option<String>)],
    items: &'a [Item],
    notebooks: &'a [Other],
    models: &'a [Other],
    /// A search is on: folders holding a match open by themselves.
    filtering: bool,
}

// TODO(shared): a copy of `FolderContents` in `cobalt-app/src/ui/fabric.rs`.
impl FolderContents<'_> {
    /// The folder an item hangs under: its `folder_id` when that folder is known, else the root.
    fn place<'b>(&self, folder_id: &'b Option<String>) -> Option<&'b str> {
        folder_id.as_deref().filter(|id| self.folders.iter().any(|f| f.0 == *id))
    }
    fn has_items(&self, folder: Option<&str>) -> bool {
        self.items.iter().any(|i| self.place(&i.folder_id) == folder) || self.notebooks.iter().any(|i| self.place(&i.folder_id) == folder) || self.models.iter().any(|i| self.place(&i.folder_id) == folder)
    }
    fn has_descendants(&self, folder: &str) -> bool {
        self.has_items(Some(folder)) || self.folders.iter().filter(|f| f.2.as_deref() == Some(folder)).any(|f| self.has_descendants(&f.0))
    }
    fn count(&self, folder: &str) -> usize {
        let here = self.items.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count() + self.notebooks.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count() + self.models.iter().filter(|i| self.place(&i.folder_id) == Some(folder)).count();
        here + self.folders.iter().filter(|f| f.2.as_deref() == Some(folder)).map(|f| self.count(&f.0)).sum::<usize>()
    }
}

/// The rows under `folder` (`None` = the workspace root): subfolders first, then SQL items,
/// notebooks and semantic models, each at `depth`.
#[allow(clippy::too_many_arguments)]
fn folder_children(state: &AppState, theme: &Theme, studio: bool, c: &FolderContents<'_>, folder: Option<&str>, depth: usize, lines: &mut Vec<Line>, pending: &mut Vec<FabricAction>) {
    for (id, name, _) in c.folders.iter().filter(|f| f.2.as_deref() == folder) {
        if c.filtering && !c.has_descendants(id) {
            continue;
        }
        let expanded = state.fabric.expanded_folders.contains(id) || (c.filtering && c.has_descendants(id));
        let n = c.count(id);
        lines.push(Line::Row(Row {
            chevron: Some(expanded),
            icon: Some(ph::FOLDER),
            detail: Some(if n == 0 { "empty".to_string() } else { n.to_string() }),
            click: Some(act(FabricAction::ToggleFolder(id.clone()))),
            a11y: format!("fabric folder {name}"),
            ..Row::tree(depth, "", name.clone())
        }));
        if expanded {
            folder_children(state, theme, studio, c, Some(id.as_str()), depth + 1, lines, pending);
        }
    }
    for it in c.items.iter().filter(|i| c.place(&i.folder_id) == folder) {
        let pinned = state.fabric.is_pinned(&it.id);
        item_row(state, theme, studio, &it.id, &it.name, Some(it.kind), None, pinned, true, depth, true, lines, pending);
        // a SQL database's analytics endpoint lives under it (shown with its contents)
        if it.kind == SQL_DATABASE && state.fabric.expanded_items.contains(&it.id) {
            let ep = state.fabric.item(&it.id).and_then(|db| state.fabric.endpoint_child(db)).map(|ep| ep.id.clone());
            if let Some(ep) = ep {
                let ep_pinned = state.fabric.is_pinned(&ep);
                item_row(state, theme, studio, &ep, "SQL analytics endpoint", Some(SQL_ENDPOINT), None, ep_pinned, true, depth + 1, true, lines, pending);
            }
        }
    }
    for nb in c.notebooks.iter().filter(|i| c.place(&i.folder_id) == folder) {
        let opening = state.fabric.opening.contains(&nb.id);
        let (icon, sub) = if opening { (ph::CIRCLE_NOTCH, "notebook · opening…") } else { (ph::NOTEBOOK, "notebook") };
        lines.push(Line::Row(Row {
            icon: Some(icon),
            detail: Some(sub.to_string()),
            spinner: opening,
            dbl: Some(act(FabricAction::OpenNotebook { item_id: nb.id.clone(), copy: false })),
            tip: Some("Double-click: open in a notebook tab (PySpark cells run on the local Spark session, bound to this workspace's lakehouses)".into()),
            menu: vec![
                Menu::item("Open notebook", act(FabricAction::OpenNotebook { item_id: nb.id.clone(), copy: false })),
                Menu::item("Open a copy", act(FabricAction::OpenNotebook { item_id: nb.id.clone(), copy: true })),
                Menu::item("Open in Fabric portal", url_eff(nb.portal_url.clone())),
            ],
            a11y: format!("fabric notebook {}", nb.name),
            ..Row::tree(depth, "", nb.name.clone())
        }));
    }
    for m in c.models.iter().filter(|i| c.place(&i.folder_id) == folder) {
        model_row(state, theme, m, depth, lines);
    }
}

fn model_row(state: &AppState, theme: &Theme, m: &Other, depth: usize, lines: &mut Vec<Line>) {
    let expanded = state.fabric.expanded_models.contains(&m.id);
    let key = m.target.key();
    let catalog = state.model_catalogs.get(&key);
    let sub = match catalog {
        Some(Loadable::Loaded(c)) => format!("semantic model · {} tables · {} measures", c.tables.len(), c.measure_count()),
        Some(Loadable::Loading) => "semantic model · loading…".to_string(),
        _ => "semantic model".to_string(),
    };
    lines.push(Line::Row(Row {
        chevron: Some(expanded),
        icon: Some(ph::CUBE),
        detail: Some(sub),
        click: Some(act(FabricAction::ToggleModel { item_id: m.id.clone() })),
        dbl: Some(act(FabricAction::DaxQuery { item_id: m.id.clone() })),
        tip: Some("Click: the model explorer. Double-click: a DAX query tab (runs through the Power BI Arrow query API as the signed-in account)".into()),
        menu: vec![
            Menu::item("New DAX query", act(FabricAction::DaxQuery { item_id: m.id.clone() })),
            Menu::item("Explore", act(FabricAction::Explore { item_id: m.id.clone() })),
            Menu::item(if expanded { "Hide model" } else { "Explore model" }, act(FabricAction::ToggleModel { item_id: m.id.clone() })),
            Menu::Sep,
            Menu::item("Copy connection string", copy_eff(m.target.connection_string())),
            Menu::item("Open in Fabric portal", url_eff(m.portal_url.clone())),
        ],
        a11y: format!("fabric semantic model {}", m.name),
        ..Row::tree(depth, "", m.name.clone())
    }));
    if expanded {
        let wrap: super::model_tree::Wrap = Rc::new(|a: ModelAction| act(FabricAction::Model(a)));
        super::model_tree::lines(theme, &m.target, catalog, &state.model_tree_expanded, state.model_show_hidden, depth + 1, &wrap, lines);
    }
}

/// One item row. `expandable` rows get a chevron that opens the inline object explorer.
#[allow(clippy::too_many_arguments)]
fn item_row(state: &AppState, theme: &Theme, studio: bool, item_id: &str, name: &str, kind: Option<&'static str>, subtitle: Option<&str>, pinned: bool, known: bool, depth: usize, expandable: bool, lines: &mut Vec<Line>, pending: &mut Vec<FabricAction>) {
    let expanded = expandable && state.fabric.expanded_items.contains(item_id);
    let provisioning = state.fabric.details.get(item_id).and_then(|d| d.get()).and_then(|t| t.provisioning.clone());
    let not_ready = provisioning.as_deref().map(|p| !p.eq_ignore_ascii_case("Success")).unwrap_or(false);
    let sub = match (subtitle, kind) {
        (Some(s), Some(k)) => format!("{k} · {s}"),
        (Some(s), None) => s.to_string(),
        (None, Some(k)) => k.to_string(),
        _ => String::new(),
    };
    let sub = if not_ready { format!("{sub} · provisioning") } else if !known { format!("{sub} · not found") } else { sub };
    let id = item_id.to_string();
    let is_lakehouse = kind == Some(LAKEHOUSE);
    let mut menu = vec![Menu::item_if("Open query", known, act(FabricAction::Open { item_id: id.clone() }))];
    if expandable {
        menu.push(Menu::item_if(if expanded { "Collapse" } else { "Explore objects" }, known, act(FabricAction::ToggleItem { item_id: id.clone() })));
    }
    let pid = state.fabric.explorer_profile(item_id);
    if expanded {
        if let Some(database) = state.library.profile(pid).and_then(|p| p.database.clone()) {
            menu.push(Menu::item("Refresh objects", act(FabricAction::Tree(TreeAction::RefreshDatabase { profile: pid, database }))));
        }
    }
    menu.push(Menu::item(if pinned { "Unpin" } else { "Pin" }, act(FabricAction::TogglePin { item_id: id.clone() })));
    menu.push(Menu::Sep);
    if is_lakehouse {
        menu.push(Menu::item("New Spark SQL query", act(FabricAction::SparkQuery { item_id: id.clone() })));
        menu.push(Menu::item_if("Export results here…", known, act(FabricAction::ExportHere { item_id: id.clone() })));
    }
    let insights = matches!(kind, Some(LAKEHOUSE | "Warehouse" | SQL_ENDPOINT | "Mirrored database"));
    if insights && studio {
        let subs: Vec<Menu> = Insights::ALL.into_iter().map(|k| Menu::named(k.title(), format!("fabric studio insights {}", k.key()), known, act(FabricAction::Insights { item_id: id.clone(), kind: k }))).collect();
        menu.push(Menu::Sub("Query Insights".into(), Rc::new(subs)));
    }
    if is_lakehouse && studio {
        menu.push(Menu::named("Check SQL endpoint drift", "fabric studio drift", known, act(FabricAction::Drift { item_id: id.clone() })));
    }
    menu.push(Menu::item_if("Save to Servers…", known, act(FabricAction::SaveToServers { item_id: id.clone() })));
    menu.push(Menu::item_if("Copy connection string", known, act(FabricAction::CopyConnectionString { item_id: id.clone() })));
    menu.push(Menu::item_if("Open in Fabric portal", known, act(FabricAction::OpenInPortal { item_id: id.clone() })));
    let muted = theme.muted_foreground;
    lines.push(Line::Row(Row {
        chevron: (expandable && known).then_some(expanded),
        chevron_click: (expandable && known).then(|| (format!("fabric expand {name}"), act(FabricAction::ToggleItem { item_id: id.clone() }))),
        icon: Some(kind.map(kind_icon).unwrap_or(ph::DATABASE)),
        icon_color: Some(if not_ready { muted } else { theme.primary }),
        label_color: (!known).then_some(muted),
        detail: Some(sub).filter(|s| !s.is_empty()),
        trailing: pinned.then_some(ph::PUSH_PIN),
        dbl: known.then(|| act(FabricAction::Open { item_id: id.clone() })),
        tip: Some("Double-click: open a query · chevron: explore objects · right-click: more".into()),
        menu,
        a11y: format!("fabric item {name}"),
        ..Row::tree(depth, "", name.to_string())
    }));
    if !expanded {
        return;
    }
    // inline object explorer: an item *is* one database on the workspace's shared SQL endpoint,
    // so expanding it shows that database's folders directly
    let Some(profile) = state.library.profile(pid).cloned() else {
        lines.push(Line::loading(depth + 2, "Fetching connection details…"));
        return;
    };
    let db_name = profile.database.clone().unwrap_or_default();
    let node = state.library.servers.get(&pid);
    let connected = node.map(|n| n.creds.is_some()).unwrap_or(false);
    let connect_error = match (node.map(|n| &n.databases), connected) {
        (Some(Loadable::Failed(e)), false) => Some(e.lines().next().unwrap_or("").to_string()),
        _ => None,
    };
    if let Some(err) = connect_error {
        lines.push(Line::error(depth + 2, err));
    } else if !connected {
        lines.push(Line::loading(depth + 2, "Connecting…"));
    } else {
        let needs = node.and_then(|n| n.db_nodes.get(&db_name)).map(|d| d.objects.needs_load()).unwrap_or(true);
        if needs {
            pending.push(FabricAction::Tree(TreeAction::ExpandDatabase { profile: pid, database: db_name.clone() }));
        }
        let wrap: super::objects::Wrap = Rc::new(|t: TreeAction| act(FabricAction::Tree(t)));
        super::objects::lines(state, theme, &profile, &db_name, depth + 1, &wrap, lines);
    }
}
