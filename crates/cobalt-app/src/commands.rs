//! The egui keymap over the command table (`cobalt_workbench::commands`: every user-invocable
//! action, its palette label, category and default shortcut as text).
//!
//! ADS/SSMS muscle memory is preserved: F5 runs, Ctrl+L estimated plan, Ctrl+M actual plan,
//! Ctrl+Shift+C copy with headers, Ctrl+N new query, F1 / Ctrl+Shift+P palette.

use egui::{Key, KeyboardShortcut, Modifiers};
use std::collections::HashMap;

pub use cobalt_workbench::commands::{info, Command, CommandInfo, COMMANDS};

const CTRL: Modifiers = Modifiers::COMMAND;
const CTRL_ALT: Modifiers = Modifiers { alt: true, ctrl: false, shift: false, mac_cmd: false, command: true };
const NONE: Modifiers = Modifiers::NONE;

/// Active key bindings (defaults + user overrides).
pub struct Keymap {
    bindings: HashMap<Command, KeyboardShortcut>,
}

impl Default for Keymap {
    fn default() -> Self {
        let mut bindings = HashMap::new();
        for c in COMMANDS {
            if let Some(k) = default_shortcut(c) {
                bindings.insert(c.cmd, k);
            }
        }
        // F1 also opens the palette; Ctrl+E runs (SSMS habit); Ctrl+F5 runs current statement (ADS habit).
        Self { bindings }
    }
}

impl Keymap {
    /// Defaults plus the user's overrides (`settings.keybindings`: command id → "Ctrl+Shift+P",
    /// empty = unbound). Unparseable entries are ignored with a warning.
    pub fn from_settings(settings: &cobalt_core::Settings) -> Self {
        let mut km = Self::default();
        for (id, keys) in &settings.keybindings {
            let Some(c) = COMMANDS.iter().find(|c| c.id == id) else { continue };
            if keys.trim().is_empty() {
                km.bindings.remove(&c.cmd);
            } else if let Some(sc) = parse_shortcut(keys) {
                km.bindings.insert(c.cmd, sc);
            } else {
                tracing::warn!(command = id, keys, "keybinding ignored: cannot parse");
            }
        }
        km
    }
}

/// A command's default shortcut as an egui key.
pub fn default_shortcut(c: &CommandInfo) -> Option<KeyboardShortcut> {
    c.default_key.and_then(parse_shortcut)
}

/// "Ctrl+Shift+P", "Alt+F1", "F5", "Ctrl+," → a shortcut. Modifier names: Ctrl (or Cmd/Command),
/// Shift, Alt (or Option); the key uses egui's names (A, F5, Enter, ArrowUp, Slash, Comma…) or
/// the symbol itself for punctuation.
pub fn parse_shortcut(s: &str) -> Option<KeyboardShortcut> {
    let mut mods = Modifiers::NONE;
    let mut key: Option<Key> = None;
    let parts: Vec<&str> = s.split('+').map(str::trim).filter(|p| !p.is_empty()).collect();
    if parts.is_empty() {
        return None;
    }
    for (i, p) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        match p.to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "cmd" | "command" if !last => mods |= Modifiers::COMMAND,
            "shift" if !last => mods |= Modifiers::SHIFT,
            "alt" | "option" if !last => mods |= Modifiers::ALT,
            _ => {
                if !last {
                    return None;
                }
                key = Key::from_name(p).or_else(|| {
                    let name = match *p {
                        "," => "Comma",
                        "." => "Period",
                        "/" => "Slash",
                        "-" => "Minus",
                        "=" => "Equals",
                        "+" => "Plus",
                        ";" => "Semicolon",
                        "'" => "Quote",
                        "[" => "OpenBracket",
                        "]" => "CloseBracket",
                        "\\" => "Backslash",
                        "`" => "Backtick",
                        "0" => "Num0",
                        "1" => "Num1",
                        "2" => "Num2",
                        "3" => "Num3",
                        "4" => "Num4",
                        "5" => "Num5",
                        "6" => "Num6",
                        "7" => "Num7",
                        "8" => "Num8",
                        "9" => "Num9",
                        other => other,
                    };
                    Key::from_name(name).or_else(|| Key::from_name(&name.to_ascii_uppercase()))
                });
            }
        }
    }
    key.map(|k| KeyboardShortcut::new(mods, k))
}

/// The editable text form of a shortcut ("Ctrl+Shift+P").
pub fn shortcut_label(sc: KeyboardShortcut) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if sc.modifiers.command || sc.modifiers.ctrl {
        parts.push("Ctrl");
    }
    if sc.modifiers.shift {
        parts.push("Shift");
    }
    if sc.modifiers.alt {
        parts.push("Alt");
    }
    let key = sc.logical_key.name();
    parts.push(key);
    parts.join("+")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn shortcut_round_trip() {
        for s in ["Ctrl+Shift+P", "Alt+F1", "F5", "Ctrl+1", "Ctrl+Enter", "Shift+Alt+F", "Ctrl+/", "Ctrl+,"] {
            let sc = parse_shortcut(s).unwrap_or_else(|| panic!("parse {s}"));
            let back = shortcut_label(sc);
            assert_eq!(parse_shortcut(&back), Some(sc), "{s} › {back}");
        }
        assert!(parse_shortcut("").is_none());
        assert!(parse_shortcut("Ctrl+").is_none());
        assert!(parse_shortcut("Bogus+A").is_none());
    }

    #[test]
    fn default_keys_parse() {
        for c in COMMANDS {
            if let Some(k) = c.default_key {
                assert!(parse_shortcut(k).is_some(), "{}: {k}", c.id);
            }
        }
    }
}

