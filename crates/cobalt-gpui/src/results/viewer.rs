//! The cell viewer: one value in full (pretty JSON, indented XML, wrapped text or a hex dump)
//! with copy; its Record mode shows every column of the row as name / value pairs with
//! previous / next row. Opened by Enter, a double click, or the context menu
//! (`GridState::viewer`, `viewer_record`).

use super::{count, float_window, icon_button, view, view_mut};
use crate::app::CobaltView;
use crate::kit::ph;
use cobalt_core::TabId;
use cobalt_results::{CellValue, ResultSet};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::component::{h_flex, v_flex, ActiveTheme as _, Disableable as _, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::TestSupportExt as _;
use gpui_kit::*;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode {
    Text,
    Json,
    Xml,
    Hex,
}

/// One open viewer (per tab).
struct Viewer {
    rs: Arc<ResultSet>,
    set: usize,
    row: usize,
    col: usize,
    mode: Mode,
    wrap: bool,
    text: String,
    pretty: Option<String>,
    record: bool,
}

// TODO(shared): `cobalt-app/src/ui/results/viewer.rs` `ViewerState::new`, `pretty_xml`, `hex_dump`.
impl Viewer {
    fn new(rs: Arc<ResultSet>, set: usize, row: usize, col: usize) -> Self {
        let value = rs.cell_value(row, col);
        let (text, pretty, mode) = match &value {
            CellValue::Null => ("NULL".to_string(), None, Mode::Text),
            CellValue::Text(t) => {
                let trimmed = t.trim_start();
                if trimmed.starts_with('{') || trimmed.starts_with('[') {
                    let pretty = serde_json::from_str::<serde_json::Value>(t).ok().and_then(|v| serde_json::to_string_pretty(&v).ok());
                    let mode = if pretty.is_some() { Mode::Json } else { Mode::Text };
                    (t.clone(), pretty, mode)
                } else if trimmed.starts_with('<') {
                    (t.clone(), Some(pretty_xml(t)), Mode::Xml)
                } else {
                    (t.clone(), None, Mode::Text)
                }
            }
            CellValue::Bytes(b) => (hex_dump(b), None, Mode::Hex),
            other => (other.to_json().to_string().trim_matches('"').to_string(), None, Mode::Text),
        };
        Self { rs, set, row, col, mode, wrap: true, text, pretty, record: false }
    }

    fn shown(&self) -> &str {
        match (self.mode, &self.pretty) {
            (Mode::Json | Mode::Xml, Some(p)) => p,
            _ => &self.text,
        }
    }

    /// The row as a JSON object (column name → value).
    fn row_json(&self) -> String {
        let mut obj = serde_json::Map::new();
        for (c, col) in self.rs.columns.iter().enumerate() {
            obj.insert(col.name.clone(), self.rs.cell_value(self.row, c).to_json());
        }
        serde_json::to_string_pretty(&serde_json::Value::Object(obj)).unwrap_or_default()
    }
}

/// The open viewers, per tab.
#[derive(Default)]
pub(crate) struct Viewers {
    open: HashMap<TabId, Viewer>,
}

/// The viewer over the app for tab `idx`, when a set of it has one open.
pub(crate) fn render(v: &mut CobaltView, idx: usize, slot: usize, cx: &mut Context<CobaltView>) -> Option<AnyElement> {
    let tab = v.wb.state.tabs.get(idx)?.id;
    if crate::popout::is_out(v, tab, crate::popout::Kind::Cell) {
        return None;
    }
    let (set, title, body) = content(v, idx, cx)?;
    Some(float_window(
        SharedString::from("cell-viewer"),
        title,
        slot,
        560.,
        body,
        move |v, _, _| {
            if let Some(vw) = view_mut(v, idx, set) {
                vw.grid.viewer = None;
            }
        },
        cx,
    ))
}

/// What the viewer of tab `idx` shows: the result set, a title, and the value or the record.
pub(crate) fn content(v: &mut CobaltView, idx: usize, cx: &mut Context<CobaltView>) -> Option<(usize, &'static str, AnyElement)> {
    let t = v.wb.state.tabs.get(idx)?;
    let tab = t.id;
    let req = t.run.as_ref().and_then(|r| r.result_sets.iter().enumerate().find_map(|(i, s)| s.grid.viewer.map(|(row, col)| (i, row, col))));
    let Some((set, row, col)) = req else {
        v.grid_ui.viewers.open.remove(&tab);
        return None;
    };
    let rs = view(v, idx, set)?.rs.clone();
    if row >= rs.visible_count() || col >= rs.column_count() {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.viewer = None;
        }
        return None;
    }
    let want_record = view_mut(v, idx, set).map(|vw| std::mem::take(&mut vw.grid.viewer_record)).unwrap_or(false);
    let keep = v.grid_ui.viewers.open.get(&tab).is_some_and(|x| Arc::ptr_eq(&x.rs, &rs) && x.set == set && x.row == row && x.col == col);
    if !keep {
        let record = v.grid_ui.viewers.open.get(&tab).map(|x| x.record).unwrap_or(false);
        let mut nv = Viewer::new(rs.clone(), set, row, col);
        nv.record = record;
        v.grid_ui.viewers.open.insert(tab, nv);
    }
    let can_pop = crate::popout::offered(v, tab, crate::popout::Kind::Cell);
    let vs = v.grid_ui.viewers.open.get_mut(&tab)?;
    if want_record {
        vs.record = true;
    }
    let theme = cx.theme().clone();
    let record = vs.record;
    let nrows = rs.visible_count();
    let col_name = rs.columns[col].name.clone();
    let type_label = rs.columns[col].type_label();
    let goto = move |v: &mut CobaltView, row: usize, col: usize, record: bool| {
        if let Some(vw) = view_mut(v, idx, set) {
            vw.grid.viewer = Some((row, col));
        }
        if let Some(x) = v.grid_ui.viewers.open.get_mut(&tab) {
            x.record = record;
        }
    };
    let mut head = h_flex().gap_1().text_xs();
    if record {
        head = head
            .child(div().id("viewer-at").role(Role::Status).aria_label(format!("viewer record, row {}", row + 1)).test_support().font_weight(FontWeight::SEMIBOLD).child(format!("Row {}", row + 1)))
            .child(div().text_color(theme.muted_foreground).child(format!("of {}", count(nrows as u64))))
            .child(icon_button("record-prev", ph::CARET_LEFT, "Previous row", "record previous row").disabled(row == 0).on_click(cx.listener(move |v, _, _, cx| {
                goto(v, idx_row_dec(row), col, true);
                cx.notify();
            })))
            .child(icon_button("record-next", ph::CARET_RIGHT, "Next row", "record next row").disabled(row + 1 >= nrows).on_click(cx.listener(move |v, _, _, cx| {
                goto(v, row + 1, col, true);
                cx.notify();
            })));
    } else {
        head = head.child(div().id("viewer-at").role(Role::Status).aria_label(format!("viewer cell {col_name}, row {}", row + 1)).test_support().font_weight(FontWeight::SEMIBOLD).child(col_name.clone())).child(div().text_color(theme.muted_foreground).child(format!("row {}  ·  {type_label}", row + 1)));
    }
    head = head.child(div().flex_1());
    if !record {
        for (m, label) in [(Mode::Text, "Text"), (Mode::Json, "JSON"), (Mode::Xml, "XML"), (Mode::Hex, "Hex")] {
            let enabled = match m {
                Mode::Json | Mode::Xml => vs.pretty.is_some(),
                _ => true,
            };
            let on = vs.mode == m;
            head = head.child(Button::new(SharedString::from(format!("viewer-mode-{label}"))).xsmall().when(on, |b| b.primary()).when(!on, |b| b.ghost()).label(label).disabled(!enabled).on_click(cx.listener(move |v, _, _, cx| {
                if let Some(x) = v.grid_ui.viewers.open.get_mut(&tab) {
                    if m == Mode::Hex && !matches!(x.rs.cell_value(x.row, x.col), CellValue::Bytes(_)) {
                        x.text = hex_dump(x.text.as_bytes());
                    }
                    x.mode = m;
                }
                cx.notify();
            })));
        }
        head = head.child(Checkbox::new("viewer-wrap").label("Wrap").checked(vs.wrap).on_click(cx.listener(move |v, on: &bool, _, cx| {
            if let Some(x) = v.grid_ui.viewers.open.get_mut(&tab) {
                x.wrap = *on;
            }
            cx.notify();
        })));
    }
    head = head
        .child(Button::new("viewer-record").xsmall().when(record, |b| b.primary()).when(!record, |b| b.ghost()).label("Record").accessibility_label("viewer record mode").tooltip("Every column of this row, one per line").on_click(cx.listener(move |v, _, _, cx| {
            if let Some(x) = v.grid_ui.viewers.open.get_mut(&tab) {
                x.record = !x.record;
            }
            cx.notify();
        })))
        .child(icon_button("viewer-copy", ph::COPY, if record { "Copy row as JSON" } else { "Copy value" }, if record { "Copy row as JSON" } else { "Copy value" }).on_click(cx.listener(move |v, _, _, cx| {
            if let Some(x) = v.grid_ui.viewers.open.get(&tab) {
                let text = if x.record { x.row_json() } else { x.shown().to_string() };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
            }
        })))
        .when(can_pop, |d| {
            d.child(icon_button("viewer-pop-out", ph::ARROW_SQUARE_OUT, "Pop out: a window of its own that follows the cell you select", "pop out cell viewer").on_click(cx.listener(move |v, _, window, cx| crate::popout::open(v, tab, crate::popout::Kind::Cell, window, cx))))
        });

    let body: AnyElement = if record {
        const MAX_CHARS: usize = 300;
        v_flex()
            .gap_1()
            .children(rs.columns.iter().enumerate().map(|(c, column)| {
                let value = rs.cell_value(row, c);
                let (text, is_null) = match &value {
                    CellValue::Null => ("NULL".to_string(), true),
                    CellValue::Text(t) => (t.clone(), false),
                    CellValue::Bytes(b) => (format!("0x{}{} ({} bytes)", b.iter().take(16).map(|x| format!("{x:02x}")).collect::<String>(), if b.len() > 16 { "…" } else { "" }, b.len()), false),
                    other => (other.to_json().to_string().trim_matches('"').to_string(), false),
                };
                let one_line = text.replace(['\r', '\n'], " ");
                let shown = super::clip(&one_line, MAX_CHARS);
                h_flex()
                    .gap_3()
                    .items_start()
                    .child(v_flex().w(px(160.)).flex_shrink_0().child(div().font_weight(FontWeight::SEMIBOLD).child(column.name.clone())).child(div().text_xs().text_color(theme.muted_foreground).child(column.type_label())))
                    .child(
                        div()
                            .id(("record-value", c))
                            .role(Role::Button)
                            .aria_label(format!("record value {}", column.name))
                            .test_support()
                            .flex_1()
                            .min_w_0()
                            .font_family(crate::fonts::mono())
                            .text_color(if is_null { theme.muted_foreground } else { theme.foreground })
                            .hover(|s| s.bg(theme.muted))
                            .child(shown)
                            .on_click(cx.listener(move |v, _, _, cx| {
                                goto(v, row, c, false);
                                cx.notify();
                            })),
                    )
            }))
            .into_any_element()
    } else {
        let full = vs.shown();
        let shown: String = if full.len() > 2_000_000 {
            let mut end = 2_000_000;
            while !full.is_char_boundary(end) {
                end -= 1;
            }
            format!("{}\n\n… (truncated for display; use Copy for the full value)", &full[..end])
        } else {
            full.to_string()
        };
        let wrap = vs.wrap;
        v_flex()
            .gap_1()
            .child(div().text_xs().text_color(theme.muted_foreground).child(format!("{} characters", count(vs.shown().chars().count() as u64))))
            .child(
                div()
                    .id("viewer-text")
                    .role(Role::Document)
                    .aria_label("cell value")
                    .test_support()
                    .font_family(crate::fonts::mono())
                    .text_xs()
                    .when(!wrap, |d| d.overflow_x_scroll().whitespace_nowrap())
                    .children(shown.lines().map(|l| div().child(if l.is_empty() { " ".to_string() } else { l.to_string() })).collect::<Vec<_>>()),
            )
            .into_any_element()
    };
    let title = if record { "Record" } else { "Cell value" };
    Some((set, title, v_flex().gap_2().child(head).child(body).into_any_element()))
}

