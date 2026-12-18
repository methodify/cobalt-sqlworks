//! The pickers: a lakehouse for Spark SQL, a semantic model for DAX / Explore, and the Diff setup
//! over two local tables.

use super::{buttons, card, closed, dropdown, note, quiet, row, text};
use crate::app::CobaltView;
use crate::kit::{icon, ph};
use cobalt_core::ColumnInfo;
use cobalt_workbench::state::{Dialog, Loadable, ModelSource, NotebookFabric, SidebarView, ToastKind};
use cobalt_workbench::{drop, fabric, localq, sparkq, tabular_root, tabularq};
use gpui_kit::component::{
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    h_flex,
    input::Input,
    v_flex, ActiveTheme as _, Disableable as _, Sizable as _,
};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

type Cx<'a> = Context<'a, CobaltView>;

fn cancel_button(cx: &mut Cx) -> Button {
    Button::new("cancel-dialog").label("Cancel").on_click(cx.listener(|v, _, window, cx| super::cancel(v, window, cx)))
}

/// A column of a two-column picker: a heading and a scrolling list.
fn column(id: &'static str, heading: &'static str, max_h: f32, rows: Vec<AnyElement>) -> Div {
    v_flex().flex_1().min_w_0().gap_1().child(div().text_sm().font_weight(FontWeight::BOLD).child(heading)).child(v_flex().id(id).max_h(px(max_h)).overflow_y_scroll().children(rows))
}

/// Show the Fabric panel (the pickers' "Open the Fabric panel").
fn open_fabric(v: &mut CobaltView, cx: &mut Cx) {
    v.wb.state.sidebar_visible = true;
    v.wb.state.sidebar_view = SidebarView::Fabric;
    v.op(|s, c| fabric::on_panel_shown(s, c), cx);
}

// ---- Spark lakehouse ----