impl Keymap {
    pub fn shortcut(&self, cmd: Command) -> Option<KeyboardShortcut> {
        self.bindings.get(&cmd).copied()
    }

    pub fn shortcut_text(&self, ctx: &egui::Context, cmd: Command) -> String {
        self.shortcut(cmd).map(|s| ctx.format_shortcut(&s)).unwrap_or_default()
    }

    /// Extra aliases that map to the same command as a primary binding.
    fn aliases() -> &'static [(KeyboardShortcut, Command)] {
        static ALIASES: &[(KeyboardShortcut, Command)] = &[
            (KeyboardShortcut::new(NONE, Key::F1), Command::Palette),
            (KeyboardShortcut::new(CTRL, Key::E), Command::RunQuery),
            (KeyboardShortcut::new(CTRL, Key::F5), Command::RunCurrentStatement),
            (KeyboardShortcut::new(CTRL, Key::P), Command::Palette),
            (KeyboardShortcut::new(CTRL, Key::Plus), Command::ZoomIn),
        ];
        ALIASES
    }

    /// Consume pressed shortcuts this frame. `editor_focused` suppresses bindings that would fight
    /// plain typing (none of ours do, but Ctrl+Space etc. are only meaningful there).
    /// [`consume`] with the editor's own keys left alone while a text editor has the keyboard:
    /// Ctrl+Alt+Up/Down add cursors, Alt+Up/Down duplicate lines, Ctrl+Shift+Alt+arrows grow a
    /// column selection. A command bound to one of them works from anywhere else (the grid, the
    /// tree) and from the palette.
    pub fn consume_scoped(&self, ctx: &egui::Context, editor_focused: bool) -> Vec<Command> {
        let mut out = Vec::new();
        ctx.input_mut(|i| {
            for (cmd, sc) in &self.bindings {
                if editor_focused && editor_keys().iter().any(|k| k.logical_key == sc.logical_key && k.modifiers.matches_exact(sc.modifiers)) {
                    continue;
                }
                if consume_exact(i, sc) {
                    out.push(*cmd);
                }
            }
            for (sc, cmd) in Self::aliases() {
                if consume_exact(i, sc) {
                    out.push(*cmd);
                }
            }
        });
        out
    }
}

/// Like `InputState::consume_shortcut`, but the modifiers must match exactly: egui's own version
/// accepts extra Shift/Alt, so Ctrl+Shift+L would fire the Ctrl+L binding and steal the editor's
/// multi-cursor keys.
/// Keys the query editor handles itself (multi-cursor, line moves, column selection).
pub fn editor_keys() -> [KeyboardShortcut; 10] {
    let cas = Modifiers { alt: true, ctrl: false, shift: true, mac_cmd: false, command: true };
    [
        KeyboardShortcut::new(CTRL_ALT, Key::ArrowUp),
        KeyboardShortcut::new(CTRL_ALT, Key::ArrowDown),
        KeyboardShortcut::new(Modifiers::ALT, Key::ArrowUp),
        KeyboardShortcut::new(Modifiers::ALT, Key::ArrowDown),
        KeyboardShortcut::new(cas, Key::ArrowUp),
        KeyboardShortcut::new(cas, Key::ArrowDown),
        KeyboardShortcut::new(cas, Key::ArrowLeft),
        KeyboardShortcut::new(cas, Key::ArrowRight),
        KeyboardShortcut::new(Modifiers::COMMAND, Key::D),
        KeyboardShortcut::new(Modifiers { alt: false, ctrl: false, shift: true, mac_cmd: false, command: true }, Key::L),
    ]
}

pub fn consume_exact(i: &mut egui::InputState, sc: &KeyboardShortcut) -> bool {
    let mut hit = false;
    i.events.retain(|e| match e {
        egui::Event::Key { key, pressed: true, modifiers, .. } if *key == sc.logical_key && modifiers.matches_exact(sc.modifiers) => {
            hit = true;
            false
        }
        _ => true,
    });
    // A shortcut without Ctrl (Alt+Shift+F, Alt+C) is also a keystroke the platform turns into
    // text ("F"), which would land in whatever editor has focus: the consumed shortcut takes its
    // text with it.
    if hit && !sc.modifiers.ctrl && !sc.modifiers.command {
        i.events.retain(|e| !matches!(e, egui::Event::Text(_)));
    }
    hit
}
