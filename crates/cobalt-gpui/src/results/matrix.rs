//! A pivot table drawn as a matrix: row keys down the left, column keys across the top, values in
//! the cells (`cobalt_results::pivot::PivotTable`). Rows are virtualized. Ported from
//! `cobalt-app/src/ui/results/matrix.rs`.

use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_results::pivot::{PivotTable, TOTAL_LABEL};
use gpui_kit::component::menu::{ContextMenuExt as _, PopupMenuItem};
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use std::sync::Arc;

const ROW_H: f32 = 22.0;
const MIN_W: f32 = 56.0;
const MAX_W: f32 = 220.0;
const PAD: f32 = 8.0;
/// A rough character width for sizing columns without measuring text.
const CHAR_W: f32 = 7.2;

fn est(s: &str) -> f32 {
    (s.chars().count() as f32 * CHAR_W + 2.0 * PAD).clamp(MIN_W, MAX_W)
}

/// The matrix filling its parent; `a11y` names it ("explore matrix", "pivot matrix").
pub(crate) fn render(id: SharedString, pt: Arc<PivotTable>, a11y: &str, cx: &mut Context<CobaltView>) -> AnyElement {
    let theme = cx.theme().clone();
    if let Some(e) = &pt.error {
        return h_flex().p_2().gap_1().text_color(theme.warning).child(crate::kit::icon(ph::WARNING)).child(e.clone()).into_any_element();
    }
    if pt.is_empty() {
        return div().size_full().flex().items_center().justify_center().text_color(theme.muted_foreground).child("No rows").into_any_element();
    }
    let nrk = pt.row_key_names.len().max(1);
    let nv = pt.value_names.len().max(1);
    let ncol_levels = pt.col_keys.first().map(|k| k.labels.len()).unwrap_or(0);
    let ncols = pt.column_count();
    // widths: row-key columns from labels, value columns from cells (sampled)
    let mut rk_w: Vec<f32> = (0..nrk).map(|i| est(pt.row_key_names.get(i).map(String::as_str).unwrap_or(""))).collect();
    for k in pt.row_keys.iter().take(400) {
        for (i, l) in k.labels.iter().enumerate().take(nrk) {
            rk_w[i] = rk_w[i].max(est(l));
        }
    }
    let mut col_w: Vec<f32> = (0..ncols).map(|c| est(&pt.value_names[c % nv])).collect();
    for r in 0..pt.row_keys.len().min(200) {
        for (c, w) in col_w.iter_mut().enumerate() {
            if let Some(cell) = pt.cell(r, c / nv, c % nv) {
                *w = w.max(est(&cell.text));
            }
        }
    }
    let rk_total: f32 = rk_w.iter().sum();
    let total_w = rk_total + col_w.iter().sum::<f32>();
    let text_cell = |w: f32, right: bool, text: String| {
        div().w(px(w)).flex_shrink_0().px(px(PAD)).overflow_hidden().whitespace_nowrap().text_ellipsis().when(right, |d| d.text_right()).child(text)
    };
    // header: column key levels (merged across the values of a key), then the value names
    let mut header = v_flex().bg(theme.table_head).border_b_1().border_color(theme.border).text_xs();
    for level in 0..ncol_levels {
        let mut row = h_flex().h(px(ROW_H)).child(div().w(px(rk_total)).flex_shrink_0().border_r_1().border_color(theme.border));
        let mut c = 0;
        while c < pt.col_keys.len() {
            let label = pt.col_keys[c].labels.get(level).map(|s| s.to_string()).unwrap_or_default();
            let mut end = c + 1;
            while end < pt.col_keys.len() && pt.col_keys[end].labels.get(..=level) == pt.col_keys[c].labels.get(..=level) {
                end += 1;
            }
            let w: f32 = col_w[c * nv..end * nv].iter().sum();
            let shown = if pt.col_keys[c].subtotal_level > 0 && label == TOTAL_LABEL { "Total".to_string() } else { label };
            row = row.child(text_cell(w, false, shown).border_r_1().border_color(theme.border));
            c = end;
        }
        header = header.child(row);
    }
    header = header.child(
        h_flex()
            .h(px(ROW_H))
            .text_color(theme.muted_foreground)
            .children((0..nrk).map(|i| text_cell(rk_w[i], false, pt.row_key_names.get(i).cloned().unwrap_or_default())))
            .children((0..ncols).map(|c| text_cell(col_w[c], true, pt.value_names[c % nv].clone()))),
    );
    let n = pt.row_keys.len();
    let rows_pt = pt.clone();
    let (rk_w2, col_w2) = (rk_w.clone(), col_w.clone());
    let (even, sub_bg, border) = (theme.table_even, theme.list_hover, theme.border);
    let list = uniform_list(SharedString::from(format!("{id}-rows")), n, move |range: std::ops::Range<usize>, _, _| {
        range
            .map(|r| {
                let key = &rows_pt.row_keys[r];
                let strong = key.is_subtotal();
                h_flex()
                    .h(px(ROW_H))
                    .text_sm()
                    .when(strong, |d| d.bg(sub_bg).font_weight(FontWeight::SEMIBOLD))
                    .when(!strong && r % 2 == 1, |d| d.bg(even))
                    .children((0..nrk).map(|i| {
                        let l = key.labels.get(i).map(|s| s.to_string()).unwrap_or_default();
                        div().w(px(rk_w2[i])).flex_shrink_0().px(px(PAD)).overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(crate::fonts::mono()).when(i + 1 == nrk, |d| d.border_r_1().border_color(border)).child(l)
                    }))
                    .children((0..ncols).map(|c| {
                        let cell = rows_pt.cell(r, c / nv, c % nv);
                        let right = cell.map(|x| x.num.is_some()).unwrap_or(false);
                        let text = cell.map(|x| x.text.to_string()).unwrap_or_default();
                        div().w(px(col_w2[c])).flex_shrink_0().px(px(PAD)).overflow_hidden().whitespace_nowrap().text_ellipsis().font_family(crate::fonts::mono()).when(right, |d| d.text_right()).child(text)
                    }))
                    .into_any_element()
            })
            .collect()
    })
    .flex_1();
    let tsv_pt = pt.clone();
    div()
        .id(id.clone())
        .role(Role::Table)
        .aria_label(a11y.to_string())
        .size_full()
        .overflow_x_scroll()
        .child(v_flex().w(px(total_w)).h_full().child(header).child(list))
        .context_menu(move |menu, _, _| {
            let pt = tsv_pt.clone();
            menu.item(PopupMenuItem::new("Copy matrix (tab-separated)").on_click(move |_, _, cx| cx.write_to_clipboard(ClipboardItem::new_string(to_tsv(&pt)))))
        })
        .into_any_element()
}

/// The matrix as tab-separated text, headers included.
// TODO(shared): copied from `cobalt-app/src/ui/results/matrix.rs::to_tsv`; belongs in cobalt-results.
pub(crate) fn to_tsv(pt: &PivotTable) -> String {
    let nv = pt.value_names.len().max(1);
    let mut out = String::new();
    for name in &pt.row_key_names {
        out.push_str(name);
        out.push('\t');
    }
    for c in 0..pt.column_count() {
        out.push_str(&pt.column_name(c / nv, c % nv));
        out.push('\t');
    }
    out.push('\n');
    for (r, key) in pt.row_keys.iter().enumerate() {
        for l in &key.labels {
            out.push_str(l);
            out.push('\t');
        }
        for c in 0..pt.column_count() {
            if let Some(cell) = pt.cell(r, c / nv, c % nv) {
                out.push_str(&cell.text);
            }
            out.push('\t');
        }
        out.push('\n');
    }
    out
}
