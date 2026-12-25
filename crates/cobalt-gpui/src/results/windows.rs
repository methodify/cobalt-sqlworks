//! The results windows over the app, for the active tab: the funnel's filter popup, Top values,
//! the filter builder, the column profile, the Edit Row form, conditional formatting and the
//! cell viewer. Each edits the workbench's `GridState` (or raises a `ResultsAction`), the way
//! the egui windows do.

use super::{act, clip, count, float_window, icon_button, popup_window, plain_fmt, rgb, view, view_fmt, view_mut};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::condfmt::{CmpOp, CondRule, Rgb};
use cobalt_core::{KeyInfo, SqlType};
use cobalt_results::{ColumnFilter, FilterOp};
use cobalt_workbench::actions::ResultsAction;
use cobalt_workbench::results::condfmt::{COLORS, SCALES};
use cobalt_workbench::results::filters::CondOp;
use cobalt_workbench::results::rowform::{key_of_column, LinkKind};
use cobalt_workbench::state::{FilterCond, Loadable, TableLinks};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::input::Input;
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::rc::Rc;

/// Every results window open on tab `idx`.
pub(crate) fn render(v: &mut CobaltView, idx: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    let mut out = Vec::new();
    let Some(n) = v.wb.state.tabs.get(idx).and_then(|t| t.run.as_ref()).map(|r| r.result_sets.len()) else { return out };
    for set in 0..n {
        let slot = out.len();
        if let Some(el) = filter_popup(v, idx, set, slot, window, cx) {
            out.push(el);
        }
        let slot = out.len();
        if let Some(el) = top_values(v, idx, set, slot, cx) {
            out.push(el);
        }
        let slot = out.len();
        if let Some(el) = builder(v, idx, set, slot, window, cx) {
            out.push(el);
        }
        let slot = out.len();
        if let Some(el) = profile(v, idx, set, slot, cx) {
            out.push(el);
        }
        let slot = out.len();
        if let Some(el) = row_form(v, idx, set, slot, window, cx) {
            out.push(el);
        }
        let slot = out.len();
        if let Some(el) = cond_window(v, idx, set, slot, window, cx) {
            out.push(el);
        }
    }
    let slot = out.len();
    if let Some(el) = super::viewer::render(v, idx, slot, cx) {
        out.push(el);
    }
    out
}

/// A button that opens a menu of choices; picking one runs `pick` on the window.
pub(crate) fn choice<T: Clone + 'static>(id: impl Into<ElementId>, label: impl Into<SharedString>, a11y: impl Into<SharedString>, options: Vec<(String, T, bool)>, pick: impl Fn(&mut CobaltView, T) + 'static, cx: &mut Context<CobaltView>) -> impl IntoElement {
    choice_tips(id, label, a11y, options, |_| None, pick, cx)
}

/// [`choice`] with a tooltip on the choices `tip` has one for.
pub(crate) fn choice_tips<T: Clone + 'static>(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    a11y: impl Into<SharedString>,
    options: Vec<(String, T, bool)>,
    tip: impl Fn(&T) -> Option<&'static str> + 'static,
    pick: impl Fn(&mut CobaltView, T) + 'static,
    cx: &mut Context<CobaltView>,
) -> impl IntoElement {
    let host = cx.weak_entity();
    let pick = Rc::new(pick);
    let options = Rc::new(options);
    Button::new(id).xsmall().outline().label(label).accessibility_label(a11y).on_click(crate::kit::invoke_opens).dropdown_menu(move |mut menu, _, _| {
        for (text, value, checked) in options.iter() {
            let (host, pick, value) = (host.clone(), pick.clone(), value.clone());
            let entry = match tip(&value) {
                Some(t) => crate::kit::tip_item(text.clone(), t, false),
                None => PopupMenuItem::new(text.clone()),
            };
            menu = menu.item(entry.checked(*checked).on_click(move |_, _, cx| {
                let _ = host.update(cx, |v, cx| {
                    pick(v, value.clone());
                    cx.notify();
                });
            }));
        }
        menu.scrollable(true).max_h(px(360.))
    })
}

fn input_key(v: &CobaltView, idx: usize, set: usize, what: &str) -> String {
    format!("{}:{set}:{what}", v.wb.state.tabs[idx].id)
}

// ---------------------------------------------------------------------------------------------
// The funnel's filter popup
// ---------------------------------------------------------------------------------------------

const CONDITION_OPS: &[&str] = &["(none)", "contains", "not contains", "equals", "not equals", "starts with", "ends with", ">", ">=", "<", "<=", "between", "is NULL", "is not NULL"];

/// The values the search keeps, by index.
fn visible_values(v: &CobaltView, idx: usize, set: usize) -> Vec<usize> {
    let Some(fp) = view(v, idx, set).and_then(|vw| vw.grid.filter_popup.as_ref()) else { return Vec::new() };
    let search = fp.search.to_lowercase();
    fp.values.iter().enumerate().filter(|(_, (val, _))| search.is_empty() || val.to_lowercase().contains(&search)).map(|(i, _)| i).collect()
}