pub fn spark_lakehouse(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::SparkLakehouse { tab_index, workspace } = &v.wb.state.dialog else { unreachable!() };
    let (tab_index, workspace) = (*tab_index, workspace.clone());
    let signed_in = v.wb.state.fabric.slot.is_some();
    let workspaces: Vec<(String, String)> = v.wb.state.fabric.workspaces.get().map(|l| l.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
    // load what the lists need (as the egui dialog does each frame)
    if signed_in && workspaces.is_empty() && v.wb.state.fabric.workspaces.get().is_none() && !v.wb.state.fabric.workspaces.is_loading() {
        quiet(v, |s, c| fabric::load_workspaces(s, c));
    }
    if let Some(ws) = workspace.clone() {
        if v.wb.state.fabric.lakehouses(&ws).is_none() && !v.wb.state.fabric.items.get(&ws).map(|l| l.is_loading()).unwrap_or(false) {
            quiet(v, |s, c| fabric::load_items(s, c, &ws));
        }
    }
    let lakehouses = workspace.as_ref().and_then(|w| v.wb.state.fabric.lakehouses(w));
    let theme = cx.theme().clone();
    let faint = |t: &'static str| note(t, cx).into_any_element();
    let mut ws_rows: Vec<AnyElement> = Vec::new();
    if workspaces.is_empty() && signed_in {
        ws_rows.push(faint("Loading workspaces…"));
    }
    for (i, (id, name)) in workspaces.into_iter().enumerate() {
        let sel = workspace.as_deref() == Some(id.as_str());
        ws_rows.push(
            row(("spark-ws", i), name.clone(), sel, cx)
                .child(name)
                .on_click(cx.listener(move |v, _, _, cx| {
                    if let Dialog::SparkLakehouse { workspace, .. } = &mut v.wb.state.dialog {
                        *workspace = Some(id.clone());
                    }
                    cx.notify();
                }))
                .into_any_element(),
        );
    }
    let mut lh_rows: Vec<AnyElement> = Vec::new();
    match (&workspace, lakehouses) {
        (None, _) => lh_rows.push(faint("Pick a workspace")),
        (Some(_), None) => lh_rows.push(faint("Loading lakehouses…")),
        (Some(ws), Some(lhs)) => {
            if lhs.is_empty() {
                lh_rows.push(faint("No lakehouses in this workspace"));
            }
            for (i, (name, id)) in lhs.into_iter().enumerate() {
                let ws = ws.clone();
                lh_rows.push(
                    row(("spark-lh", i), format!("lakehouse {name}"), false, cx)
                        .child(icon(ph::DROP))
                        .child(name)
                        .on_click(cx.listener(move |v, _, window, cx| {
                            v.wb.state.dialog = Dialog::None;
                            let binding = NotebookFabric { workspace_id: ws.clone(), lakehouse_id: Some(id.clone()), write_mode: "sandbox".into(), preload: false };
                            v.op(
                                |s, c| match tab_index.filter(|&i| s.tabs.get(i).map(|t| t.spark.is_some()).unwrap_or(false)) {
                                    Some(i) => sparkq::set_binding(s, c, i, Some(binding)),
                                    None => {
                                        sparkq::new_tab(s, c, Some(binding), None, None);
                                    }
                                },
                                cx,
                            );
                            closed(v, window, cx);
                        }))
                        .into_any_element(),
                );
            }
        }
    }
    card(v, if tab_index.is_some() { "Bind a lakehouse" } else { "New Spark SQL query on a lakehouse" }, 560., window, cx)
        .child(note("The session sees the workspace's lakehouses; the one you pick is the default for unqualified names.", cx))
        .when(!signed_in, |d| {
            d.child(div().text_sm().text_color(theme.warning).child("Sign in on the Fabric panel first.")).child(Button::new("open-fabric").label("Open the Fabric panel").on_click(cx.listener(|v, _, _, cx| open_fabric(v, cx))))
        })
        .child(h_flex().gap_3().items_start().child(column("spark-lh-ws", "Workspace", 300., ws_rows)).child(column("spark-lh-lh", "Lakehouse", 300., lh_rows)))
        .child(div().h(px(1.)).bg(theme.border))
        .child(buttons().child(cancel_button(cx)))
        .into_any_element()
}

// ---- Semantic model ----

/// The models of the selected source (label, target, endpoint id), or a status line.
enum Models<T, P> {
    Ready(Vec<(String, T, Option<P>)>),
    Loading,
    Failed(String),
    None,
}

pub fn choose_model(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    quiet(v, |s, c| tabular_root::ensure_loaded(s, c));
    let Dialog::ChooseModel { tab_index, explore, source, search, .. } = &v.wb.state.dialog else { unreachable!() };
    let (tab_index, explore, source, search) = (*tab_index, *explore, source.clone(), search.clone());
    let (filter_box, filter_new) = text(v, "model-filter", &search, "Filter", window, cx);
    let search = match (filter_new, &mut v.wb.state.dialog) {
        (Some(n), Dialog::ChooseModel { search, .. }) => {
            *search = n.clone();
            n
        }
        _ => search,
    };
    let st = &v.wb.state;
    let signed_in = st.fabric.slot.is_some();
    let workspaces: Vec<(String, String)> = st.fabric.workspaces.get().map(|l| l.iter().map(|w| (w.id.clone(), w.display_name.clone())).collect()).unwrap_or_default();
    let profiles: Vec<_> = st.tabular.profiles.iter().map(|p| (p.id, p.name.clone(), p.kind_label())).collect();
    let rebinding = tab_index.and_then(|i| st.tabs.get(i)).and_then(|t| t.tabular.as_ref()).map(|tt| tt.target.key());
    let recent = quiet(v, |_, c| tabularq::recent_models(c));
    let st = &v.wb.state;
    let models = match &source {
        Some(ModelSource::Recent) => Models::Ready(recent.iter().map(|r| (format!("{}   {}", r.target.model(), r.target.host_label()), r.target.clone(), r.profile)).collect()),
        Some(ModelSource::Workspace(ws)) => match st.fabric.semantic_models.get(ws) {
            Some(Loadable::Loaded(items)) => Models::Ready(items.iter().filter(|i| i.is_semantic_model()).map(|i| (i.display_name.clone(), st.fabric.model_target(i), None)).collect()),
            Some(Loadable::Loading) => Models::Loading,
            Some(Loadable::Failed(e)) => Models::Failed(e.clone()),
            _ => Models::None,
        },
        Some(ModelSource::Profile(id)) => match (st.tabular.profile(*id), st.tabular.catalogs.get(id)) {
            (Some(p), Some(Loadable::Loaded(names))) => Models::Ready(names.iter().map(|n| (n.clone(), p.target_for(n), Some(*id))).collect()),
            (Some(_), Some(Loadable::Loading)) => Models::Loading,
            (Some(_), Some(Loadable::Failed(e))) => Models::Failed(e.clone()),
            _ => Models::None,
        },
        None => Models::None,
    };
    // load what the lists need (as the egui dialog does each frame)
    if signed_in && workspaces.is_empty() && st.fabric.workspaces.get().is_none() && !st.fabric.workspaces.is_loading() {
        quiet(v, |s, c| fabric::load_workspaces(s, c));
    }
    match &source {
        Some(ModelSource::Workspace(ws)) if signed_in && v.wb.state.fabric.semantic_models.get(ws).map(|l| l.needs_load()).unwrap_or(true) => {
            let ws = ws.clone();
            quiet(v, |s, c| fabric::load_items(s, c, &ws));
        }
        Some(ModelSource::Profile(id)) if v.wb.state.tabular.catalogs.get(id).map(|l| l.needs_load()).unwrap_or(true) => {
            let id = *id;
            quiet(v, |s, c| tabular_root::load_catalogs(s, c, id, false));
        }
        _ => {}
    }

    let theme = cx.theme().clone();
    let set_source = |src: ModelSource| {
        move |v: &mut CobaltView, _: &ClickEvent, _: &mut Window, cx: &mut Cx| {
            if let Dialog::ChooseModel { source, .. } = &mut v.wb.state.dialog {
                *source = Some(src.clone());
            }
            cx.notify();
        }
    };
    // the sources
    let mut src_rows: Vec<AnyElement> = Vec::new();
    if !recent.is_empty() {
        src_rows.push(row("src-recent", "model source recent", source == Some(ModelSource::Recent), cx).child(icon(ph::CLOCK)).child("Recent models").on_click(cx.listener(set_source(ModelSource::Recent))).into_any_element());
    }
    src_rows.push(note("Fabric workspaces", cx).mt_1().into_any_element());
    if !signed_in {
        src_rows.push(div().text_xs().text_color(theme.warning).child("Sign in on the Fabric panel to list them.").into_any_element());
        src_rows.push(Button::new("open-fabric").xsmall().label("Open the Fabric panel").on_click(cx.listener(|v, _, _, cx| open_fabric(v, cx))).into_any_element());
    } else if workspaces.is_empty() {
        src_rows.push(note("Loading workspaces…", cx).into_any_element());
    }
    for (i, (id, name)) in workspaces.into_iter().enumerate() {
        let src = ModelSource::Workspace(id);
        src_rows.push(row(("src-ws", i), format!("model source {name}"), source.as_ref() == Some(&src), cx).child(name).on_click(cx.listener(set_source(src))).into_any_element());
    }
    src_rows.push(note("Analysis Services", cx).mt_1().into_any_element());
    for (i, (id, name, kind)) in profiles.into_iter().enumerate() {
        let src = ModelSource::Profile(id);
        src_rows.push(row(("src-as", i), format!("model source {name}"), source.as_ref() == Some(&src), cx).child(name).tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(kind).build(window, cx)).on_click(cx.listener(set_source(src))).into_any_element());
    }
    src_rows.push(
        Button::new("add-endpoint")
            .ghost()
            .xsmall()
            .tooltip("Azure Analysis Services, an HTTP (msmdpump) endpoint, or a Power BI workspace over XMLA")
            .accessibility_label("Add an endpoint…")
            .child(h_flex().gap_1().child(icon(ph::PLUS)).child("Add an endpoint…"))
            .on_click(cx.listener(|v, _, window, cx| {
                v.wb.state.dialog = Dialog::None;
                tabular_root::edit_dialog(&mut v.wb.state, None);
                closed(v, window, cx);
            }))
            .into_any_element(),
    );
    // the models
    let mut model_rows: Vec<AnyElement> = Vec::new();
    match models {
        Models::None if source.is_none() => model_rows.push(note("Pick a workspace or an endpoint", cx).into_any_element()),
        Models::None | Models::Loading => model_rows.push(note("Loading models…", cx).into_any_element()),
        Models::Failed(e) => model_rows.push(h_flex().gap_1().text_xs().text_color(theme.warning).child(icon(ph::WARNING)).child(e).into_any_element()),
        Models::Ready(list) => {
            let needle = search.trim().to_lowercase();
            let empty = list.is_empty();
            let mut shown = 0;
            for (i, (label, target, profile)) in list.into_iter().enumerate() {
                if !needle.is_empty() && !label.to_lowercase().contains(&needle) {
                    continue;
                }
                shown += 1;
                let current = rebinding.as_deref() == Some(target.key().as_str());
                let a11y = format!("model {}", target.model());
                model_rows.push(
                    row(("model", i), a11y, false, cx)
                        .when(current, |d| d.text_color(theme.accent))
                        .child(icon(ph::CUBE))
                        .child(label)
                        .on_click(cx.listener(move |v, _, window, cx| {
                            let Dialog::ChooseModel { tab_index, explore, file, .. } = std::mem::take(&mut v.wb.state.dialog) else { return };
                            let target = target.clone();
                            v.op(
                                |s, c| {
                                    let i = tabularq::choose(s, c, tab_index, explore, target, profile);
                                    s.active_tab = Some(i);
                                    if let Some(p) = &file {
                                        // a dropped query file waiting for its model
                                        drop::load_into_tab(s, c, i, p);
                                    }
                                },
                                cx,
                            );
                            closed(v, window, cx);
                        }))
                        .into_any_element(),
                );
            }
            if shown == 0 {
                model_rows.push(note(if empty { "No semantic models here" } else { "No model matches the filter" }, cx).into_any_element());
            }
        }
    }
    let title = match (tab_index, explore) {
        (Some(_), true) => "Explore another semantic model",
        (Some(_), false) => "Query another semantic model",
        (None, true) => "Explore a semantic model",
        (None, false) => "New DAX query on a semantic model",
    };
    let sub = if tab_index.is_some() && explore { "The wells start over on the new model; the tab keeps its title and settings." } else { "A Power BI / Fabric semantic model from a workspace, or a model of a saved Analysis Services endpoint." };
    card(v, title, 620., window, cx)
        .child(note(sub, cx))
        .child(
            h_flex()
                .gap_3()
                .items_start()
                .child(column("choose-model-src", "From", 320., src_rows))
                .child(v_flex().flex_1().min_w_0().gap_1().child(div().text_sm().font_weight(FontWeight::BOLD).child("Semantic model")).child(Input::new(&filter_box).small().aria_label("model filter")).child(v_flex().id("choose-model-models").max_h(px(296.)).overflow_y_scroll().children(model_rows))),
        )
        .child(div().h(px(1.)).bg(theme.border))
        .child(buttons().child(cancel_button(cx)))
        .into_any_element()
}

