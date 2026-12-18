//! Key bindings over the shared command table (`cobalt_workbench::commands::COMMANDS`): each
//! command's default shortcut, the user's overrides from Settings, and the same aliases as the egui
//! app (F1 and Ctrl+P palette, Ctrl+E run, Ctrl+F5 current statement).
//!
//! Every binding raises one action, [`Cmd`], carrying the command; the window runs it through the
//! shared dispatcher. Bindings without a context apply everywhere, so a focused editor's own keys
//! (its "Input" context is deeper) win over them, as in the egui app.

use cobalt_workbench::commands::{Command, COMMANDS};
use gpui_kit::*;

/// Run a [`Command`].
#[derive(Action, Clone, PartialEq)]
#[action(namespace = cobalt, no_json)]
pub struct Cmd(pub Command);

/// "Ctrl+Shift+PageUp" (the table's text form) → "ctrl-shift-pageup" (GPUI's).
pub fn to_gpui(keys: &str) -> Option<String> {
    let parts: Vec<&str> = keys.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    let (last, mods) = parts.split_last()?;
    let mut out: Vec<String> = Vec::new();
    for m in mods {
        out.push(match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" => "ctrl".into(),
            "shift" => "shift".into(),
            "alt" | "option" => "alt".into(),
            _ => return None,
        });
    }
    let key = match *last {
        "ArrowUp" => "up".to_string(),
        "ArrowDown" => "down".into(),
        "ArrowLeft" => "left".into(),
        "ArrowRight" => "right".into(),
        "PageUp" => "pageup".into(),
        "PageDown" => "pagedown".into(),
        "Comma" => ",".into(),
        "Period" => ".".into(),
        "Slash" => "/".into(),
        "Backslash" => "\\".into(),
        "Minus" => "-".into(),
        "Equals" => "=".into(),
        "Plus" => "+".into(),
        "Semicolon" => ";".into(),
        "Space" => "space".into(),
        "Enter" => "enter".into(),
        "Escape" => "escape".into(),
        "Tab" => "tab".into(),
        "Delete" => "delete".into(),
        "Backspace" => "backspace".into(),
        k => k.to_ascii_lowercase(),
    };
    out.push(key);
    Some(out.join("-"))
}

/// Bind every command's shortcut (defaults, then `settings.keybindings` overrides) and the aliases.
pub fn bind(cx: &mut App, settings: &cobalt_core::Settings) {
    let mut bindings = Vec::new();
    for c in COMMANDS {
        let keys = match settings.keybindings.get(c.id) {
            Some(k) if k.trim().is_empty() => continue,
            Some(k) => Some(k.as_str()),
            None => c.default_key,
        };
        let Some(keys) = keys else { continue };
        match to_gpui(keys) {
            // bound once at start, so leaking the few strings is fine
            Some(k) => bindings.push(KeyBinding::new(Box::leak(k.into_boxed_str()), Cmd(c.cmd), None)),
            None => tracing::warn!(command = c.id, keys, "keybinding ignored: cannot parse"),
        }
    }
    for (k, cmd) in [("f1", Command::Palette), ("ctrl-e", Command::RunQuery), ("ctrl-f5", Command::RunCurrentStatement), ("ctrl-p", Command::Palette), ("ctrl-+", Command::ZoomIn)] {
        bindings.push(KeyBinding::new(k, Cmd(cmd), None));
    }
    cx.bind_keys(bindings);
}

/// A command's shortcut as shown in tooltips and the palette ("Ctrl+Shift+P").
pub fn shortcut_text(settings: &cobalt_core::Settings, cmd: Command) -> String {
    let Some(c) = COMMANDS.iter().find(|c| c.cmd == cmd) else { return String::new() };
    match settings.keybindings.get(c.id) {
        Some(k) => k.clone(),
        None => c.default_key.unwrap_or("").to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // `super::*` brings gpui's own `test` attribute in; this is the standard one
    #[::core::prelude::v1::test]
    fn every_default_key_converts() {
        for c in COMMANDS {
            if let Some(k) = c.default_key {
                assert!(to_gpui(k).is_some(), "{}: {k}", c.id);
            }
        }
        assert_eq!(to_gpui("Ctrl+Shift+PageUp").as_deref(), Some("ctrl-shift-pageup"));
        assert_eq!(to_gpui("Shift+Alt+F").as_deref(), Some("shift-alt-f"));
        assert_eq!(to_gpui("F5").as_deref(), Some("f5"));
    }
}