fn filter_popup(v: &mut CobaltView, idx: usize, set: usize, slot: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let k_v1 = input_key(v, idx, set, "fp-v1");
    let k_v2 = input_key(v, idx, set, "fp-v2");
    let k_search = input_key(v, idx, set, "fp-search");
    let (inputs, state) = (&mut v.grid_ui.inputs, &mut v.wb.state);
    let vw = state.tabs[idx].run.as_mut()?.result_sets.get_mut(set)?;
    let name = vw.rs.columns.get(vw.grid.filter_popup.as_ref()?.column).map(|c| c.name.clone()).unwrap_or_default();
    let fp = vw.grid.filter_popup.as_mut()?;
    let op = fp.condition_op;
    let i1 = (1..=11).contains(&op).then(|| inputs.bind(&k_v1, &mut fp.condition_value, "", window, cx));
    let i2 = (op == 11).then(|| inputs.bind(&k_v2, &mut fp.condition_value2, "", window, cx));
    let search = inputs.bind(&k_search, &mut fp.search, "Search values", window, cx);
    let truncated = fp.truncated;
    let visible = visible_values(v, idx, set);
    let n = visible.len();
    let list = uniform_list(
        "fp-values",
        n,
        cx.processor(move |v: &mut CobaltView, range: std::ops::Range<usize>, _, cx| {
            let visible = visible_values(v, idx, set);
            let Some(fp) = view(v, idx, set).and_then(|vw| vw.grid.filter_popup.as_ref()) else { return Vec::new() };
            range
                .filter_map(|vi| {
                    let i = *visible.get(vi)?;
                    let (val, n) = fp.values.get(i)?;
                    let on = fp.checked.contains(val);
                    let label = if val.is_empty() { "(Blank)".to_string() } else { clip(val, 80) };
                    let val = val.clone();
                    Some(
                        Checkbox::new(("fp-value", vi))
                            .label(format!("{label}   ({n})"))
                            .checked(on)
                            .on_click(cx.listener(move |v, on: &bool, _, cx| {
                                if let Some(fp) = view_mut(v, idx, set).and_then(|vw| vw.grid.filter_popup.as_mut()) {
                                    if *on {
                                        fp.checked.insert(val.clone());
                                    } else {
                                        fp.checked.remove(&val);
                                    }
                                }
                                cx.notify();
                            }))
                            .into_any_element(),
                    )
                })
                .collect()
        }),
    )
    .h(px(240.));
    let ops: Vec<(String, usize, bool)> = CONDITION_OPS.iter().enumerate().map(|(i, s)| (s.to_string(), i, i == op)).collect();
    let body = v_flex()
        .gap_2()
        .child(
            h_flex().gap_2().child("Condition").child(choice("fp-op", CONDITION_OPS[op], "filter condition", ops, move |v, i| {
                if let Some(fp) = view_mut(v, idx, set).and_then(|vw| vw.grid.filter_popup.as_mut()) {
                    fp.condition_op = i;
                }
            }, cx)),
        )
        .when(i1.is_some(), |d| {
            d.child(
                h_flex()
                    .gap_2()
                    .children(i1.map(|i| div().w(px(130.)).child(Input::new(&i).xsmall().aria_label("filter condition value"))))
                    .when_some(i2, |d, i| d.child("and").child(div().w(px(130.)).child(Input::new(&i).xsmall().aria_label("filter condition value 2")))),
            )
        })
        .child(div().h(px(1.)).bg(theme.border))
        .child(h_flex().gap_2().child(crate::kit::icon(ph::MAGNIFYING_GLASS)).child(div().flex_1().child(Input::new(&search).xsmall().aria_label("search values"))))
        .child(
            h_flex()
                .gap_2()
                .child(Button::new("fp-all").xsmall().label("Select all").on_click(cx.listener(move |v, _, _, cx| {
                    let visible = visible_values(v, idx, set);
                    if let Some(fp) = view_mut(v, idx, set).and_then(|vw| vw.grid.filter_popup.as_mut()) {
                        for i in visible {
                            let val = fp.values[i].0.clone();
                            fp.checked.insert(val);
                        }
                    }
                    cx.notify();
                })))
                .child(Button::new("fp-none").xsmall().label("Clear").on_click(cx.listener(move |v, _, _, cx| {
                    let visible = visible_values(v, idx, set);
                    if let Some(fp) = view_mut(v, idx, set).and_then(|vw| vw.grid.filter_popup.as_mut()) {
                        for i in visible {
                            let val = fp.values[i].0.clone();
                            fp.checked.remove(&val);
                        }
                    }
                    cx.notify();
                })))
                .when(truncated, |d| d.child(div().text_xs().text_color(theme.warning).child("showing first 2,000 values"))),
        )
        .child(div().id("fp-list").border_1().border_color(theme.border).rounded_md().child(list))
        .child(
            h_flex()
                .gap_2()
                .child(Button::new("fp-ok").xsmall().primary().label("OK").on_click(cx.listener(move |v, _, _, cx| {
                    apply_popup(v, idx, set, cx);
                })))
                .child(Button::new("fp-clear").xsmall().label("Clear filter").on_click(cx.listener(move |v, _, _, cx| {
                    let Some(vw) = view_mut(v, idx, set) else { return };
                    let Some(col) = vw.grid.filter_popup.take().map(|p| p.column) else { return };
                    let mut spec = vw.grid.view.clone();
                    spec.filters.retain(|f| f.column != col);
                    act(v, idx, ResultsAction::ApplyView { set, spec }, cx);
                })))
                .child(Button::new("fp-cancel").xsmall().label("Cancel").on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(vw) = view_mut(v, idx, set) {
                        vw.grid.filter_popup = None;
                    }
                    cx.notify();
                }))),
        )
        .into_any_element();
    Some(popup_window(SharedString::from(format!("filter-popup-{set}")), format!("Filter: {name}"), slot, 320., body, move |v, _, _| {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.filter_popup = None;
        }
    }, cx))
}

