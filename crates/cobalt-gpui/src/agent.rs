//! The dev agent channel (`--features agent`, on only with `COBALT_AGENT=1`), built on uipilot
//! (<https://ui-pilot.dev>).
//!
//! uipilot serves the pipe, reads the accessibility tree GPUI builds, and acts on elements by label
//! or role (`query`, `set-value`, `wait-for`, `invoke click --target …`). A verb with no target
//! goes to Cobalt first: the workbench's verbs (`cobalt_workbench::agent`) and the few in this file
//! that only a front end can answer. `snapshot` carries `state` under `data`.
//!
//! Pipe name: `COBALT_AGENT_PIPE`, default `cobalt.agent`. `--features agent-shots` adds the
//! `screenshot` command, drawn by GPUI itself, so it works while the Windows session is locked.

use uipilot_gpui::{Action, AgentApp, Config, Control, Snapshot, SnapshotCx, Transport};

/// The control channel: a pass-through unless `COBALT_AGENT` is set.
pub fn control() -> Control {
    let name = std::env::var("COBALT_AGENT_PIPE").unwrap_or_else(|_| "cobalt.agent".into());
    let control = Control::spawn(Config { enabled: std::env::var_os("COBALT_AGENT").is_some(), transport: Transport::Pipe(name), ..Default::default() });
    if headless() {
        draw_frames(control.hub());
    }
    control
}

/// Draw ten frames a second, as a display would. GPUI's headless windows have no frame clock, so
/// what the app does when it draws (a snippet's first selection, for one) would wait for the next
/// command that needs a frame. uipilot draws one before it answers `screenshot`, which Linux then
/// refuses.
fn draw_frames(hub: uipilot_gpui::CommandHub) {
    let _ = std::thread::Builder::new().name("cobalt-headless-frames".into()).spawn(move || loop {
        std::thread::sleep(std::time::Duration::from_millis(100));
        let _ = hub.request(uipilot_gpui::Command::Screenshot);
    });
}

/// Whether to run with no display (`COBALT_HEADLESS=1`): windows lay out and take input, and nothing
/// is drawn. GPUI has this on Linux only. The CI checks use it (scripts/headless.sh).
pub fn headless() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("COBALT_AGENT").is_some() && std::env::var_os("COBALT_HEADLESS").is_some()
}

/// The main window and its view, which answer Cobalt's own verbs.
pub struct Main {
    pub window: AnyWindowHandle,
    pub view: Entity<CobaltView>,
}

impl AgentApp for Main {
    fn snapshot(&mut self, cx: &mut SnapshotCx<'_>) -> Snapshot {
        let state = self.view.update(cx.app(), |v, cx| v.agent_state(cx));
        cx.default_snapshot().with_data(&state)
    }

    fn dispatch(&mut self, action: &Action, cx: &mut App) -> uipilot_gpui::ActionResult {
        let Action::Invoke { target: None, name, args } = action else {
            return uipilot_gpui::ActionResult::Unhandled;
        };
        let args = args.as_ref().filter(|a| !a.is_null());
        // {window: "plan" | "results" | "dashboard" | "cell"} sends input to a pop-out window
        let popout = args.and_then(|a| a.get("window")).and_then(|w| w.as_str()).filter(|_| matches!(name.as_str(), "press" | "pointer" | "viewport"));
        let r = if let Some(kind) = popout {
            match crate::popout::handle(self.view.read(cx), kind) {
                None => ActionResult::BadArgs(format!("no {kind} window is open")),
                Some(h) => h.update(cx, |_, window, cx| popout_input(name, args, window, cx)).unwrap_or_else(|e| ActionResult::BadArgs(e.to_string())),
            }
        } else {
            let view = self.view.clone();
            self.window.update(cx, |_, window, cx| view.update(cx, |v, cx| v.agent_verb(name, args, window, cx))).unwrap_or_else(|e| ActionResult::Rejected(e.to_string()))
        };
        match r {
            ActionResult::Ok(v) => uipilot_gpui::ActionResult::Handled(v),
            ActionResult::BadArgs(m) => uipilot_gpui::ActionResult::BadArgs(m),
            ActionResult::Rejected(m) => uipilot_gpui::ActionResult::Rejected(m),
            ActionResult::Unhandled => uipilot_gpui::ActionResult::Unhandled,
        }
    }
}

