//! The dev agent channel on the GPUI build (`--features agent`, on only with `COBALT_AGENT=1`).
//!
//! It speaks egui_agent's wire protocol (newline-delimited JSON on a named pipe), so
//! `egui-agent-cli` and the `scripts/agent-*.sh` drivers work against either front end. The verbs
//! are the workbench's (`cobalt_workbench::agent`); this file is the transport and the few verbs
//! only a front end can answer.
//!
//! Pipe name: `COBALT_AGENT_PIPE`, default `cobalt.agent`. Requests are handed to the window's
//! foreground task and answered from there.

use futures_channel::mpsc::UnboundedSender;
use futures_channel::oneshot;
use interprocess::local_socket::traits::Listener as _;
use interprocess::local_socket::{GenericNamespaced, ListenerOptions, ToNsName};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};

/// What the foreground answers.
pub enum Reply {
    /// `invoked.result`
    Invoked(Value),
    /// `snapshot.data`
    Snapshot(Value),
    /// An agent error: (kind, detail), e.g. ("bad_args", "profile is required").
    Err(&'static str, String),
}

pub enum Request {
    Invoke { action: String, args: Option<Value>, reply: oneshot::Sender<Reply> },
    Snapshot { reply: oneshot::Sender<Reply> },
}

/// Start the pipe listener when `COBALT_AGENT` is set. Each request goes to `tx`.
pub fn serve(tx: UnboundedSender<Request>) {
    if std::env::var_os("COBALT_AGENT").is_none() {
        return;
    }
    let name = std::env::var("COBALT_AGENT_PIPE").unwrap_or_else(|_| "cobalt.agent".into());
    let _ = std::thread::Builder::new().name("cobalt-agent-pipe".into()).spawn(move || {
        let ns = match name.clone().to_ns_name::<GenericNamespaced>() {
            Ok(n) => n,
            Err(e) => return tracing::error!("agent: bad pipe name {name:?}: {e}"),
        };
        let listener = match ListenerOptions::new().name(ns).create_sync() {
            Ok(l) => l,
            Err(e) => return tracing::error!("agent: could not open pipe {name:?}: {e}"),
        };
        tracing::info!("agent: listening on {name:?}");
        loop {
            let Ok(stream) = listener.accept() else { continue };
            let tx = tx.clone();
            let _ = std::thread::Builder::new().name("cobalt-agent-conn".into()).spawn(move || {
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                loop {
                    line.clear();
                    match reader.read_line(&mut line) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                    if line.trim().is_empty() {
                        continue;
                    }
                    let resp = handle_line(&line, &tx);
                    let mut w = &stream;
                    if writeln!(w, "{resp}").and_then(|_| w.flush()).is_err() {
                        break;
                    }
                }
            });
        }
    });
}

fn handle_line(line: &str, tx: &UnboundedSender<Request>) -> Value {
    let req: Value = match serde_json::from_str(line) {
        Ok(v) => v,
        Err(e) => return err(0, "bad_request", format!("invalid request: {e}")),
    };
    let id = req.get("id").and_then(Value::as_u64).unwrap_or(0);
    let cmd = req.get("command").cloned().unwrap_or(Value::Null);
    let (reply_tx, reply_rx) = oneshot::channel();
    let request = match &cmd {
        Value::String(s) if s == "snapshot" => Request::Snapshot { reply: reply_tx },
        Value::Object(o) if o.contains_key("invoke") || o.contains_key("custom") => {
            let body = o.get("invoke").or_else(|| o.get("custom")).cloned().unwrap_or_default();
            let action = body.get("action").or_else(|| body.get("name")).and_then(Value::as_str).unwrap_or_default().to_string();
            let args = body.get("args").cloned().filter(|a| !a.is_null());
            Request::Invoke { action, args, reply: reply_tx }
        }
        Value::String(s) => return err(id, "not_supported", format!("{s} is not supported by the GPUI build")),
        Value::Object(o) => return err(id, "not_supported", format!("{} is not supported by the GPUI build", o.keys().next().cloned().unwrap_or_default())),
        _ => return err(id, "bad_request", "missing command".into()),
    };
    if tx.unbounded_send(request).is_err() {
        return err(id, "internal", "the window is gone".into());
    }
    match wait(reply_rx) {
        Some(Reply::Invoked(v)) => json!({"id": id, "ok": {"invoked": {"result": v}}}),
        Some(Reply::Snapshot(v)) => json!({"id": id, "ok": {"snapshot": {"nodes": [], "data": v}}}),
        Some(Reply::Err(kind, detail)) => err(id, kind, detail),
        None => err(id, "internal", "no reply".into()),
    }
}

/// Wait on a oneshot from the pipe thread (no async runtime here). Replies come back within a
/// frame, so a short poll is fine.
fn wait(mut rx: oneshot::Receiver<Reply>) -> Option<Reply> {
    loop {
        match rx.try_recv() {
            Ok(Some(r)) => return Some(r),
            Ok(None) => std::thread::sleep(std::time::Duration::from_millis(5)),
            Err(_) => return None,
        }
    }
}

fn err(id: u64, kind: &str, detail: String) -> Value {
    json!({"id": id, "err": {"kind": kind, "detail": detail}})
}

// ---- the foreground side: requests answered by the workbench's verbs ----

use crate::app::CobaltView;
use cobalt_workbench::agent::{self as verbs, ActionResult};
use cobalt_workbench::commands::Command;
use cobalt_workbench::state::ToastKind;
use cobalt_workbench::Workbench;
use futures_channel::mpsc::UnboundedReceiver;
use futures_util::StreamExt as _;
use gpui_kit::*;
use gpui_kit::component::ActiveTheme as _;

impl From<ActionResult> for Reply {
    fn from(r: ActionResult) -> Self {
        match r {
            ActionResult::Ok(v) => Reply::Invoked(v.unwrap_or(serde_json::Value::Null)),
            ActionResult::BadArgs(m) => Reply::Err("bad_args", m),
            ActionResult::Rejected(m) => Reply::Err("action_rejected", m),
            ActionResult::Unhandled => Reply::Err("unknown_action", "unknown action".into()),
        }
    }
}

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
    /// Answer agent requests on the window's foreground.
    pub fn listen_agent(&mut self, mut rx: UnboundedReceiver<Request>, window: &mut Window, cx: &mut Context<Self>) {
        cx.spawn_in(window, async move |this, cx| {
            while let Some(req) = rx.next().await {
                // not `update_in`: that is the window that drew last, which can be a pop-out
                let ok = cx.update(|window, cx| this.update(cx, |v, cx| v.agent_request(req, window, cx))).is_ok_and(|r| r.is_ok());
                if !ok {
                    break;
                }
            }
        })
        .detach();
    }