// ---- Diff two local tables ----

// TODO(shared): `cobalt_local::diff::{shared_columns, guess_keys}` — this crate has no cobalt-local
// dependency; copied verbatim.
fn shared_columns(a: &[ColumnInfo], b: &[ColumnInfo]) -> Vec<String> {
    a.iter().filter(|c| b.iter().any(|d| d.name.eq_ignore_ascii_case(&c.name))).map(|c| c.name.clone()).collect()
}

fn guess_keys(a: &[ColumnInfo], b: &[ColumnInfo]) -> Vec<String> {
    let shared = shared_columns(a, b);
    let pk: Vec<String> = a.iter().filter(|c| c.in_primary_key && shared.iter().any(|s| s == &c.name)).map(|c| c.name.clone()).collect();
    if !pk.is_empty() {
        return pk;
    }
    let score = |n: &str| -> u8 {
        let l = n.to_ascii_lowercase();
        if l == "id" {
            4
        } else if l.ends_with("_id") || l.ends_with("id") {
            3
        } else if l.ends_with("key") || l.ends_with("code") {
            2
        } else {
            0
        }
    };
    let best = shared.iter().max_by_key(|n| score(n)).filter(|n| score(n) > 0).cloned();
    match best {
        Some(k) => vec![k],
        None => shared.first().cloned().into_iter().collect(),
    }
}

