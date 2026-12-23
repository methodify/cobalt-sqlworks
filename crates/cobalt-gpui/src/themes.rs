//! The themes in Settings › Appearance. Cobalt Light and Cobalt Dark are the component library's
//! own; each other theme is a [`Look`]: a few colours that every part of the window is made from.
//!
//! The parts that need colours the library has no name for (the plan's cost scale, a chart's
//! series, the statement band) ask here, by the theme that is on.

use cobalt_core::ThemeChoice;
use gpui_kit::component::{ActiveTheme as _, Theme, ThemeConfig, ThemeMode, ThemeRegistry};
use gpui_kit::*;
use std::rc::Rc;

/// A theme's colours, as 0xRRGGBB.
pub struct Look {
    pub choice: ThemeChoice,
    dark: bool,
    /// Text and what it sits on stay at 7:1 or more, and edges are drawn in a strong colour.
    high_contrast: bool,
    /// The editor and the grid.
    bg: u32,
    /// The sidebar, the bars, and the grid's header.
    panel: u32,
    /// Buttons, and what the pointer is over.
    raised: u32,
    border: u32,
    text: u32,
    muted: u32,
    /// The main button, links, focus, and the selection.
    accent: u32,
    comment: u32,
    red: u32,
    orange: u32,
    yellow: u32,
    green: u32,
    cyan: u32,
    blue: u32,
    magenta: u32,
}

const LOOKS: [Look; 8] = [
    Look { choice: ThemeChoice::HighContrastDark, dark: true, high_contrast: true, bg: 0x000000, panel: 0x000000, raised: 0x242424, border: 0x6FC3DF, text: 0xFFFFFF, muted: 0xE0E0E0, accent: 0x6FC3DF, comment: 0x8CC47A, red: 0xFF8F8F, orange: 0xFFAF5F, yellow: 0xFFE04D, green: 0x5CE65C, cyan: 0x4FE0E0, blue: 0x85BEFF, magenta: 0xE6A6FF },
    Look { choice: ThemeChoice::HighContrastLight, dark: false, high_contrast: true, bg: 0xFFFFFF, panel: 0xFFFFFF, raised: 0xEBEBEB, border: 0x0F4A85, text: 0x000000, muted: 0x333333, accent: 0x0F4A85, comment: 0x3F4F3F, red: 0x960018, orange: 0x7A3300, yellow: 0x5C4300, green: 0x00520A, cyan: 0x004B57, blue: 0x0B3F8A, magenta: 0x661A8F },
    // Ethan Schoonover's Solarized, with the faintest tones made stronger
    Look { choice: ThemeChoice::SolarizedDark, dark: true, high_contrast: false, bg: 0x002B36, panel: 0x073642, raised: 0x0E4654, border: 0x2A5F6B, text: 0xA9B5B5, muted: 0x93A1A1, accent: 0x3E9FE0, comment: 0x758B92, red: 0xEC5F5C, orange: 0xE0703F, yellow: 0xC99A10, green: 0x98AD0F, cyan: 0x35B0A6, blue: 0x3E9FE0, magenta: 0xE0609E },
    Look { choice: ThemeChoice::SolarizedLight, dark: false, high_contrast: false, bg: 0xFDF6E3, panel: 0xEEE8D5, raised: 0xE4DDC8, border: 0xCFC7B0, text: 0x43565C, muted: 0x576B72, accent: 0x1A6FAD, comment: 0x74868A, red: 0xC42A27, orange: 0xB54312, yellow: 0x8A6900, green: 0x667500, cyan: 0x1F7F78, blue: 0x1A6FAD, magenta: 0xBB2A70 },
    // Arctic Ice Studio's Nord
    Look { choice: ThemeChoice::Nord, dark: true, high_contrast: false, bg: 0x2E3440, panel: 0x292E39, raised: 0x3B4252, border: 0x4C566A, text: 0xE0E5EE, muted: 0xB4BDCD, accent: 0x88C0D0, comment: 0x8A96AD, red: 0xDB7F88, orange: 0xDB957F, yellow: 0xEBCB8B, green: 0xA3BE8C, cyan: 0x88C0D0, blue: 0x8FB0D3, magenta: 0xC09ABA },
    Look { choice: ThemeChoice::Dracula, dark: true, high_contrast: false, bg: 0x282A36, panel: 0x21222C, raised: 0x3A3D4E, border: 0x55586F, text: 0xF8F8F2, muted: 0xBDC0D6, accent: 0xBD93F9, comment: 0x8492C6, red: 0xFF6E6E, orange: 0xFFB86C, yellow: 0xF1FA8C, green: 0x50FA7B, cyan: 0x8BE9FD, blue: 0x8FAEFF, magenta: 0xFF79C6 },
    // Pavel Pertsev's Gruvbox
    Look { choice: ThemeChoice::Gruvbox, dark: true, high_contrast: false, bg: 0x282828, panel: 0x1D2021, raised: 0x3C3836, border: 0x5A524C, text: 0xEBDBB2, muted: 0xBDAE93, accent: 0xFABD2F, comment: 0x9C8D7D, red: 0xFB6A57, orange: 0xFE8E33, yellow: 0xFABD2F, green: 0xB8BB26, cyan: 0x8EC07C, blue: 0x8FB3A6, magenta: 0xD98FA3 },
    // Catppuccin's Latte
    Look { choice: ThemeChoice::Latte, dark: false, high_contrast: false, bg: 0xEFF1F5, panel: 0xE6E9EF, raised: 0xDADEE7, border: 0xBCC0CC, text: 0x3F4259, muted: 0x5C5F75, accent: 0x1E5BE0, comment: 0x74778B, red: 0xC40E35, orange: 0xB84A00, yellow: 0x8F5A00, green: 0x2B7A1B, cyan: 0x127A80, blue: 0x1E5BE0, magenta: 0x8030E0 },
];