fn idx_row_dec(row: usize) -> usize {
    row.saturating_sub(1)
}

pub(crate) fn pretty_xml(src: &str) -> String {
    let mut out = String::with_capacity(src.len() + src.len() / 4);
    let mut depth: usize = 0;
    let s = src.trim();
    let mut i = 0;
    while i < s.len() {
        if s[i..].starts_with('<') {
            let end = s[i..].find('>').map(|e| i + e + 1).unwrap_or(s.len());
            let tag = &s[i..end];
            let is_close = tag.starts_with("</");
            let is_self = tag.ends_with("/>") || tag.starts_with("<?") || tag.starts_with("<!");
            if is_close {
                depth = depth.saturating_sub(1);
            }
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&"  ".repeat(depth));
            out.push_str(tag);
            if !is_close && !is_self {
                depth += 1;
            }
            i = end;
            // inline text content up to the next tag
            let next = s[i..].find('<').map(|n| i + n).unwrap_or(s.len());
            let text = s[i..next].trim();
            if !text.is_empty() {
                out.push_str(text);
                // followed by a closing tag: keep it on the same line
                if s[next..].starts_with("</") {
                    let cend = s[next..].find('>').map(|e| next + e + 1).unwrap_or(s.len());
                    out.push_str(&s[next..cend]);
                    depth = depth.saturating_sub(1);
                    i = cend;
                    continue;
                }
            }
            i = next;
        } else {
            i += s[i..].chars().next().map(|c| c.len_utf8()).unwrap_or(1);
        }
    }
    out
}

pub(crate) fn hex_dump(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 4);
    for (i, chunk) in bytes.chunks(16).enumerate() {
        out.push_str(&format!("{:08X}  ", i * 16));
        for (j, b) in chunk.iter().enumerate() {
            out.push_str(&format!("{b:02X} "));
            if j == 7 {
                out.push(' ');
            }
        }
        for _ in chunk.len()..16 {
            out.push_str("   ");
        }
        if chunk.len() <= 8 {
            out.push(' ');
        }
        out.push_str(" |");
        for b in chunk {
            out.push(if (0x20..0x7f).contains(b) { *b as char } else { '.' });
        }
        out.push_str("|\n");
        if i > 65536 {
            out.push_str("… (truncated)\n");
            break;
        }
    }
    out
}
