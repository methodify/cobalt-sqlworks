# gpui-kit 1.0.0 API digest

Read from the gpui-kit 1.0.0, gpui-component 1.0.0, gpui-base 1.0.0 and gpui 0.3.0 sources (cargo
registry) for the Slate 6 port, 2026-12-17. Paths: `K=gpui-kit-1.0.0/src`,
`C=gpui-component-1.0.0/src`, `B=gpui-base-1.0.0/src`, `G=gpui-0.3.0/src`. "Unsure" marks what was
not verified. The one worked example is `gpui-kit-1.0.0/examples/data_table_workflows.rs`;
`gpui-kit-1.0.0/tests/integration/*.rs` shows the rest.

Imports: `use gpui_kit::*;` (gpui plus `actions!`) and
`use gpui_kit::component::{ActiveTheme as _, Sizable as _, Disableable as _, WindowExt as _, h_flex, v_flex, IconName};`

## Traps

- `InputState` has no multi-line mode: `InputState` (one line), `TextareaState`, `EditorState`
  (code) are separate types.
- SQL highlighting needs the gpui-kit feature `tree-sitter-sql`.
- `gpui_kit::open_window` wraps the view in `Root` already; do not wrap it again.
- `KeyBinding::new` with `secondary-` panics; use `ctrl-` / `cmd-` per platform.
- The in-window `AppMenuBar` needs gpui actions; a row of buttons with `dropdown_menu` does not.

## 1. Bootstrap and windows (`K/lib.rs`, `B/root.rs`, `C/window_ext.rs`)

- `gpui_kit::application().with_assets(gpui_kit::assets::Assets)` (no assets: blank icons);
  `.with_quit_mode(QuitMode::{Default, LastWindowClosed, Explicit})`.
- `gpui_kit::init(cx)` (registers the dialog / sheet / notification host).
- `gpui_kit::open_window(options, cx, |window, cx| -> Entity<V>)` returns a task:
  `.detach_and_log_err(cx)` or the open is cancelled.
- `WindowExt for Window`: `open_dialog(cx, Fn(Dialog, &mut Window, &mut App) -> Dialog)`,
  `open_alert_dialog`, `close_dialog(cx)`, `close_all_dialogs`, `has_active_dialog`,
  `push_notification(impl Into<Notification>, cx)`, `clear_notifications`, `open_sheet(cx, F)`,
  `open_sheet_at(Placement, cx, F)`, `close_sheet`, `focused_input(cx)`.
- Close / quit: `cx.quit()`, `window.remove_window()`,
  `window.on_window_should_close(cx, |w, cx| -> bool)` (false vetoes), `cx.on_window_closed`,
  `cx.on_app_quit(|cx| async {})`.

## 2. Dialog (`C/dialog/*`)

`component::dialog::{Dialog, DialogFooter, DialogClose, DialogAction, AlertDialog}`.
- `Dialog`: `.title(..)` (plain text is the accessible name), `.child`, `.footer`,
  `.on_ok(Fn(&ClickEvent,&mut Window,&mut App) -> bool)` / `.on_cancel(.. -> bool)` (true closes),
  `.on_close`, `.close_button(bool)`, `.w(px)` (default 448), `.overlay_closable(bool)`,
  `.keyboard(bool)`.
- Escape runs `on_cancel`, Enter runs `on_ok`. A plain `Dialog` draws no buttons: use
  `DialogClose::new().trigger(|b| b.label("Cancel"))` and `DialogAction::new().child(Button..)`
  (runs `on_ok`), or `window.close_dialog(cx)`.
- The builder closure reruns: create input entities before `open_dialog`; focus once (a `Cell`).
- `AlertDialog`: `.title .description .confirm() .ok_text .cancel_text .on_ok .on_cancel`.

## 3. Notification (`C/notification.rs`)

`Notification::{info, success, warning, error}(msg)`, `.title`, `.autohide(bool)`, `.on_click`,
`.action(|n, w, cx| Button)`; `window.push_notification(Notification::error(e), cx)`.

## 4. Input (`C/input/*`, `B/input/base/*`)

- `InputState::new(window, cx)`: `.placeholder`, `.default_value`, `.masked(bool)`, `.pattern`,
  `.validate`, `.clean_on_escape()`.