/// OK in the filter popup: the checked values as an `In` filter (unless all are checked) and
/// the condition, replacing the column's filters.
fn apply_popup(v: &mut CobaltView, idx: usize, set: usize, cx: &mut Context<CobaltView>) {
    let Some(vw) = view_mut(v, idx, set) else { return };
    let Some(p) = vw.grid.filter_popup.take() else { return };
    let col = p.column;
    let mut spec = vw.grid.view.clone();
    spec.filters.retain(|f| f.column != col);
    if p.checked.len() != p.values.len() {
        spec.filters.push(ColumnFilter { column: col, op: FilterOp::In(p.checked.iter().map(|s| s.to_string()).collect()) });
    }
    let v1 = p.condition_value.trim().to_string();
    let v2 = p.condition_value2.trim().to_string();
    let cond = match p.condition_op {
        1 => Some(FilterOp::Contains(v1)),
        2 => Some(FilterOp::NotContains(v1)),
        3 => Some(FilterOp::Equals(v1)),
        4 => Some(FilterOp::NotEquals(v1)),
        5 => Some(FilterOp::StartsWith(v1)),
        6 => Some(FilterOp::EndsWith(v1)),
        7 => Some(FilterOp::Gt(v1)),
        8 => Some(FilterOp::Gte(v1)),
        9 => Some(FilterOp::Lt(v1)),
        10 => Some(FilterOp::Lte(v1)),
        11 => Some(FilterOp::Between(v1, v2)),
        12 => Some(FilterOp::IsNull),
        13 => Some(FilterOp::NotNull),
        _ => None,
    };
    if let Some(op) = cond {
        spec.filters.push(ColumnFilter { column: col, op });
    }
    act(v, idx, ResultsAction::ApplyView { set, spec }, cx);
}

// ---------------------------------------------------------------------------------------------
// Top values
// ---------------------------------------------------------------------------------------------

fn top_values(v: &mut CobaltView, idx: usize, set: usize, slot: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let vw = view(v, idx, set)?;
    let tv = vw.grid.top_values.as_ref()?;
    let column = tv.column;
    let name = vw.rs.columns.get(column).map(|c| c.name.clone()).unwrap_or_default();
    let t = &tv.values;
    let note = format!("{} rows{} · {} distinct · {} NULL · click a value to keep only it, × to hide it", count(t.scanned as u64), if t.capped { " (capped)" } else { "" }, count(t.distinct as u64), count(t.nulls));
    let max = t.values.first().map(|x| x.1).unwrap_or(1).max(1) as f32;
    let scanned = t.scanned;
    let rows: Vec<(String, u64)> = t.values.clone();
    let body = v_flex()
        .gap_1()
        .child(div().text_xs().text_color(theme.muted_foreground).child(note))
        .children(rows.into_iter().enumerate().map(|(i, (value, n))| {
            let shown = if value.is_empty() { "(empty)".to_string() } else { clip(&value, 40) };
            let pct = if scanned > 0 { 100.0 * n as f64 / scanned as f64 } else { 0.0 };
            let (keep, hide) = (value.clone(), value.clone());
            h_flex()
                .gap_2()
                .child(div().w(px(90.)).h(px(12.)).child(div().h_full().w(px((90. * n as f32 / max).max(1.))).rounded_sm().bg(theme.primary.opacity(0.6))))
                .child(div().w(px(110.)).text_xs().font_family(crate::fonts::mono()).text_color(theme.muted_foreground).child(format!("{:>8}  {pct:>5.1}%", count(n))))
                .child(
                    div()
                        .id(("top-value", i))
                        .role(Role::Button)
                        .aria_label(format!("top value {value}"))
                        .test_support()
                        .flex_1()
                        .hover(|s| s.text_color(theme.primary))
                        .child(shown)
                        .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::TopValueFilter { set, column, value: keep.clone(), exclude: false }, cx))),
                )
                .child(icon_button(("top-hide", i), ph::X, "Hide rows with this value", format!("top value {value} hide")).on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::TopValueFilter { set, column, value: hide.clone(), exclude: true }, cx))))
        }))
        .into_any_element();
    Some(float_window(SharedString::from(format!("top-values-{set}")), format!("Top values · {name}"), slot, 440., body, move |v, _, _| {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.top_values = None;
        }
    }, cx))
}

// ---------------------------------------------------------------------------------------------
// The filter builder
// ---------------------------------------------------------------------------------------------

/// Where a condition lives: the AND list (`None`) or an OR group.
type Group = Option<usize>;

fn conds_mut(v: &mut CobaltView, idx: usize, set: usize, g: Group) -> Option<&mut Vec<FilterCond>> {
    let b = view_mut(v, idx, set)?.grid.builder.as_mut()?;
    match g {
        None => Some(&mut b.all),
        Some(gi) => b.any.get_mut(gi),
    }
}