fn popout_input(verb: &str, args: Option<&serde_json::Value>, window: &mut Window, cx: &mut App) -> ActionResult {
    match verb {
        "press" => match keystroke(args) {
            Ok(k) => {
                window.dispatch_keystroke(k, cx);
                ActionResult::ok()
            }
            Err(m) => ActionResult::BadArgs(m),
        },
        "pointer" => match pointer(args, window) {
            Ok(events) => {
                for e in events {
                    window.dispatch_event(e, cx);
                }
                ActionResult::ok()
            }
            Err(m) => ActionResult::BadArgs(m),
        },
        _ => viewport(window),
    }
}

use crate::app::CobaltView;
use cobalt_workbench::agent::{self as verbs, ActionResult};
use cobalt_workbench::commands::Command;
use cobalt_workbench::state::ToastKind;
use cobalt_workbench::Workbench;
use gpui_kit::*;
use gpui_kit::component::ActiveTheme as _;

fn viewport(window: &Window) -> ActionResult {
    let b = window.bounds();
    let v = window.viewport_size();
    ActionResult::with(&serde_json::json!({"origin": [b.origin.x.as_f32(), b.origin.y.as_f32()], "size": [v.width.as_f32(), v.height.as_f32()], "scale": window.scale_factor()}))
}

/// What a verb asked of the window; done once the verb returns (the window is borrowed by then).
#[derive(Default)]
struct GpuiFront {
    dark: bool,
    look: serde_json::Value,
    commands: Vec<Command>,
    toasts: Vec<(ToastKind, String)>,
    settings: Option<cobalt_core::Settings>,
}

impl verbs::Front for GpuiFront {
    fn run_command(&mut self, _: &mut Workbench, c: Command) {
        self.commands.push(c);
    }

    fn theme_name(&self) -> &'static str {
        if self.dark {
            "dark"
        } else {
            "light"
        }
    }

    fn look(&self) -> serde_json::Value {
        self.look.clone()
    }

    fn show_toasts(&mut self, list: Vec<(ToastKind, String)>) {
        self.toasts.extend(list);
    }

    fn apply_settings(&mut self, wb: &mut Workbench, new: cobalt_core::Settings) {
        wb.apply_settings(new.clone());
        self.settings = Some(new);
    }
}

impl CobaltView {
    /// `state`, for a snapshot's `data`.
    fn agent_state(&mut self, cx: &mut Context<Self>) -> serde_json::Value {
        self.pull_editors(cx);
        verbs::state_json(&self.wb, &self.agent_front(cx))
    }

    fn agent_front(&self, cx: &App) -> GpuiFront {
        GpuiFront { dark: cx.theme().is_dark(), look: crate::themes::describe(cx.theme()), ..Default::default() }
    }

