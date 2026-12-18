//! egui_agent integration. The verb set lives in `cobalt_workbench::agent` (its doc lists every
//! verb); this file adds the verbs only egui can serve (`viewport`, `spin`, `perf`, `pointer`,
//! `press`, `type_text`, `paste`, `focus`, `fonts`, `complete`) and [`EguiFront`], what the
//! shared verbs need from the egui front end.

use crate::app::CobaltApp;
use crate::commands::{Command, Keymap};
use crate::state::ToastKind;
use crate::ui::editor::EditorTabExt;
use crate::ui::theme::Theme;
use cobalt_core::{RunId, Settings, TabId};
use cobalt_workbench::agent::{self as verbs, arg_str, Front};
use cobalt_workbench::Workbench;
use egui_agent::{Action, ActionResult, AgentApp, Snapshot, SnapshotCtx};
use serde_json::{json, Value};
use std::cell::RefCell;

/// The egui app's parts a shared verb may need, borrowed apart from the workbench.
struct EguiFront<'a> {
    egui: &'a egui::Context,
    theme: &'a mut Theme,
    keymap: &'a mut Keymap,
    toasts: &'a mut egui_notify::Toasts,
    applied_theme: &'a mut Option<bool>,
    applied_scale: &'a mut f32,
}

impl Front for EguiFront<'_> {
    fn run_command(&mut self, wb: &mut Workbench, c: Command) {
        let toasts = RefCell::new(Vec::new());
        let theme = self.theme.clone();
        {
            let (state, cx) = wb.split(&toasts);
            let mut f = crate::ui::shell::Frame { state, cx: &cx, theme: &theme, keymap: self.keymap, egui: self.egui };
            crate::ui::shell::dispatch(&mut f, c);
        }
        for (_, m) in toasts.into_inner() {
            self.toasts.info(m);
        }
    }

    fn theme_name(&self) -> &'static str {
        theme_name(self.theme)
    }

    fn show_toasts(&mut self, list: Vec<(ToastKind, String)>) {
        for (k, m) in list {
            let t = match k {
                ToastKind::Error => self.toasts.error(m),
                ToastKind::Warning => self.toasts.warning(m),
                ToastKind::Success => self.toasts.success(m),
                ToastKind::Info => self.toasts.info(m),
            };
            t.closable(true);
        }
    }

    fn apply_settings(&mut self, wb: &mut Workbench, new: Settings) {
        let change = wb.apply_settings(new);
        crate::app::follow_settings_with(self.egui, wb, self.keymap, self.theme, self.applied_theme, self.applied_scale, change);
    }

    fn focus_grid(&mut self, tab: TabId, run: RunId, set_index: usize) {
        self.egui.memory_mut(|m| m.request_focus(egui::Id::unique(("grid", tab, run, set_index)).with("kb-focus")));
    }

    fn font_packs(&self) -> Vec<&'static str> {
        crate::fonts::requested()
    }
}

fn theme_name(theme: &Theme) -> &'static str {
    if theme.is_dark() {
        "dark"
    } else {
        "light"
    }
}

/// `state_json` from `&self` (the snapshot): only the read-only parts of [`Front`] are used.
struct EguiLook<'a>(&'a Theme);

impl Front for EguiLook<'_> {
    fn run_command(&mut self, _: &mut Workbench, _: Command) {}

    fn theme_name(&self) -> &'static str {
        theme_name(self.0)
    }

    fn show_toasts(&mut self, _: Vec<(ToastKind, String)>) {}

    fn font_packs(&self) -> Vec<&'static str> {
        crate::fonts::requested()
    }
}

impl CobaltApp {
    fn state_json(&self) -> Value {
        verbs::state_json(&self.wb, &EguiLook(&self.theme))
    }
}

impl AgentApp for CobaltApp {
    fn snapshot(&self, cx: &SnapshotCtx<'_>) -> Snapshot {
        Snapshot::new().nodes(cx.registry_nodes()).nodes(cx.accesskit_nodes()).nodes(cx.event_nodes()).with_data(&self.state_json())
    }