type Rgb3 = [f32; 3];

fn parts(c: u32) -> Rgb3 {
    [(c >> 16) & 255, (c >> 8) & 255, c & 255].map(|v| v as f32 / 255.0)
}

fn mix(a: u32, b: u32, t: f32) -> u32 {
    let (a, b) = (parts(a), parts(b));
    (0..3).fold(0, |out, i| out << 8 | ((a[i] + (b[i] - a[i]) * t) * 255.0).round() as u32)
}

/// How far apart two colours are to the eye: 1 (the same) to 21 (black and white), as WCAG has it.
fn contrast(a: u32, b: u32) -> f32 {
    let light = |c: u32| {
        let [r, g, b] = parts(c).map(|v| if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// Black or white, whichever reads better on `c`.
fn text_on(c: u32) -> u32 {
    if contrast(c, 0x000000) >= contrast(c, 0xFFFFFF) { 0x000000 } else { 0xFFFFFF }
}

fn number(c: Hsla) -> u32 {
    let c = Rgba::from(c);
    [c.r, c.g, c.b].into_iter().fold(0, |out, v| out << 8 | (v.clamp(0.0, 1.0) * 255.0).round() as u32)
}

/// [`text_on`] for a theme's own colour.
pub fn readable_on(c: Hsla) -> Hsla {
    rgb(text_on(number(c))).into()
}

impl Look {
    fn of(choice: ThemeChoice) -> Option<&'static Look> {
        LOOKS.iter().find(|l| l.choice == choice)
    }

    /// The look that is on; `None` for Cobalt Light and Cobalt Dark.
    fn on(theme: &Theme) -> Option<&'static Look> {
        LOOKS.iter().find(|l| l.choice.label() == theme.theme_name().as_ref())
    }

    fn heat(&self) -> [u32; 3] {
        let (mid, high) = if self.dark { (0.35, 0.42) } else { (0.30, 0.34) };
        [if self.high_contrast { mix(self.bg, self.text, 0.08) } else { self.raised }, mix(self.bg, self.yellow, mid), mix(self.bg, self.red, high)]
    }

    fn fill(&self) -> f32 {
        if self.dark { 0.32 } else { 0.4 }
    }

    /// The library's theme file for this look.
    fn config(&self) -> ThemeConfig {
        serde_json::from_value(self.json()).expect("a look makes a theme")
    }

    fn json(&self) -> serde_json::Value {
        let hex = |c: u32| format!("#{c:06x}");
        let faint = |c: u32, a: f32| format!("#{c:06x}{:02x}", (a * 255.0).round() as u32);
        let hover = mix(self.panel, self.raised, 0.7);
        let pressed = mix(self.raised, self.text, 0.12);
        // an active tab and row stand out from bars of the same colour
        let active_tab = if self.high_contrast { self.raised } else { self.bg };
        let selection = faint(self.accent, if self.high_contrast { 0.4 } else { 0.3 });
        let row = faint(self.accent, if self.high_contrast { 0.35 } else { 0.2 });
        let mut c = serde_json::Map::new();
        let mut set = |keys: &[&str], v: String| {
            for k in keys {
                c.insert(k.to_string(), v.clone().into());
            }
        };
        set(&["background", "accordion.background", "list.background", "table.background", "group_box.background"], hex(self.bg));
        set(&["popover.background"], hex(if self.dark && !self.high_contrast { mix(self.bg, self.raised, 0.4) } else { self.bg }));
        set(&["sidebar.background", "title_bar.background", "status_bar.background", "tab_bar.background", "tab_bar.segmented.background", "list.head.background", "table.head.background", "table.foot.background"], hex(self.panel));
        set(&["muted.background", "secondary.background", "accent.background", "sidebar.accent.background", "skeleton.background", "description_list.label.background"], hex(self.raised));
        set(&["secondary.hover.background"], hex(mix(self.raised, self.text, 0.06)));
        set(&["secondary.active.background"], hex(pressed));
        set(&["list.hover.background", "table.hover.background"], hex(hover));
        set(&["list.even.background", "table.even.background"], hex(mix(self.bg, self.panel, 0.5)));
        set(&["foreground", "accent.foreground", "secondary.foreground", "popover.foreground", "sidebar.foreground", "sidebar.accent.foreground", "group_box.foreground", "description_list.label.foreground", "tab.active.foreground", "caret"], hex(self.text));
        set(&["muted.foreground", "tab.foreground", "table.head.foreground", "table.foot.foreground"], hex(self.muted));
        set(&["border", "sidebar.border", "title_bar.border", "status_bar.border", "window.border"], hex(self.border));
        set(&["input.border"], hex(if self.high_contrast { self.border } else { mix(self.border, self.text, 0.15) }));
        set(&["table.row.border"], if self.high_contrast { faint(self.border, 0.5) } else { faint(self.border, 0.7) });
        set(&["primary.background", "link", "ring", "drag.border", "list.active.border", "table.active.border", "list.highlight.foreground", "progress.bar.background", "slider.background", "sidebar.primary.background"], hex(self.accent));
        set(&["primary.hover.background", "link.hover"], hex(mix(self.accent, self.text, 0.12)));
        set(&["primary.active.background", "link.active"], hex(mix(self.accent, self.text, 0.22)));
        set(&["primary.foreground", "sidebar.primary.foreground"], hex(text_on(self.accent)));
        set(&["selection.background"], selection);
        set(&["list.active.background", "table.active.background", "drop_target.background"], row);
        set(&["slider.thumb.background"], hex(self.text));
        set(&["switch.background"], hex(mix(self.bg, self.text, 0.35)));
        set(&["tab.background", "scrollbar.background"], faint(self.panel, 0.0));
        set(&["tab.active.background"], hex(active_tab));
        set(&["scrollbar.thumb.background"], faint(mix(self.bg, self.text, 0.45), 0.9));
        set(&["scrollbar.thumb.hover.background"], hex(mix(self.bg, self.text, 0.6)));
        set(&["overlay"], if self.dark { "#00000066".into() } else { "#0000001f".into() });
        for (name, color) in [("danger", self.red), ("warning", self.yellow), ("success", self.green), ("info", self.cyan)] {
            set(&[&format!("{name}.background")], hex(color));
            set(&[&format!("{name}.foreground")], hex(text_on(color)));
        }
        for (name, color) in [("red", self.red), ("green", self.green), ("blue", self.blue), ("yellow", self.yellow), ("magenta", self.magenta), ("cyan", self.cyan)] {
            set(&[&format!("base.{name}")], hex(color));
            set(&[&format!("base.{name}.light")], hex(mix(color, self.bg, 0.25)));
        }
        for (i, color) in self.series().into_iter().take(5).enumerate() {
            set(&[&format!("chart.{}", i + 1)], hex(color));
        }
        set(&["chart.bullish"], hex(self.green));
        set(&["chart.bearish"], hex(self.red));
        set(&["chart.grid"], faint(self.border, 0.6));

        let mut syntax = serde_json::Map::new();
        for (kinds, color) in [
            (&["keyword", "tag", "constructor", "variable.special"][..], self.blue),
            (&["string", "string.escape", "string.regex", "string.special", "string.special.symbol", "text.literal", "text.code.span"], self.green),
            (&["number", "boolean", "constant"], self.orange),
            (&["comment", "comment.doc"], self.comment),
            (&["function", "link_text", "link_uri"], self.cyan),
            (&["type", "attribute", "title"], self.magenta),
            (&["property", "variable", "embedded"], self.text),
        ] {
            for k in kinds {
                syntax.insert(k.to_string(), serde_json::json!({"color": hex(color)}));
            }
        }
        syntax.insert("emphasis".into(), serde_json::json!({"font_style": "italic"}));
        syntax.insert("emphasis.strong".into(), serde_json::json!({"font_weight": 700}));
        let mut highlight = serde_json::json!({
            "editor.foreground": hex(self.text),
            "editor.background": hex(self.bg),
            "editor.active_line.background": hex(mix(self.bg, self.text, 0.06)),
            "editor.line_number": hex(if self.high_contrast { self.muted } else { self.comment }),
            "editor.active_line_number": hex(self.text),
            "editor.invisible": faint(self.muted, 0.4),
            "conflict": hex(self.orange),
            "hidden": hex(self.comment),
            "predictive": hex(self.comment),
            "syntax": syntax,
        });
        for (name, color) in [("created", self.green), ("success", self.green), ("deleted", self.red), ("error", self.red), ("modified", self.yellow), ("warning", self.yellow), ("hint", self.magenta), ("info", self.cyan)] {
            highlight[name] = hex(color).into();
            highlight[format!("{name}.background")] = hex(mix(self.bg, color, 0.2)).into();
            highlight[format!("{name}.border")] = hex(color).into();
        }
        serde_json::json!({"name": self.choice.label(), "mode": if self.dark { "dark" } else { "light" }, "colors": c, "highlight": highlight})
    }

    fn series(&self) -> [u32; 8] {
        [self.blue, self.orange, self.green, self.red, self.cyan, self.yellow, self.magenta, self.muted]
    }
}

/// Turn on the theme `choice` asks for (`system_dark`: what Windows, macOS, or the desktop uses).
/// Returns whether it was another one.
pub fn apply(choice: ThemeChoice, system_dark: bool, window: &mut Window, cx: &mut App) -> bool {
    let dark = choice.dark().unwrap_or(system_dark);
    let config = match Look::of(choice) {
        Some(l) if cx.theme().theme_name().as_ref() == l.choice.label() && cx.theme().is_dark() == dark => return false,
        Some(l) => Rc::new(l.config()),
        None => {
            let registry = ThemeRegistry::global(cx);
            let config = if dark { registry.default_dark_theme() } else { registry.default_light_theme() }.clone();
            if *cx.theme().theme_name() == config.name && cx.theme().is_dark() == dark {
                return false;
            }
            config
        }
    };
    let theme = Theme::global_mut(cx);
    if dark {
        theme.dark_theme = config;
    } else {
        theme.light_theme = config;
    }
    Theme::change(if dark { ThemeMode::Dark } else { ThemeMode::Light }, Some(window), cx);
    true
}

/// The low, middle, and high colour of the plan's scale.
pub fn heat(theme: &Theme) -> [u32; 3] {
    match Look::on(theme) {
        Some(l) => l.heat(),
        None if theme.is_dark() => [0x222934, 0x6B551C, 0x8A2F2B],
        None => [0xE9EEF5, 0xFFD78A, 0xF27A6B],
    }
}

/// The eight colours a chart's series take in turn.
pub fn series(theme: &Theme) -> [u32; 8] {
    Look::on(theme).map_or([0x4C78A8, 0xF58518, 0x54A24B, 0xE45756, 0x72B7B2, 0xEECA3B, 0xB279A2, 0xFF9DA6], Look::series)
}

/// What an operator does, as the colour of its icon.
pub fn category(c: cobalt_plan::IconCategory, theme: &Theme) -> Hsla {
    use cobalt_plan::IconCategory::*;
    if let Some(l) = Look::on(theme) {
        return rgb(match c {
            Scan => l.orange,
            Seek => l.green,
            Join => l.blue,
            Aggregate => l.magenta,
            Sort => l.yellow,
            Dml => l.red,
            Parallel => l.cyan,
            Spool | Other | Scalar => l.muted,
        })
        .into();
    }
    let (light, night) = match c {
        Scan => (0xD15B3E, 0xE87A5C),
        Seek => (0x2E8B57, 0x4CC37A),
        Join => (0x1F6FEB, 0x6FA8FF),
        Aggregate => (0x8A4FD3, 0xC98BF0),
        Sort => (0xD29A22, 0xE8B34B),
        Dml => (0xC92A2A, 0xF06A6A),
        Parallel => (0x169CA8, 0x4EC9B0),
        Spool | Other => (0x6B7280, 0x9AA3B2),
        Scalar => (0x5C6674, 0xA0A8B4),
    };
    rgb(if theme.is_dark() { night } else { light }).into()
}

/// The band behind the statement at the cursor.
pub fn band(theme: &Theme) -> Hsla {
    rgb(match Look::on(theme) {
        Some(l) => mix(l.bg, l.accent, if l.high_contrast { 0.22 } else { 0.10 }),
        None if theme.is_dark() => 0x171C25,
        None => 0xF2F6FD,
    })
    .into()
}

/// The current line's shade, clear enough for the band to show through.
pub fn current_line(theme: &Theme) -> Hsla {
    let strong = Look::on(theme).is_some_and(|l| l.high_contrast);
    if theme.is_dark() { white().opacity(if strong { 0.14 } else { 0.055 }) } else { black().opacity(if strong { 0.10 } else { 0.04 }) }
}

/// How strong a conditional format's fill is, so the cell's text still reads.
pub fn cell_fill(theme: &Theme) -> f32 {
    match Look::on(theme) {
        Some(l) => l.fill(),
        None if theme.is_dark() => 0.59,
        None => 0.78,
    }
}

/// A conditional format's text colour. A high contrast theme moves it towards its own text until
/// it reads.
pub fn cell_text(c: Hsla, theme: &Theme) -> Hsla {
    let Some(l) = Look::on(theme).filter(|l| l.high_contrast) else { return c };
    let c = number(c);
    let t = (0..=10).map(|i| i as f32 / 10.0).find(|t| contrast(mix(c, l.text, *t), l.bg) >= 7.0).unwrap_or(1.0);
    rgb(mix(c, l.text, t)).into()
}

/// The theme's name and some of its colours, for the agent channel.
#[cfg(feature = "agent")]
pub fn describe(theme: &Theme) -> serde_json::Value {
    let hex = |c: u32| format!("#{c:06x}");
    let editor = theme.highlight_theme.style.editor_background.unwrap_or(theme.background);
    serde_json::json!({
        "name": theme.theme_name().as_ref(),
        "grid": hex(number(theme.table)),
        "editor": hex(number(editor)),
        "band": hex(number(band(theme))),
        "plan": hex(heat(theme)[2]),
        "chart": hex(series(theme)[0]),
        "font": theme.font_family.as_ref(),
        "mono": theme.mono_font_family.as_ref(),
        "size": f32::from(theme.font_size),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use cobalt_core::condfmt::Rgb;

    /// `c` at strength `a` over `bg`.
    fn over(c: u32, a: f32, bg: u32) -> u32 {
        mix(bg, c, a)
    }

    #[::core::prelude::v1::test]
    fn contrast_is_measured_as_wcag_does() {
        assert!((contrast(0x000000, 0xFFFFFF) - 21.0).abs() < 0.01);
        assert!((contrast(0x767676, 0xFFFFFF) - 4.54).abs() < 0.01);
    }

    #[::core::prelude::v1::test]
    fn every_theme_reads() {
        let mut bad = Vec::new();
        for l in &LOOKS {
            // text, and what only has to be told apart (icons, comments, a chart's series)
            let (text, mark) = if l.high_contrast { (7.0, 7.0) } else { (4.5, 3.0) };
            let mut need = |what: &str, fg: u32, bg: u32, least: f32| {
                let got = contrast(fg, bg);
                if got < least {
                    bad.push(format!("{}: {what} #{fg:06x} on #{bg:06x} is {got:.2}, not {least}", l.choice.label()));
                }
            };
            for (place, bg) in [("bg", l.bg), ("panel", l.panel), ("raised", l.raised)] {
                need(&format!("text on {place}"), l.text, bg, text);
                need(&format!("muted on {place}"), l.muted, bg, if place == "raised" && !l.high_contrast { 3.0 } else { text.min(if l.high_contrast { 7.0 } else { 4.0 }) });
            }
            for (name, c) in [("red", l.red), ("orange", l.orange), ("yellow", l.yellow), ("green", l.green), ("cyan", l.cyan), ("blue", l.blue), ("magenta", l.magenta), ("comment", l.comment), ("accent", l.accent)] {
                need(name, c, l.bg, mark);
                need(&format!("{name} in the statement band"), c, mix(l.bg, l.accent, if l.high_contrast { 0.22 } else { 0.10 }), if l.high_contrast { 4.5 } else { 2.5 });
            }
            need("the main button", text_on(l.accent), l.accent, 4.5);
            for alpha in [0.2, if l.high_contrast { 0.4 } else { 0.3 }] {
                need("selected text", l.text, over(l.accent, alpha, l.bg), if l.high_contrast { 7.0 } else { 3.0 });
            }
            let [low, mid, high] = l.heat();
            for i in 0..=10 {
                let t = i as f32 / 10.0;
                let c = if t < 0.5 { mix(low, mid, t * 2.0) } else { mix(mid, high, (t - 0.5) * 2.0) };
                need(&format!("an operator at {t}"), l.text, c, if l.high_contrast { 7.0 } else { 3.0 });
            }
            for c in [Rgb::RED, Rgb::YELLOW, Rgb::GREEN, Rgb::BLUE, Rgb::ORANGE] {
                let c = (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32;
                need("a formatted cell", l.text, over(c, l.fill(), l.bg), if l.high_contrast { 7.0 } else { 3.0 });
            }
            need("an edge", l.border, l.bg, if l.high_contrast { 4.5 } else { 1.3 });
        }
        assert!(bad.is_empty(), "{}", bad.join("\n"));
    }

    /// Every theme's editor, grid, plan, and chart colours in one picture, to look at: set
    /// `COBALT_THEMES_PNG` to a file name.
    #[::core::prelude::v1::test]
    fn a_picture_of_every_theme() {
        let Ok(path) = std::env::var("COBALT_THEMES_PNG") else { return };
        let mut s = String::new();
        let rect = |s: &mut String, x: i32, y: i32, w: i32, h: i32, c: u32, line: u32| s.push_str(&format!("<rect x='{x}' y='{y}' width='{w}' height='{h}' fill='#{c:06x}' stroke='#{line:06x}'/>"));
        let text = |s: &mut String, x: i32, y: i32, c: u32, t: &str| s.push_str(&format!("<text x='{x}' y='{y}' fill='#{c:06x}' font-family='Consolas' font-size='13' xml:space='preserve'>{t}</text>"));
        for (i, l) in LOOKS.iter().enumerate() {
            let (x, y) = ((i as i32 % 2) * 600, (i as i32 / 2) * 270);
            rect(&mut s, x, y, 600, 270, l.bg, l.border);
            rect(&mut s, x, y, 600, 28, l.panel, l.border);
            text(&mut s, x + 10, y + 19, l.text, l.choice.label());
            text(&mut s, x + 200, y + 19, l.muted, "muted text");
            rect(&mut s, x + 500, y + 4, 80, 20, l.accent, l.accent);
            text(&mut s, x + 522, y + 19, text_on(l.accent), "Run");
            let band = mix(l.bg, l.accent, if l.high_contrast { 0.22 } else { 0.10 });
            rect(&mut s, x + 1, y + 34, 598, 40, band, band);
            for (dx, c, t) in [(10, l.blue, "select"), (66, l.text, "id,"), (98, l.cyan, "count"), (133, l.text, "(*)"), (166, l.blue, "from"), (206, l.text, "dbo.orders"), (290, l.comment, "-- a comment")] {
                text(&mut s, x + dx, y + 50, c, t);
            }
            for (dx, c, t) in [(10, l.blue, "where"), (58, l.text, "name ="), (112, l.green, "'Oslo'"), (166, l.blue, "and"), (198, l.text, "n &gt;"), (230, l.orange, "42"), (256, l.magenta, "decimal")] {
                text(&mut s, x + dx, y + 67, c, t);
            }
            rect(&mut s, x + 10, y + 84, 280, 20, l.panel, l.border);
            text(&mut s, x + 16, y + 99, l.muted, "id        name       total");
            for (r, fill) in [(0, l.bg), (1, over(l.accent, 0.2, l.bg)), (2, over(0xE05252, l.fill(), l.bg)), (3, over(0x4CAF50, l.fill(), l.bg))] {
                rect(&mut s, x + 10, y + 104 + r * 20, 280, 20, fill, over(l.border, 0.6, l.bg));
                text(&mut s, x + 16, y + 119 + r * 20, l.text, "7         Oslo       1,204");
            }
            let [low, mid, high] = l.heat();
            for (k, c) in [low, mix(low, mid, 0.5), mid, mix(mid, high, 0.5), high].into_iter().enumerate() {
                rect(&mut s, x + 10 + k as i32 * 115, y + 196, 105, 26, c, l.border);
                text(&mut s, x + 18 + k as i32 * 115, y + 213, l.text, "Hash Match");
            }
            for (k, c) in l.series().into_iter().enumerate() {
                let h = 95 - k as i32 * 9;
                rect(&mut s, x + 320 + k as i32 * 32, y + 186 - h, 24, h, c, c);
            }
            for (k, (c, t)) in [(l.red, "Error"), (l.yellow, "Warning"), (l.green, "Success"), (l.cyan, "Info")].into_iter().enumerate() {
                rect(&mut s, x + 10 + k as i32 * 90, y + 234, 80, 22, c, c);
                text(&mut s, x + 18 + k as i32 * 90, y + 250, text_on(c), t);
            }
        }
        let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='1200' height='1080'>{s}</svg>");
        std::fs::write(path, crate::grid::results::chart::render_png(&svg, 1.0).unwrap().0).unwrap();
    }

    #[::core::prelude::v1::test]
    fn every_choice_is_a_theme() {
        for c in ThemeChoice::ALL {
            match Look::of(c) {
                Some(l) => {
                    assert_eq!(Some(l.dark), c.dark());
                    let config = l.config();
                    assert_eq!((config.name.as_ref(), config.mode.is_dark()), (c.label(), l.dark));
                    // a colour under a name the library doesn't know would be dropped without a word
                    let read = serde_json::to_value(&config.colors).unwrap();
                    let lost: Vec<_> = read.as_object().unwrap().iter().filter(|(_, v)| v.is_null()).map(|(k, _)| k.as_str()).filter(|k| !k.starts_with("button.") && !k.contains("hover") && !k.contains("active") && !["group_box.title.foreground", "switch.thumb.background"].contains(k)).collect();
                    assert!(lost.is_empty(), "{}: no colour for {lost:?}", c.label());
                    let unknown: Vec<_> = l.json()["colors"].as_object().unwrap().keys().filter(|k| read[k.as_str()].is_null()).cloned().collect();
                    assert!(unknown.is_empty(), "{}: the library has no {unknown:?}", c.label());
                }
                None => assert!(matches!(c, ThemeChoice::System | ThemeChoice::Light | ThemeChoice::Dark), "{c:?}"),
            }
        }
    }
}