fn cond_rows(v: &mut CobaltView, idx: usize, set: usize, g: Group, columns: &[String], window: &mut Window, cx: &mut Context<CobaltView>) -> Vec<AnyElement> {
    let n = conds_mut(v, idx, set, g).map(|c| c.len()).unwrap_or(0);
    let gname = g.map(|gi| format!("any{gi}")).unwrap_or_else(|| "all".into());
    let mut out = Vec::new();
    for i in 0..n {
        let k1 = input_key(v, idx, set, &format!("fb-{gname}-{i}-v"));
        let k2 = input_key(v, idx, set, &format!("fb-{gname}-{i}-v2"));
        let inputs = &mut v.grid_ui.inputs;
        let Some(c) = v.wb.state.tabs[idx].run.as_mut().and_then(|r| r.result_sets.get_mut(set)).and_then(|vw| vw.grid.builder.as_mut()).and_then(|b| match g {
            None => b.all.get_mut(i),
            Some(gi) => b.any.get_mut(gi).and_then(|l| l.get_mut(i)),
        }) else {
            continue;
        };
        let (col, op) = (c.column, c.op);
        let i1 = op.takes_value().then(|| inputs.bind(&k1, &mut c.value, if op == CondOp::In { "a, b, c" } else { "value" }, window, cx));
        let i2 = (op == CondOp::Between).then(|| inputs.bind(&k2, &mut c.value2, "", window, cx));
        let col_opts: Vec<(String, usize, bool)> = columns.iter().enumerate().map(|(ci, name)| (name.clone(), ci, ci == col)).collect();
        let op_opts: Vec<(String, CondOp, bool)> = CondOp::ALL.iter().map(|o| (o.label().to_string(), *o, *o == op)).collect();
        out.push(
            h_flex()
                .id(SharedString::from(format!("fb-{gname}-{i}")))
                .gap_1()
                .child(choice(SharedString::from(format!("fb-{gname}-{i}-col")), columns.get(col).cloned().unwrap_or_default(), format!("filter builder column {}", i + 1), col_opts, move |v, ci| {
                    if let Some(c) = conds_mut(v, idx, set, g).and_then(|l| l.get_mut(i)) {
                        c.column = ci;
                    }
                }, cx))
                .child(choice(SharedString::from(format!("fb-{gname}-{i}-op")), op.label(), format!("filter builder operator {}", i + 1), op_opts, move |v, o| {
                    if let Some(c) = conds_mut(v, idx, set, g).and_then(|l| l.get_mut(i)) {
                        c.op = o;
                    }
                }, cx))
                .children(i1.map(|inp| div().w(px(if op == CondOp::Between { 90. } else { 180. })).child(Input::new(&inp).xsmall().aria_label(format!("filter builder value {}", i + 1)))))
                .when_some(i2, |d, inp| d.child("and").child(div().w(px(90.)).child(Input::new(&inp).xsmall().aria_label(format!("filter builder value 2 {}", i + 1)))))
                .child(icon_button(SharedString::from(format!("fb-{gname}-{i}-x")), ph::X, "Remove", "Remove").on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(l) = conds_mut(v, idx, set, g) {
                        if i < l.len() {
                            l.remove(i);
                        }
                    }
                    cx.notify();
                })))
                .into_any_element(),
        );
    }
    out
}

fn builder(v: &mut CobaltView, idx: usize, set: usize, slot: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let t = &v.wb.state.tabs[idx];
    // the builder can rewrite a query tab's SQL (not a notebook cell, Spark or DAX)
    let can_query = t.profile.as_ref().is_some_and(|p| p.engine != cobalt_core::EngineFamily::Kusto) && t.spark.is_none() && t.tabular.is_none() && t.notebook.is_none();
    let vw = view(v, idx, set)?;
    // closing hides the window and keeps the conditions (Filter builder… shows it again)
    if !vw.grid.builder.as_ref()?.open {
        return None;
    }
    let columns: Vec<String> = vw.rs.columns.iter().map(|c| c.name.clone()).collect();
    let groups = vw.grid.builder.as_ref()?.any.len();
    let error = vw.grid.builder.as_ref()?.error.clone();
    let mut body = v_flex().gap_1().child(div().text_xs().text_color(theme.muted_foreground).child("Rows must match every condition, and at least one condition of each OR group."));
    body = body.children(cond_rows(v, idx, set, None, &columns, window, cx));
    body = body.child(h_flex().child(Button::new("fb-add").xsmall().ghost().child(h_flex().gap_1().child(crate::kit::icon(ph::PLUS)).child("Condition")).on_click(cx.listener(move |v, _, _, cx| {
        if let Some(l) = conds_mut(v, idx, set, None) {
            l.push(FilterCond::default());
        }
        cx.notify();
    }))));
    for gi in 0..groups {
        body = body.child(
            h_flex()
                .gap_2()
                .pt_2()
                .child(div().font_weight(FontWeight::SEMIBOLD).text_xs().child(format!("and any of (OR group {})", gi + 1)))
                .child(icon_button(("fb-drop", gi), ph::TRASH, "Remove this group", format!("remove or group {}", gi + 1)).on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(b) = view_mut(v, idx, set).and_then(|vw| vw.grid.builder.as_mut()) {
                        if gi < b.any.len() {
                            b.any.remove(gi);
                        }
                    }
                    cx.notify();
                }))),
        );
        body = body.children(cond_rows(v, idx, set, Some(gi), &columns, window, cx));
        body = body.child(h_flex().child(Button::new(("fb-alt", gi)).xsmall().ghost().child(h_flex().gap_1().child(crate::kit::icon(ph::PLUS)).child("Alternative")).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(l) = conds_mut(v, idx, set, Some(gi)) {
                l.push(FilterCond::default());
            }
            cx.notify();
        }))));
    }
    body = body
        .child(h_flex().pt_2().child(Button::new("fb-or").xsmall().ghost().tooltip("A group of alternatives: rows match when any of them holds").child(h_flex().gap_1().child(crate::kit::icon(ph::PLUS)).child("OR group")).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(b) = view_mut(v, idx, set).and_then(|vw| vw.grid.builder.as_mut()) {
                b.any.push(vec![FilterCond::default(), FilterCond::default()]);
            }
            cx.notify();
        }))))
        .when_some(error, |d, e| d.child(div().text_color(theme.danger).child(e)))
        .child(div().h(px(1.)).bg(theme.border))
        .child(
            h_flex()
                .gap_2()
                .child(Button::new("fb-apply").xsmall().primary().label("Apply").accessibility_label("filter builder apply").tooltip("Filter the grid (the rows already fetched)").on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::ApplyBuilder { set, to_query: false }, cx))))
                .child(
                    Button::new("fb-apply-query")
                        .xsmall()
                        .label("Apply to Query")
                        .accessibility_label("filter builder apply to query")
                        .tooltip(if can_query { "Write the conditions into the query's WHERE clause and run it again, so the server filters" } else { "Only a SQL query on a connection can be rewritten" })
                        .disabled(!can_query)
                        .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::ApplyBuilder { set, to_query: true }, cx))),
                )
                .child(Button::new("fb-clear").xsmall().label("Clear").on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(b) = view_mut(v, idx, set).and_then(|vw| vw.grid.builder.as_mut()) {
                        b.all.clear();
                        b.any.clear();
                    }
                    act(v, idx, ResultsAction::ApplyBuilder { set, to_query: false }, cx);
                }))),
        );
    Some(float_window(SharedString::from(format!("filter-builder-{set}")), format!("Filter · result {}", set + 1), slot, 640., body.into_any_element(), move |v, _, _| {
        if let Some(vw) = view_mut(v, idx, set) {
            if let Some(b) = vw.grid.builder.as_mut() {
                b.open = false;
            }
        }
    }, cx))
}