    fn agent_request(&mut self, req: Request, window: &mut Window, cx: &mut Context<Self>) {
        self.pull_editors(cx);
        let mut front = GpuiFront { dark: cx.theme().is_dark(), look: crate::themes::describe(cx.theme()), ..Default::default() };
        match req {
            Request::Snapshot { reply } => {
                let _ = reply.send(Reply::Snapshot(verbs::state_json(&self.wb, &front)));
            }
            Request::Invoke { action, args, reply } => {
                // {window: "plan" | "results" | "dashboard" | "cell"} sends input to a pop-out window
                if let Some(name) = args.as_ref().and_then(|a| a.get("window")).and_then(|w| w.as_str()).filter(|_| matches!(action.as_str(), "press" | "pointer" | "viewport")) {
                    let Some(h) = crate::popout::handle(self, name) else {
                        let _ = reply.send(Reply::from(ActionResult::BadArgs(format!("no {name} window is open"))));
                        return;
                    };
                    cx.defer(move |cx| {
                        let r = h.update(cx, |_, window, cx| match action.as_str() {
                            "press" => keystroke(args.as_ref()).map(|k| {
                                window.dispatch_keystroke(k, cx);
                                ActionResult::ok()
                            }),
                            "pointer" => pointer(args.as_ref(), window).map(|events| {
                                for e in events {
                                    window.dispatch_event(e, cx);
                                }
                                ActionResult::ok()
                            }),
                            _ => Ok(viewport(window)),
                        });
                        let _ = reply.send(Reply::from(r.unwrap_or_else(|e| Err(e.to_string())).unwrap_or_else(ActionResult::BadArgs)));
                    });
                    return;
                }
                let r = match action.as_str() {
                    // the GPUI build's own verbs
                    // keys go through GPUI's own dispatch (the key bindings, the focused element, the
                    // text input), after this request, so a locked session does not block them
                    "press" => match keystroke(args.as_ref()) {
                        Ok(k) => {
                            window.defer(cx, move |window, cx| {
                                window.dispatch_keystroke(k, cx);
                            });
                            ActionResult::ok()
                        }
                        Err(m) => ActionResult::BadArgs(m),
                    },
                    "type_text" => {
                        let text = args.as_ref().and_then(|a| a.get("text")).and_then(|v| v.as_str()).unwrap_or("").to_string();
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
                    "pointer" => match pointer(args.as_ref(), window) {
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
                        let arg = |k: &str| args.as_ref().and_then(|a| a.get(k));
                        match arg("path").and_then(|p| p.as_str()) {
                            None => ActionResult::BadArgs("path is required".into()),
                            Some(p) => {
                                let set = arg("set").and_then(|s| s.as_u64()).unwrap_or(0) as usize;
                                if crate::grid::results::chart::save_to(self, set, p.into(), cx) { ActionResult::ok() } else { ActionResult::Rejected("no chart in view".into()) }
                            }
                        }
                    }
                    // {path}: a PNG file as the feedback window's picture, without the file dialog
                    "feedback_open" => match args.as_ref().and_then(|a| a.get("path")).and_then(|p| p.as_str()) {
                        None => ActionResult::BadArgs("path is required".into()),
                        Some(p) => {
                            crate::overlays::feedback::read(self, p.into(), cx);
                            ActionResult::ok()
                        }
                    },
                    // {path}: the feedback window's picture with its marks, without the file dialog
                    "feedback_save" => match args.as_ref().and_then(|a| a.get("path")).and_then(|p| p.as_str()) {
                        None => ActionResult::BadArgs("path is required".into()),
                        Some(p) if crate::overlays::feedback::write(self, p.into(), cx) => ActionResult::ok(),
                        Some(_) => ActionResult::Rejected("no feedback picture".into()),
                    },
                    "screenshot" | "paste" | "focus" | "complete" | "spin" | "perf" | "fonts" => ActionResult::Rejected(format!("{action} is not in the GPUI build; use cobalt-uia for input")),
                    "password" => {
                        // the masked box hides its value from UI Automation, so agents answer here
                        let pw = args.as_ref().and_then(|a| a.get("password")).and_then(|v| v.as_str()).unwrap_or("").to_string();
                        if let cobalt_workbench::state::Dialog::Password { password, .. } = &mut self.wb.state.dialog {
                            *password = pw;
                            self.submit_password_value(window, cx);
                            ActionResult::ok()
                        } else {
                            ActionResult::Rejected("no password prompt is open".into())
                        }
                    }
                    _ => verbs::dispatch(&mut self.wb, &mut front, &action, args.as_ref()),
                };
                let out = match r {
                    ActionResult::Unhandled => Reply::Err("unknown_action", format!("unknown action {action:?}")),
                    r => Reply::from(r),
                };
                let _ = reply.send(out);
            }
        }
        self.add_toasts(std::mem::take(&mut front.toasts));
        for c in std::mem::take(&mut front.commands) {
            self.command(c, window, cx);
        }
        if front.settings.is_some() {
            cx.refresh_windows();
        }
        self.pump(window, cx);
        cx.notify();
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