/// Columns of a local table by name.
fn columns(v: &CobaltView, name: &str) -> Vec<ColumnInfo> {
    v.wb.local.tables().into_iter().find(|t| t.name == name).map(|t| t.columns).unwrap_or_default()
}

pub fn diff_setup(v: &mut CobaltView, window: &mut Window, cx: &mut Cx) -> AnyElement {
    let Dialog::DiffSetup { a, b, keys, compare } = &v.wb.state.dialog else { unreachable!() };
    let (a, b, keys, compare) = (a.clone(), b.clone(), keys.clone(), compare.clone());
    let names: Vec<(String, String)> = v.wb.local.tables().into_iter().map(|t| (t.name.clone(), t.name)).collect();
    let shared = shared_columns(&columns(v, &a), &columns(v, &b));
    let theme = cx.theme().clone();
    let pick = |which: &'static str, current: &String, cx: &mut Cx| {
        let is_a = which == "diff-a";
        h_flex().gap_2().child(div().w(px(60.)).text_sm().child(if is_a { "A (was)" } else { "B (now)" })).child(dropdown(which, which, names.clone(), current, current.clone(), 300., move |v, n: String| {
            let (a, b) = match &mut v.wb.state.dialog {
                Dialog::DiffSetup { a, b, .. } => {
                    if is_a {
                        *a = n;
                    } else {
                        *b = n;
                    }
                    (a.clone(), b.clone())
                }
                _ => return,
            };
            // a new table: guess the keys again
            let guessed = guess_keys(&columns(v, &a), &columns(v, &b));
            if let Dialog::DiffSetup { keys, compare, .. } = &mut v.wb.state.dialog {
                *keys = guessed;
                compare.clear();
            }
        }, cx))
    };
    let pick_a = pick("diff-a", &a, cx);
    let pick_b = pick("diff-b", &b, cx);
    let mut body = v_flex().gap_2().child(pick_a).child(pick_b);
    if shared.is_empty() {
        body = body.child(div().text_sm().text_color(theme.warning).child("These tables share no column names; a diff needs at least one shared key column."));
    } else {
        let key_boxes = h_flex().flex_wrap().gap_3().children(shared.iter().enumerate().map(|(i, c)| {
            let c2 = c.clone();
            Checkbox::new(("diff-key", i)).label(c.clone()).accessibility_label(format!("diff key {c}")).checked(keys.iter().any(|k| k == c)).on_click(cx.listener(move |v, on: &bool, _, cx| {
                if let Dialog::DiffSetup { keys, .. } = &mut v.wb.state.dialog {
                    if *on {
                        keys.push(c2.clone());
                    } else {
                        keys.retain(|k| *k != c2);
                    }
                }
                cx.notify();
            }))
        }));
        let compare_boxes = h_flex().flex_wrap().gap_3().children(shared.iter().filter(|c| !keys.iter().any(|k| k == *c)).enumerate().map(|(i, c)| {
            let c2 = c.clone();
            Checkbox::new(("diff-compare", i)).label(c.clone()).checked(compare.iter().any(|k| k == c)).on_click(cx.listener(move |v, on: &bool, _, cx| {
                if let Dialog::DiffSetup { compare, .. } = &mut v.wb.state.dialog {
                    if *on {
                        compare.push(c2.clone());
                    } else {
                        compare.retain(|k| *k != c2);
                    }
                }
                cx.notify();
            }))
        }));
        body = body
            .child(div().text_sm().font_weight(FontWeight::BOLD).child("Key columns (rows match on these)"))
            .child(key_boxes)
            .child(div().text_sm().font_weight(FontWeight::BOLD).child("Compared columns (none ticked = every other shared column)"))
            .child(compare_boxes);
    }
    let ok = !keys.is_empty() && a != b;
    card(v, "Diff two local tables", 560., window, cx)
        .child(note("Rows only in B are added, only in A removed; rows in both whose compared columns differ are changed (nulls equal). The result lands in a Diff tab with the rows tinted and a chip per class.", cx))
        .child(body)
        .child(
            buttons()
                .child(Button::new("diff-go").primary().label("Diff").accessibility_label("diff go").disabled(!ok).on_click(cx.listener(|v, _, window, cx| {
                    let Dialog::DiffSetup { a, b, keys, compare } = std::mem::take(&mut v.wb.state.dialog) else { return };
                    // TODO(shared): `cobalt_local::diff::DiffSpec` cannot be named here; it is built
                    // from its serde form.
                    let spec = serde_json::from_value(serde_json::json!({ "a": a, "b": b, "keys": keys, "compare": compare })).expect("a DiffSpec");
                    v.op(
                        |s, c| {
                            if let Err(e) = localq::new_diff_tab(s, c, spec) {
                                c.toast(ToastKind::Warning, e);
                            }
                        },
                        cx,
                    );
                    closed(v, window, cx);
                })))
                .child(cancel_button(cx)),
        )
        .into_any_element()
}