// ---------------------------------------------------------------------------------------------
// The column profile
// ---------------------------------------------------------------------------------------------

fn profile(v: &mut CobaltView, idx: usize, set: usize, slot: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    use cobalt_workbench::results::profile::{fmt_num, SCAN_CAP};
    let theme = cx.theme().clone();
    let vw = view(v, idx, set)?;
    let p = vw.profile.as_ref().filter(|p| p.open)?;
    let widths = [140., 110., 70., 90., 70., 80., 80., 80., 260., 150.];
    let cell = |w: f32, text: String| div().w(px(w)).flex_shrink_0().overflow_hidden().whitespace_nowrap().text_ellipsis().child(text);
    let header = h_flex().gap_2().text_xs().font_weight(FontWeight::SEMIBOLD).text_color(theme.muted_foreground).children(["Column", "Type", "Rows", "Nulls", "Distinct", "Min", "Max", "Avg", "Top values", "Distribution"].iter().zip(widths).map(|(h, w)| cell(w, h.to_string())));
    let rows = p.columns.iter().enumerate().map(|(i, c)| {
        let s = &c.summary;
        let pct = if s.count > 0 { 100.0 * s.nulls as f64 / s.count as f64 } else { 0.0 };
        let top: Vec<String> = c.top.iter().map(|(val, n)| format!("{} ×{n}", clip(val, 24))).collect();
        let max = c.histogram.iter().copied().max().unwrap_or(1).max(1) as f32;
        let hist = h_flex().w(px(widths[9])).h(px(24.)).items_end().gap(px(1.)).children(c.histogram.iter().map(|n| div().flex_1().h(px(22. * (*n as f32 / max))).bg(theme.primary)));
        let tip = c.hist_range.map(|(lo, hi)| format!("{} … {}\n{} bins; tallest {}", fmt_num(lo), fmt_num(hi), c.histogram.len(), count(max as u64)));
        h_flex()
            .id(("profile-row", i))
            .gap_2()
            .py_0p5()
            .when(i % 2 == 1, |d| d.bg(theme.table_even))
            .child(cell(widths[0], c.name.clone()).font_family(crate::fonts::mono()))
            .child(cell(widths[1], c.type_label.clone()).text_color(theme.muted_foreground))
            .child(cell(widths[2], count(s.count as u64)))
            .child(cell(widths[3], format!("{} ({pct:.0}%)", count(s.nulls as u64))).text_color(if s.nulls > 0 { theme.warning } else { theme.foreground }))
            .child(cell(widths[4], count(s.distinct as u64)))
            .child(cell(widths[5], s.min.map(fmt_num).unwrap_or_default()))
            .child(cell(widths[6], s.max.map(fmt_num).unwrap_or_default()))
            .child(cell(widths[7], s.avg.map(fmt_num).unwrap_or_default()))
            .child(cell(widths[8], top.join("  ")).text_xs())
            .child(div().id(("profile-hist", i)).child(hist).when_some(tip, |d, tip| d.tooltip(move |window, cx| gpui_kit::component::tooltip::Tooltip::new(tip.clone()).build(window, cx))))
    });
    let body = v_flex()
        .gap_1()
        .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} rows scanned{}", count(p.rows_scanned as u64), if p.rows_scanned >= SCAN_CAP { " (capped)" } else { "" })))
        .child(div().id("profile-scroll").overflow_x_scroll().child(v_flex().text_sm().child(header).children(rows)))
        .into_any_element();
    Some(float_window(SharedString::from(format!("profile-{set}")), format!("Column profile · result {}", set + 1), slot, 880., body, move |v, _, _| {
        if let Some(p) = view_mut(v, idx, set).and_then(|vw| vw.profile.as_mut()) {
            p.open = false;
        }
    }, cx))
}