- `EditorState::new(window, cx)`: `.language("sql")`, `.line_number(bool)`, `.folding`,
  `.soft_wrap`, `.auto_close`, `.smart_indent`. `TextareaState`: `.rows(n)`, `.auto_grow(a, b)`.
- All: `value() -> SharedString`, `set_value(text, window, cx)` (no Change event, clears undo),
  `replace_all(text, window, cx)` (undoable), `focus(window, cx)`, `select_all`, `selected_text`,
  `cursor_position`, `set_disabled`, `set_readonly`.
- `InputEvent::{Change, PressEnter { secondary, shift }, Focus, Blur}`; in an editor Enter is a
  newline and Ctrl+Enter emits `PressEnter { secondary: true }`.
  `cx.subscribe_in(&state, window, |this, st, ev: &InputEvent, window, cx| ..)`.
- Elements: `Input::new(&state)`, `Editor::new(&state)`, `Textarea::new(&state)`: `.aria_label`,
  `.accessibility_id`, `.prefix`, `.suffix`, `.cleanable`, `.mask_toggle()`, `.readonly`,
  `.bordered`, `.h_full()`, `.context_menu(..)`, `.small()`.

## 5. Table (`C/table/*`)

`TableDelegate`: required `columns_count`, `rows_count`, `column(ix, cx) -> Column`,
`render_td(row, col, window, cx) -> impl IntoElement`. Optional: `render_th`, `render_tr`,
`context_menu(row, PopupMenu, window, cx) -> PopupMenu`, `cell_label(row, col, cx)` (accessible
text), `row_label`, `perform_sort(col, ColumnSort, window, cx)`, `move_column`, `fit_column`,
`render_empty`, `loading`, `has_more`, `load_more`, `visible_rows_changed`, `cell_text` (for `dump`).
- `Column::new(key, name)`: `.width .min_width .max_width .sortable() .text_right() .fixed_left()
  .resizable(bool) .movable(bool)`; `ColumnSort::{Default, Ascending, Descending}`.
- `TableState::new(delegate, window, cx)`: `.cell_selectable .row_selectable .col_selectable
  .row_header .sortable .multi_sort .col_resizable .col_movable .frozen_rows(n)`;
  `delegate_mut()`, `refresh(cx)`, `scroll_to_row`, `scroll_to_col`, `selected_row`,
  `selected_cell`, `selection() -> TableSelection`, `set_selected_cell`, `clear_selection`,
  `visible_range()`, `dump(cx)`. Key context `"DataTable"`.
- `TableEvent::{SelectRow, DoubleClickedRow, SelectColumn, SelectCell(r,c), DoubleClickedCell(r,c),
  ColumnWidthsChanged, MoveColumn, RightClickedRow, RightClickedCell, ClearSelection}`.
- `DataTable::new(&state)`: `.stripe .bordered .accessibility_label .scrollbar_visible(v, h)`.

## 6. Tree (`C/tree.rs`)

`TreeItem::new(id, label).children(..).expanded(bool).folder(bool)` (lazy: folder with no children),
`TreeState::new(cx).items(v)`, `set_items(v, cx)` (clears selection), `selected_item`,
`scroll_to_item`. Element: `tree(&state, |ix, entry, selected, window, cx| -> ListItem)
.context_menu(|ix, entry, menu, w, cx| menu)`. Rows get `Role::TreeItem` and the label as name.
`TreeEvent::{Expanded(id), Collapsed(id)}`. Double click: `ListItem.on_click` with `click_count()`.

## 7. Tabs (`C/tab/*`)

`TabBar::new(id).selected_index(i).on_click(Fn(&usize, &mut Window, &mut App)).children(..)
.prefix .suffix .context_menu(Fn(usize, PopupMenu, ..) -> PopupMenu) .underline() .pill()`.
`Tab::new().label(..).aria_label(..).icon(..).prefix(..).suffix(..)`; no built-in close button
(put one in `.suffix` and `cx.stop_propagation()`).

## 8. Resizable (`C/resizable.rs`)

`h_resizable(id)` / `v_resizable(id)` `.child(resizable_panel().size(px).size_range(a..b).fixed()
.visible(bool).child(..))`, `.with_state(&Entity<ResizableState>)`, `.on_resize(..)`.