    fn dispatch(&mut self, action: &Action, egui: &egui::Context) -> ActionResult {
        let args = action.args();
        match action.name() {
            "viewport" => {
                // {w, h} in logical points: resize the window (perf experiments)
                let num = |k: &str| args.and_then(|a| a.get(k)).and_then(|v| v.as_f64());
                let (Some(w), Some(h)) = (num("w"), num("h")) else { return ActionResult::BadArgs("w and h are required".into()) };
                egui.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(w as f32, h as f32)));
                egui.request_repaint();
                ActionResult::ok()
            }
            "spin" => {
                // {ms}: repaint continuously for that long, then read `perf` for the real frame rate
                let ms = args.and_then(|a| a.get("ms")).and_then(|v| v.as_u64()).unwrap_or(3000);
                self.spin_until = Some(std::time::Instant::now() + std::time::Duration::from_millis(ms));
                egui.request_repaint();
                ActionResult::ok()
            }
            "perf" => {
                // last 2-second window: frames per second, mean / max frame CPU ms, adapter in use
                let (fps, mean_ms, max_ms) = self.perf.last;
                ActionResult::with(&json!({
                    "fps": fps,
                    "mean_frame_ms": mean_ms,
                    "max_frame_ms": max_ms,
                    "wall_ms": self.perf.last_wall_ms,
                    "total_frames": self.perf.total_frames,
                    "adapter": crate::gpu::adapter_label(),
                    "software": crate::gpu::is_software(),
                }))
            }
            // fonts: the font manager — {action: state | download | remove | refresh | set_ui | set_mono | suggest, id?, value?}
            "fonts" => {
                let action = arg_str(args, "action").unwrap_or_else(|| "state".into());
                match action.as_str() {
                    "download" | "remove" => {
                        let Some(id) = arg_str(args, "id") else { return ActionResult::BadArgs("id is required".into()) };
                        self.wb.state.fonts.actions.push(if action == "download" { crate::state::FontAction::Download(id) } else { crate::state::FontAction::Remove(id) });
                        egui.request_repaint();
                    }
                    "refresh" => {
                        self.wb.state.fonts.actions.push(crate::state::FontAction::Refresh);
                        egui.request_repaint();
                    }
                    "set_ui" | "set_mono" => {
                        let v = arg_str(args, "value").unwrap_or_default();
                        self.wb.state.settings_patch.push(if action == "set_ui" { crate::state::SettingsPatch::UiFont(v) } else { crate::state::SettingsPatch::MonoFont(v) });
                        egui.request_repaint();
                    }
                    // suggest: pretend a script had no system font (the suggestion card appears when a pack covers it)
                    "suggest" => {
                        let Some(p) = arg_str(args, "pack").and_then(|s| crate::fonts::Pack::parse(&s)) else { return ActionResult::BadArgs("pack is required (e.g. Symbols)".into()) };
                        let dir = crate::fonts::fonts_dir(&self.wb.paths);
                        if let Some(e) = crate::fonts::registry().entries.iter().find(|e| e.kind == "fallback" && e.covers(p) && !e.is_installed(&dir)) {
                            self.wb.state.fonts.suggest = Some(crate::state::FontSuggest { packs: vec![p], entry_id: e.id.clone() });
                        }
                        egui.request_repaint();
                    }
                    _ => {}
                }
                let mut v = crate::fonts::status_json(&self.wb.settings, &self.wb.paths);
                v["downloads"] = json!(self.wb.state.fonts.downloads.iter().map(|(id, p)| { let p = p.lock(); json!({"id": id, "done": p.done, "total": p.total, "stage": p.stage, "finished": p.finished.as_ref().map(|r| r.is_ok())}) }).collect::<Vec<_>>());
                v["suggest"] = json!(self.wb.state.fonts.suggest.as_ref().map(|s| json!({"entry": s.entry_id, "packs": s.packs})));
                v["registry_note"] = json!(self.wb.state.fonts.registry_note);
                ActionResult::with(&v)
            }
            "complete" => {
                let Some(t) = self.wb.state.active_mut() else { return ActionResult::BadArgs("no active tab".into()) };
                if let Some(text) = arg_str(args, "set") {
                    t.text = text;
                }
                if let Some(text) = arg_str(args, "append") {
                    t.text.push_str(&text);
                }
                // `cursor`: a byte offset (default: the end)
                let cursor = args.and_then(|a| a.get("cursor")).and_then(Value::as_u64).map(|c| c as usize).unwrap_or(t.text.len()).min(t.text.len());
                t.editor.cursor = t.text[..cursor].chars().count();
                t.editor.pending_edit = Some(crate::state::PendingEdit::SetCursor(t.editor.cursor));
                // `data: true` opens the way a space or quote does (only for joins / values)
                if args.and_then(|a| a.get("data")).and_then(Value::as_bool).unwrap_or(false) {
                    t.editor.completion = None;
                    crate::ui::editor::open_completion_data(&mut t.host(), cursor, egui::pos2(460.0, 120.0));
                } else {
                    crate::ui::editor::open_completion(&mut t.host(), cursor, egui::pos2(460.0, 120.0), true);
                }
                let items: Vec<String> = t.editor.completion.as_ref().map(|c| c.items.iter().map(|i| i.label.clone()).collect()).unwrap_or_default();
                let entries: Vec<Value> = t.editor.completion.as_ref().map(|c| c.items.iter().take(20).map(|i| json!({"label": i.label, "insert": i.insert, "detail": i.detail})).collect()).unwrap_or_default();
                let range = t.editor.completion.as_ref().map(|c| json!([c.replace_start, c.replace_end]));
                // `save_report: true`: what the popup's "Save a test case" link does
                let report = if args.and_then(|a| a.get("save_report")).and_then(Value::as_bool).unwrap_or(false) { Some(crate::ui::editor::save_completion_report(&mut t.host())) } else { None };
                let waiting = t.editor.values_wait.as_ref().map(|w| w.0.clone());
                let mut loaded: Vec<String> = t.editor.column_values.keys().cloned().collect();
                loaded.sort();
                egui.request_repaint();
                ActionResult::with(&json!({"items": items, "entries": entries, "range": range, "waiting_values": waiting, "values_loaded": loaded, "report": report}))
            }
            "press" => {
                let Some(name) = arg_str(args, "key") else { return ActionResult::BadArgs("key is required".into()) };
                let Some(key) = egui::Key::from_name(&name) else { return ActionResult::BadArgs(format!("unknown key {name}")) };
                let flag = |k: &str| args.and_then(|a| a.get(k)).and_then(|v| v.as_bool()).unwrap_or(false);
                let modifiers = egui::Modifiers { alt: flag("alt"), ctrl: flag("ctrl"), shift: flag("shift"), mac_cmd: false, command: flag("ctrl") };
                self.injected_events.push(egui::Event::Key { key, physical_key: None, pressed: true, repeat: false, modifiers });
                // `text`: the character the platform would also deliver for this keystroke (Windows
                // sends "F" for Alt+Shift+F); lets a script reproduce a shortcut that types
                if let Some(t) = arg_str(args, "text") {
                    self.injected_events.push(egui::Event::Text(t));
                }
                self.injected_events.push(egui::Event::Key { key, physical_key: None, pressed: false, repeat: false, modifiers });
                // the platform turns Ctrl+C/X/V into dedicated events; mirror that for injected keys
                if modifiers.ctrl && !modifiers.shift {
                    match key {
                        egui::Key::C => self.injected_events.push(egui::Event::Copy),
                        egui::Key::X => self.injected_events.push(egui::Event::Cut),
                        _ => {}
                    }
                }
                egui.request_repaint();
                ActionResult::ok()
            }
            "pointer" => {
                // {action: click|rclick|dblclick|drag|move|scroll, x, y, x2?, y2?, dy?, dx?, shift?, ctrl?, alt?} in screenshot pixels.
                // Each step lands in its own frame via raw_input_hook, so egui treats it like a real mouse.
                let act = arg_str(args, "action").unwrap_or_else(|| "click".into());
                let num = |k: &str| args.and_then(|a| a.get(k)).and_then(|v| v.as_f64());
                let flag = |k: &str| args.and_then(|a| a.get(k)).and_then(|v| v.as_bool()).unwrap_or(false);
                let (Some(x), Some(y)) = (num("x"), num("y")) else { return ActionResult::BadArgs("x and y are required".into()) };
                let ppp = egui.pixels_per_point();
                let at = |x: f64, y: f64| egui::pos2(x as f32 / ppp, y as f32 / ppp);
                let modifiers = egui::Modifiers { alt: flag("alt"), ctrl: flag("ctrl"), shift: flag("shift"), mac_cmd: false, command: flag("ctrl") };
                let button = if act == "rclick" { egui::PointerButton::Secondary } else { egui::PointerButton::Primary };
                let press = |pos: egui::Pos2, pressed: bool| egui::Event::PointerButton { pos, button, pressed, modifiers };
                let mut steps: Vec<Vec<egui::Event>> = vec![vec![egui::Event::PointerMoved(at(x, y))]];
                match act.as_str() {
                    "move" => {}
                    // down / up: half a gesture, so a drag can pause mid-way (a screenshot of the drag state)
                    "down" => steps.push(vec![press(at(x, y), true)]),
                    "up" => steps.push(vec![press(at(x, y), false)]),
                    // scroll: a mouse wheel at (x, y); dy in points, positive scrolls the content down
                    "scroll" => {
                        let dy = args.and_then(|a| a.get("dy")).and_then(|v| v.as_f64()).unwrap_or(300.0) as f32;
                        let dx = args.and_then(|a| a.get("dx")).and_then(|v| v.as_f64()).unwrap_or(0.0) as f32;
                        steps.push(vec![egui::Event::MouseWheel { unit: egui::MouseWheelUnit::Point, delta: egui::vec2(-dx, -dy), modifiers, source: egui::MouseWheelSource::Unknown, phase: egui::TouchPhase::Move }]);
                    }
                    "click" | "rclick" => {
                        steps.push(vec![press(at(x, y), true)]);
                        steps.push(vec![press(at(x, y), false)]);
                    }
                    "dblclick" | "tripleclick" => {
                        for _ in 0..(if act == "dblclick" { 2 } else { 3 }) {
                            steps.push(vec![press(at(x, y), true)]);
                            steps.push(vec![press(at(x, y), false)]);
                        }
                    }
                    // drag: press, move, release; dbldrag / tripledrag: click(s) first, then press
                    // and drag from the same point (word / line selection extended by dragging)
                    "drag" | "dbldrag" | "tripledrag" => {
                        let (Some(x2), Some(y2)) = (num("x2"), num("y2")) else { return ActionResult::BadArgs("x2 and y2 are required for drag".into()) };
                        let pre = match act.as_str() {
                            "dbldrag" => 1,
                            "tripledrag" => 2,
                            _ => 0,
                        };
                        for _ in 0..pre {
                            steps.push(vec![press(at(x, y), true)]);
                            steps.push(vec![press(at(x, y), false)]);
                        }
                        steps.push(vec![press(at(x, y), true)]);
                        let n = 8;
                        for i in 1..=n {
                            let t = i as f64 / n as f64;
                            steps.push(vec![egui::Event::PointerMoved(at(x + (x2 - x) * t, y + (y2 - y) * t))]);
                        }
                        steps.push(vec![press(at(x2, y2), false)]);
                    }
                    _ => return ActionResult::BadArgs("unknown pointer action".into()),
                }
                // modifiers must hold for every step of the gesture (moves included)
                if modifiers != egui::Modifiers::default() {
                    for s in &mut steps {
                        s.insert(0, egui::Event::ModifiersChanged(modifiers));
                    }
                }
                self.injected_pointer.extend(steps);
                egui.request_repaint();
                ActionResult::ok()
            }
            "type_text" => {
                let text = arg_str(args, "text").unwrap_or_default();
                self.injected_events.push(egui::Event::Text(text));
                egui.request_repaint();
                ActionResult::ok()
            }
            "paste" => {
                // {text}: a paste event with this text (the OS clipboard is not involved)
                let text = arg_str(args, "text").unwrap_or_default();
                self.injected_events.push(egui::Event::Paste(text));
                egui.request_repaint();
                ActionResult::ok()
            }
            "focus" => {
                // which widget holds keyboard focus, and whether it is the active editor
                let focused = egui.memory(|m| m.focused()).map(|id| format!("{id:?}"));
                let editor = self.wb.state.active_tab.and_then(|i| self.wb.state.tabs.get(i)).map(|t| format!("{:?}", egui::Id::unique(("cobalt-editor", t.id))));
                ActionResult::with(&json!({"focused": focused, "editor": editor, "is_editor": focused.is_some() && focused == editor}))
            }
            name => {
                let CobaltApp { wb, theme, keymap, toasts, applied_theme, applied_scale, .. } = self;
                let mut front = EguiFront { egui, theme, keymap, toasts, applied_theme, applied_scale };
                match verbs::dispatch(wb, &mut front, name, args) {
                    verbs::ActionResult::Ok(v) => ActionResult::Handled(v),
                    verbs::ActionResult::BadArgs(m) => ActionResult::BadArgs(m),
                    verbs::ActionResult::Rejected(m) => ActionResult::Rejected(m),
                    verbs::ActionResult::Unhandled => ActionResult::Unhandled,
                }
            }
        }
    }
}