// ---------------------------------------------------------------------------------------------
// The Edit Row form
// ---------------------------------------------------------------------------------------------

fn is_time(t: &SqlType) -> bool {
    matches!(t, SqlType::Date | SqlType::Time { .. } | SqlType::DateTime | SqlType::DateTime2 { .. } | SqlType::SmallDateTime | SqlType::DateTimeOffset { .. })
}

fn key_label(k: &KeyInfo) -> String {
    match &k.references {
        Some((t, _)) if t.schema.is_empty() => t.name.clone(),
        Some((t, _)) => format!("{}.{}", t.schema, t.name),
        None => k.name.clone(),
    }
}

fn row_form(v: &mut CobaltView, idx: usize, set: usize, slot: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let row = view(v, idx, set)?.grid.row_form?;
    let plain = plain_fmt(&view_fmt(v, idx, set));
    let vw = view(v, idx, set)?;
    let rs = vw.rs.clone();
    let total = rs.visible_count();
    if row >= total {
        view_mut(v, idx, set)?.grid.row_form = None;
        return None;
    }
    let links: Option<TableLinks> = match &vw.links {
        Some(Loadable::Loaded(l)) => Some(l.clone()),
        _ => None,
    };
    let loading = match &vw.links {
        Some(Loadable::Loading) => Some("Loading the table's keys…".to_string()),
        Some(Loadable::Failed(e)) => Some(format!("Keys unavailable: {}", e.lines().next().unwrap_or(""))),
        _ => None,
    };
    let editing = vw.edits.is_some();
    let title = match &links {
        Some(l) if l.table.schema.is_empty() => format!("Row {} of {} · {}", row + 1, total, l.table.name),
        Some(l) => format!("Row {} of {} · {}.{}", row + 1, total, l.table.schema, l.table.name),
        None => format!("Row {} of {}", row + 1, total),
    };
    let goto = move |v: &mut CobaltView, r: usize| {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.row_form = Some(r);
            vw.grid.anchor = Some((r, vw.grid.anchor.map(|(_, c)| c).unwrap_or(0)));
            vw.grid.scroll_to = vw.grid.anchor;
        }
    };
    let mut fields = Vec::new();
    for (c, col) in rs.columns.iter().enumerate() {
        let k = input_key(v, idx, set, &format!("rf-{c}"));
        let (inputs, state) = (&mut v.grid_ui.inputs, &mut v.wb.state);
        let kql = state.tabs[idx].syntax() == cobalt_workbench::editor_text::Syntax::Kql;
        let vw = state.tabs[idx].run.as_mut()?.result_sets.get_mut(set)?;
        let editable = vw.edits.as_ref().map(|e| e.editable.contains(&c)).unwrap_or(false);
        let current: Option<String> = match vw.edits.as_ref() {
            Some(e) => e.current(&rs, &plain, row, c),
            None => (!rs.is_null(row, c)).then(|| rs.cell_text(row, c, &plain).to_string()),
        };
        let mut meta = if kql { cobalt_sql::kql::type_name(&col.sql_type) } else { col.sql_type.to_string() };
        if !col.nullable {
            meta.push_str(" · not null");
        }
        if col.in_primary_key {
            meta.push_str(" · key");
        }
        if col.is_identity {
            meta.push_str(" · identity");
        }
        let value_el: AnyElement = if editable {
            let mut text = current.clone().unwrap_or_default();
            let before = text.clone();
            let input = inputs.bind(&k, &mut text, if current.is_none() { "NULL" } else { "" }, window, cx);
            if text != before {
                if let Some(e) = vw.edits.as_mut() {
                    e.set_cell(&rs, &plain, row, c, Some(text));
                }
            }
            let ty = col.sql_type.clone();
            h_flex()
                .gap_1()
                .child(div().w(px(240.)).child(Input::new(&input).xsmall().aria_label(format!("row form {}", col.name))))
                .when(col.nullable, |d| {
                    d.child(Button::new(("rf-null", c)).xsmall().label("NULL").tooltip("Set to NULL").on_click(cx.listener(move |v, _, _, cx| {
                        let plain = plain_fmt(&view_fmt(v, idx, set));
                        if let Some(vw) = view_mut(v, idx, set) {
                            let rs = vw.rs.clone();
                            if let Some(e) = vw.edits.as_mut() {
                                e.set_cell(&rs, &plain, row, c, None);
                            }
                        }
                        cx.notify();
                    })))
                })
                .when(is_time(&col.sql_type), |d| {
                    d.child(Button::new(("rf-now", c)).xsmall().label("Now").tooltip("This computer's current date and time").on_click(cx.listener(move |v, _, _, cx| {
                        let plain = plain_fmt(&view_fmt(v, idx, set));
                        let now = cobalt_workbench::editq::Transform::Now.apply(None, &ty);
                        if let Some(vw) = view_mut(v, idx, set) {
                            let rs = vw.rs.clone();
                            if let Some(e) = vw.edits.as_mut() {
                                e.set_cell(&rs, &plain, row, c, now);
                            }
                        }
                        cx.notify();
                    })))
                })
                .into_any_element()
        } else {
            let shown = current.clone().unwrap_or_else(|| "NULL".into());
            div()
                .id(("rf-value", c))
                .role(Role::Status)
                .aria_label(format!("row form {}", col.name))
                .test_support()
                .font_family(crate::fonts::mono())
                .text_color(if current.is_none() { theme.muted_foreground } else { theme.foreground })
                .child(shown)
                .into_any_element()
        };
        // a foreign-key column opens the row it points at
        let link = links.as_ref().and_then(|l| key_of_column(l, &col.name).map(|k| (k, key_label(&l.outgoing[k])))).filter(|_| current.is_some());
        fields.push(
            h_flex()
                .gap_3()
                .py_0p5()
                .items_start()
                .child(v_flex().w(px(170.)).flex_shrink_0().child(div().font_weight(FontWeight::SEMIBOLD).child(col.name.clone())).child(div().text_xs().text_color(theme.muted_foreground).child(meta)))
                .child(div().flex_1().min_w_0().child(value_el))
                .when_some(link, |d, (k, label)| {
                    d.child(
                        Button::new(("rf-open", c))
                            .xsmall()
                            .ghost()
                            .accessibility_label(format!("row form open {}", col.name))
                            .tooltip("Open the referenced row in a new tab")
                            .child(h_flex().gap_1().child(crate::kit::icon(ph::ARROW_SQUARE_OUT)).child(label))
                            .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::OpenLink { set, row, link: LinkKind::Referenced(k) }, cx))),
                    )
                })
                .into_any_element(),
        );
    }
    let related: Vec<(usize, String, String)> = links.as_ref().map(|l| l.incoming.iter().enumerate().map(|(i, k)| (i, key_label(k), k.columns.join(", "))).collect()).unwrap_or_default();
    let body = v_flex()
        .gap_1()
        .child(
            h_flex()
                .gap_2()
                .child(Button::new("rf-prev").xsmall().accessibility_label("row form previous").disabled(row == 0).child(h_flex().gap_1().child(crate::kit::icon(ph::CARET_UP)).child("Previous")).on_click(cx.listener(move |v, _, _, cx| {
                    goto(v, row.saturating_sub(1));
                    cx.notify();
                })))
                .child(Button::new("rf-next").xsmall().accessibility_label("row form next").disabled(row + 1 >= total).child(h_flex().gap_1().child(crate::kit::icon(ph::CARET_DOWN)).child("Next")).on_click(cx.listener(move |v, _, _, cx| {
                    goto(v, row + 1);
                    cx.notify();
                })))
                .child(div().text_xs().text_color(theme.muted_foreground).child(if editing { "Edit Data is on: changes are staged with the grid's; Save in the grid writes them." } else { "Read-only: turn on Edit Data to change values." })),
        )
        .when_some(loading, |d, t| d.child(div().text_xs().text_color(theme.muted_foreground).child(t)))
        .child(div().h(px(1.)).bg(theme.border))
        .children(fields)
        .when(!related.is_empty(), |d| {
            d.child(div().h(px(1.)).bg(theme.border)).child(div().font_weight(FontWeight::SEMIBOLD).child("Related rows")).child(h_flex().flex_wrap().gap_1().children(related.into_iter().map(|(i, label, via)| {
                Button::new(("rf-related", i))
                    .xsmall()
                    .accessibility_label(format!("row form related {label}"))
                    .tooltip("Rows of this table that point at this row, in a new tab")
                    .child(h_flex().gap_1().child(crate::kit::icon(ph::ARROW_SQUARE_OUT)).child(format!("{label} ({via})")))
                    .on_click(cx.listener(move |v, _, _, cx| act(v, idx, ResultsAction::OpenLink { set, row, link: LinkKind::Related(i) }, cx)))
            })))
        })
        .into_any_element();
    Some(float_window(SharedString::from(format!("row-form-{set}")), title, slot, 580., body, move |v, _, _| {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.row_form = None;
        }
    }, cx))
}