    /// One of Cobalt's own verbs.
    fn agent_verb(&mut self, action: &str, args: Option<&serde_json::Value>, window: &mut Window, cx: &mut Context<Self>) -> ActionResult {
        self.pull_editors(cx);
        let mut front = self.agent_front(cx);
        let r = match action {
            // the GPUI build's own verbs
            // keys go through GPUI's own dispatch (the key bindings, the focused element, the
            // text input), after this request, so a locked session does not block them
            "press" => match keystroke(args) {
                Ok(k) => {
                    window.defer(cx, move |window, cx| {
                        window.dispatch_keystroke(k, cx);
                    });
                    ActionResult::ok()
                }
                Err(m) => ActionResult::BadArgs(m),
            },
            "type_text" => {
                let text = args.and_then(|a| a.get("text")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                window.defer(cx, move |window, cx| {
                    for ch in text.chars() {
                        let key = if ch == ' ' { "space".to_string() } else { ch.to_lowercase().to_string() };
                        window.dispatch_keystroke(Keystroke { modifiers: Modifiers { shift: ch.is_uppercase(), ..Default::default() }, key, key_char: Some(ch.to_string()) }, cx);
                    }
                });
                ActionResult::ok()
            }
            // the window's place and scale, to turn UI Automation's screen rectangles into
            // the window coordinates `pointer` takes
            "viewport" => viewport(window),
            // mouse input through GPUI's own dispatch (hit testing, drags, context menus)
            "pointer" => match pointer(args, window) {
                Ok(events) => {
                    window.defer(cx, move |window, cx| {
                        for e in events {
                            window.dispatch_event(e, cx);
                        }
                    });
                    ActionResult::ok()
                }
                Err(m) => ActionResult::BadArgs(m),
            },
            // {path, set?}: the chart in view to a .png or .svg file, without the file dialog
            "chart_save" => {
                let arg = |k: &str| args.and_then(|a| a.get(k));
                match arg("path").and_then(|p| p.as_str()) {
                    None => ActionResult::BadArgs("path is required".into()),
                    Some(p) => {
                        let set = arg("set").and_then(|s| s.as_u64()).unwrap_or(0) as usize;
                        if crate::grid::results::chart::save_to(self, set, p.into(), cx) { ActionResult::ok() } else { ActionResult::Rejected("no chart in view".into()) }
                    }
                }
            }
            // {path}: a PNG file as the feedback window's picture, without the file dialog
            "feedback_open" => match args.and_then(|a| a.get("path")).and_then(|p| p.as_str()) {
                None => ActionResult::BadArgs("path is required".into()),
                Some(p) => {
                    crate::overlays::feedback::read(self, p.into(), cx);
                    ActionResult::ok()
                }
            },
            // {path}: the feedback window's picture with its marks, without the file dialog
            "feedback_save" => match args.and_then(|a| a.get("path")).and_then(|p| p.as_str()) {
                None => ActionResult::BadArgs("path is required".into()),
                Some(p) if crate::overlays::feedback::write(self, p.into(), cx) => ActionResult::ok(),
                Some(_) => ActionResult::Rejected("no feedback picture".into()),
            },
            "screenshot" | "paste" | "focus" | "complete" | "spin" | "perf" | "fonts" => ActionResult::Rejected(format!("{action} is not in the GPUI build; use cobalt-uia for input")),
            "password" => {
                // the masked box hides its value from UI Automation, so agents answer here
                let pw = args.and_then(|a| a.get("password")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                if let cobalt_workbench::state::Dialog::Password { password, .. } = &mut self.wb.state.dialog {
                    *password = pw;
                    self.submit_password_value(window, cx);
                    ActionResult::ok()
                } else {
                    ActionResult::Rejected("no password prompt is open".into())
                }
            }
            _ => verbs::dispatch(&mut self.wb, &mut front, action, args),
        };
        self.add_toasts(std::mem::take(&mut front.toasts));
        for c in std::mem::take(&mut front.commands) {
            self.command(c, window, cx);
        }
        if front.settings.is_some() {
            cx.refresh_windows();
        }
        self.pump(window, cx);
        cx.notify();
        r
    }
}

/// The keystroke of a `press` request: `{key, ctrl?, shift?, alt?, text?}` with the egui key
/// names the scripts use (`Enter`, `Escape`, `F5`, `N`, `ArrowDown`).
fn keystroke(args: Option<&serde_json::Value>) -> Result<Keystroke, String> {
    let get = |k: &str| args.and_then(|a| a.get(k));
    let name = get("key").and_then(|v| v.as_str()).ok_or("key is required")?;
    let flag = |k: &str| get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let key = match name {
        "ArrowUp" => "up".to_string(),
        "ArrowDown" => "down".to_string(),
        "ArrowLeft" => "left".to_string(),
        "ArrowRight" => "right".to_string(),
        "PageUp" => "pageup".to_string(),
        "PageDown" => "pagedown".to_string(),
        "Space" => "space".to_string(),
        n if n.is_empty() => return Err("key is required".into()),
        n => n.to_lowercase(),
    };
    let modifiers = Modifiers { control: flag("ctrl"), shift: flag("shift"), alt: flag("alt"), ..Default::default() };
    let plain = !modifiers.control && !modifiers.alt;
    let key_char = get("text").and_then(|v| v.as_str()).map(str::to_string).or_else(|| match key.as_str() {
        "space" if plain => Some(" ".into()),
        k if plain && k.chars().count() == 1 => Some(if modifiers.shift { k.to_uppercase() } else { k.to_string() }),
        _ => None,
    });
    Ok(Keystroke { modifiers, key, key_char })
}

/// The events of a `pointer` request: `{action: click|rclick|dblclick|drag|move|wheel, x, y, x2?, y2?,
/// dx?, dy? (wheel, in lines; up is positive), ctrl?, shift?, alt?, screen?}`. Coordinates are window pixels, or with `screen: true` the
/// physical screen pixels UI Automation reports (converted with the window's place and scale).
fn pointer(args: Option<&serde_json::Value>, window: &Window) -> Result<Vec<PlatformInput>, String> {
    let get = |k: &str| args.and_then(|a| a.get(k));
    let num = |k: &str| get(k).and_then(|v| v.as_f64()).map(|f| f as f32);
    let flag = |k: &str| get(k).and_then(|v| v.as_bool()).unwrap_or(false);
    let action = get("action").and_then(|v| v.as_str()).unwrap_or("click");
    let (scale, origin) = (window.scale_factor(), window.bounds().origin);
    let at = |x: f32, y: f32| {
        if flag("screen") {
            point(px(x / scale) - origin.x, px(y / scale) - origin.y)
        } else {
            point(px(x), px(y))
        }
    };
    let p = at(num("x").ok_or("x is required")?, num("y").ok_or("y is required")?);
    let modifiers = Modifiers { control: flag("ctrl"), shift: flag("shift"), alt: flag("alt"), ..Default::default() };
    let mv = |position, pressed_button| PlatformInput::MouseMove(MouseMoveEvent { position, pressed_button, modifiers });
    let down = |position, button, click_count| PlatformInput::MouseDown(MouseDownEvent { button, position, modifiers, click_count, first_mouse: false });
    let up = |position, button, click_count| PlatformInput::MouseUp(MouseUpEvent { button, position, modifiers, click_count });
    let left = MouseButton::Left;
    Ok(match action {
        "move" => vec![mv(p, None)],
        "click" => vec![mv(p, None), down(p, left, 1), up(p, left, 1)],
        "dblclick" => vec![mv(p, None), down(p, left, 1), up(p, left, 1), down(p, left, 2), up(p, left, 2)],
        "rclick" => vec![mv(p, None), down(p, MouseButton::Right, 1), up(p, MouseButton::Right, 1)],
        "drag" => {
            let q = at(num("x2").ok_or("x2 is required")?, num("y2").ok_or("y2 is required")?);
            let mut out = vec![mv(p, None), down(p, left, 1)];
            for i in 1..=8 {
                let t = i as f32 / 8.0;
                out.push(mv(point(p.x + (q.x - p.x) * t, p.y + (q.y - p.y) * t), Some(left)));
            }
            out.push(up(q, left, 1));
            out
        }
        // files from outside the window: {action: files, paths, phase?: enter (default) | drop | exit}
        "files" => match get("phase").and_then(|v| v.as_str()).unwrap_or("enter") {
            "enter" => {
                let paths: Vec<std::path::PathBuf> = get("paths").and_then(|v| v.as_array()).map(|a| a.iter().filter_map(|p| p.as_str()).map(Into::into).collect()).unwrap_or_default();
                vec![PlatformInput::FileDrop(FileDropEvent::Entered { position: p, paths: ExternalPaths(paths.into()) })]
            }
            "drop" => vec![PlatformInput::FileDrop(FileDropEvent::Submit { position: p })],
            _ => vec![PlatformInput::FileDrop(FileDropEvent::Exited)],
        },
        "wheel" => {
            let delta = ScrollDelta::Lines(point(num("dx").unwrap_or(0.0), num("dy").unwrap_or(0.0)));
            vec![mv(p, None), PlatformInput::Scroll(ScrollEvent { position: p, delta, modifiers, ..Default::default() })]
        }
        other => return Err(format!("unknown pointer action {other}")),
    })
}