## 9. Menus (`C/menu/*`)

- `ContextMenuExt`: `.context_menu(|menu: PopupMenu, window, cx| menu..)` on any stateful element.
- `PopupMenu`: `.item(PopupMenuItem)`, `.separator()`, `.label(s)`,
  `.submenu(label, window, cx, |m, w, cx| m)`, `.menu(label, Box<dyn Action>)`.
- `PopupMenuItem::new(label).on_click(Fn(&ClickEvent,&mut Window,&mut App)).checked(bool)
  .disabled(bool).danger().action(Box<dyn Action>)` (shows the shortcut).
- `Button::dropdown_menu(|menu, window, cx| menu..)` (trait `DropdownMenu`).

## 10. Keys (`G/keymap/binding.rs`)

`actions!(ns, [A, B])`; `cx.bind_keys([KeyBinding::new("f5", A, None),
KeyBinding::new("ctrl-enter", A, Some("Input"))])`; element `.key_context("Cobalt")
.track_focus(&focus).on_action(cx.listener(|this, _: &A, window, cx| ..))`; global
`cx.on_action(|_: &A, cx| ..)`. Actions travel the focused element's ancestor path.

## 11. Accessibility (`G/elements/div.rs`)

`.id(..).role(Role::X).aria_label(s).accessibility_id(s).aria_selected(b).aria_expanded(b)`,
`.test_support()` (`gpui_kit::TestSupportExt`; only with the test-support feature). Button names:
`accessibility_label`, then `label`, then `tooltip`. Checkbox: `.label`. ListItem: needs
`.accessibility_label`. Tab: `.aria_label` or the label. DataTable cells: `cell_label`.

## 12. Theme (`C/theme/*`)

`cx.theme()` (derefs to the colors): `background foreground border muted muted_foreground accent
primary danger warning success info sidebar sidebar_foreground sidebar_border title_bar status_bar
table table_head table_even table_hover table_active list_active tab_bar tab_active popover input
ring selection overlay link`; `mode`, `font_family`, `mono_font_family`, `radius`, `is_dark()`.
`Theme::change(ThemeMode::Dark, Some(window), cx)`; `Theme::sync_system_appearance(Some(window), cx)`.

## 13. Smaller components

`StatusBar::new().left(el).right(el)`; `Sidebar`, `SidebarGroup`, `SidebarMenu`,
`SidebarMenuItem::new(label).icon(..).active(b).on_click(..)`; `Spinner::new().small()`;
`Checkbox::new(id).label(..).checked(b).on_click(Fn(&bool, &mut Window, &mut App))`;
`SelectState::new(Vec<String>, Some(IndexPath::new(0)), window, cx)`, `Select::new(&s)`,
`SelectEvent::Confirm(Option<String>)`, `selected_value()`; `Kbd::label("F5")`;
`Button::tooltip(s)`, `.tooltip_with_action(s, &A, None)`; buttons `.primary() .ghost() .danger()
.outline() .icon(IconName::X) .loading(b) .disabled(b)`. Icon names: PascalCase of
`gpui-kit-assets-1.0.0/default-icons.txt` (Lucide).

## 14. gpui basics

`cx.spawn(async move |this, cx| ..)`, `this.update(cx, |v, cx| ..)`, `cx.spawn_in(window, ..)` +
`update_in`, `cx.background_executor().timer(d).await`, `cx.background_spawn(fut)`,
`entity.update(cx, ..)`, `cx.subscribe(..)`, `cx.listener(..)`,
`cx.write_to_clipboard(ClipboardItem::new_string(s))`, `window.request_animation_frame()`,
`cx.on_next_frame(window, ..)`, `focus_handle.focus(window, cx)`,
`.on_drop(cx.listener(|this, paths: &ExternalPaths, w, cx| ..))`,
`uniform_list(id, count, cx.processor(|this, range, w, cx| Vec<_>))`, `.overflow_y_scroll()` (needs
an id), `.on_click` (needs an id), `ev.click_count()`, `.when(..)` / `.when_some(..)` via
`gpui_kit::prelude::FluentBuilder`.