// ---------------------------------------------------------------------------------------------
// Conditional formatting
// ---------------------------------------------------------------------------------------------

const KINDS: [&str; 3] = ["Highlight", "Colour scale", "Data bars"];

fn swatch(c: Rgb) -> Div {
    div().size(px(14.)).flex_shrink_0().rounded_sm().bg(rgb(c, 1.0))
}

fn cond_window(v: &mut CobaltView, idx: usize, set: usize, slot: usize, window: &mut Window, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let theme = cx.theme().clone();
    let k1 = input_key(v, idx, set, "cf-v");
    let k2 = input_key(v, idx, set, "cf-v2");
    let (inputs, state) = (&mut v.grid_ui.inputs, &mut v.wb.state);
    let vw = state.tabs[idx].run.as_mut()?.result_sets.get_mut(set)?;
    let column = vw.grid.cond_dialog.as_ref()?.column;
    let Some(name) = vw.rs.columns.get(column).map(|c| c.name.clone()) else {
        vw.grid.cond_dialog = None;
        return None;
    };
    let rules = vw.grid.cond_formats.get(&name).cloned().unwrap_or_default();
    let d = vw.grid.cond_dialog.as_mut()?;
    let (kind, op, color, text_only) = (d.kind, d.op, d.color, d.text_only);
    let i1 = (kind == 0 && op != CmpOp::IsNull).then(|| inputs.bind(&k1, &mut d.value, "value", window, cx));
    let i2 = (kind == 0 && op == CmpOp::Between).then(|| inputs.bind(&k2, &mut d.value2, "", window, cx));
    let edit = move |v: &mut CobaltView, f: &dyn Fn(&mut cobalt_workbench::state::CondDialog)| {
        if let Some(d) = view_mut(v, idx, set).and_then(|vw| vw.grid.cond_dialog.as_mut()) {
            f(d);
        }
    };
    let rules_el = v_flex().gap_1().when(rules.is_empty(), |d| d.child(div().text_color(theme.muted_foreground).child("No rules yet."))).children(rules.iter().enumerate().map(|(i, r)| {
        let sw = match r {
            CondRule::Scale { low, high } => h_flex().gap_0p5().child(swatch(*low)).child(swatch(*high)),
            CondRule::Bars { color } => h_flex().child(swatch(*color)),
            CondRule::Highlight { fill, text, .. } => h_flex().child(swatch(fill.or(*text).unwrap_or(Rgb::WHITE))),
        };
        let name = name.clone();
        h_flex()
            .gap_2()
            .child(sw)
            .child(div().flex_1().child(r.label()))
            .child(icon_button(("cf-remove", i), ph::X, "Remove this rule", format!("conditional format remove {}", i + 1)).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(l) = view_mut(v, idx, set).and_then(|vw| vw.grid.cond_formats.get_mut(&name)) {
                    if i < l.len() {
                        l.remove(i);
                    }
                }
                cx.notify();
            })))
    }));
    let kind_opts: Vec<(String, usize, bool)> = KINDS.iter().enumerate().map(|(i, k)| (k.to_string(), i, i == kind)).collect();
    let op_opts: Vec<(String, CmpOp, bool)> = CmpOp::ALL.iter().map(|o| (o.label().to_string(), *o, *o == op)).collect();
    let mut form = h_flex().gap_2().child(choice("cf-kind", KINDS[kind], "conditional format kind", kind_opts, move |v, k| edit(v, &|d| d.kind = k), cx));
    if kind == 0 {
        form = form
            .child(choice("cf-op", op.label(), "conditional format operator", op_opts, move |v, o| edit(v, &|d| d.op = o), cx))
            .children(i1.map(|i| div().w(px(90.)).child(Input::new(&i).xsmall().aria_label("conditional format value"))))
            .when_some(i2, |d, i| d.child("and").child(div().w(px(90.)).child(Input::new(&i).xsmall().aria_label("conditional format value 2"))));
    }
    let colors: Vec<(String, Vec<Rgb>)> = if kind == 1 { SCALES.iter().map(|(n, lo, hi)| (n.to_string(), vec![*lo, *hi])).collect() } else { COLORS.iter().map(|(n, c)| (n.to_string(), vec![*c])).collect() };
    let palette = h_flex().flex_wrap().gap_1().children(colors.into_iter().enumerate().map(|(i, (n, sw))| {
        let on = color == i;
        Button::new(("cf-color", i))
            .xsmall()
            .when(on, |b| b.primary())
            .when(!on, |b| b.ghost())
            .accessibility_label(format!("conditional format colour {n}"))
            .child(h_flex().gap_1().children(sw.into_iter().map(swatch)).child(n))
            .on_click(cx.listener(move |v, _, _, cx| {
                edit(v, &|d| d.color = i);
                cx.notify();
            }))
    }));
    let has_rules = !rules.is_empty();
    let add_name = name.clone();
    let clear_name = name.clone();
    let body = v_flex()
        .gap_2()
        .child(rules_el)
        .child(div().h(px(1.)).bg(theme.border))
        .child(form)
        .child(palette)
        .when(kind == 0, |d| {
            d.child(Checkbox::new("cf-text-only").label("Colour the text instead of the cell").checked(text_only).on_click(cx.listener(move |v, on: &bool, _, cx| {
                let on = *on;
                edit(v, &|d| d.text_only = on);
                cx.notify();
            })))
        })
        .child(
            h_flex()
                .gap_2()
                .child(Button::new("cf-add").xsmall().primary().accessibility_label("conditional format add").child(h_flex().gap_1().child(crate::kit::icon(ph::PLUS)).child("Add rule")).on_click(cx.listener(move |v, _, _, cx| {
                    if let Some(vw) = view_mut(v, idx, set) {
                        if let Some(rule) = vw.grid.cond_dialog.as_ref().map(|d| d.rule()) {
                            vw.grid.cond_formats.entry(add_name.clone()).or_default().push(rule);
                        }
                    }
                    cx.notify();
                })))
                .when(has_rules, |d| {
                    d.child(Button::new("cf-clear").xsmall().label("Clear all").on_click(cx.listener(move |v, _, _, cx| {
                        if let Some(l) = view_mut(v, idx, set).and_then(|vw| vw.grid.cond_formats.get_mut(&clear_name)) {
                            l.clear();
                        }
                        cx.notify();
                    })))
                }),
        )
        .child(div().text_xs().text_color(theme.muted_foreground).child("Scales and bars span the column's lowest to highest value in the visible rows. Rules apply to this result and follow the column by name."))
        .into_any_element();
    Some(float_window(SharedString::from(format!("cond-format-{set}")), format!("Conditional formatting · {name}"), slot, 480., body, move |v, _, _| {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.cond_dialog = None;
        }
    }, cx))
}
