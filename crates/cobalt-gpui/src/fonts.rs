//! Fonts beyond the OS's: the chosen UI and editor fonts (Settings › Fonts), the downloaded font
//! packs as fallbacks for every text, and the download suggestion when text has glyphs no font
//! draws (GPUI reports those; the workbench's font manager makes the suggestion).

use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use cobalt_workbench::font_packs as fp;
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::*;

use crate::app::CobaltView;

static MONO: std::sync::RwLock<Option<SharedString>> = std::sync::RwLock::new(None);

/// The editor font (the theme's mono family, as Settings › Fonts set it), for text drawn outside
/// the editor that lines up like code: messages, plans, cell values.
pub(crate) fn mono() -> SharedString {
    MONO.read().ok().and_then(|m| m.clone()).unwrap_or(SharedString::new_static("Cascadia Mono"))
}

/// Settings › Appearance › Grid font size, in pixels times 100 (13 px until settings load).
static GRID_PX: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1300);

/// The grid font size: result grids, dashboard tiles and notebook outputs draw cells at it.
pub(crate) fn grid_px() -> f32 {
    GRID_PX.load(std::sync::atomic::Ordering::Relaxed) as f32 / 100.0
}

#[derive(Default)]
pub(crate) struct State {
    /// Font files already handed to the text system, with the family each face is known by.
    loaded: HashMap<(PathBuf, u32), Option<SharedString>>,
    /// The families the downloaded packs add, in the order they are tried after the theme's font.
    pub(crate) fallbacks: Option<FontFallbacks>,
    /// What the fonts were last set for: the chosen UI and editor fonts and the theme mode (a
    /// theme change puts the theme's own fonts back).
    applied: Option<(String, String, bool)>,
    /// The theme's own fonts, for an empty choice.
    defaults: Option<(SharedString, SharedString)>,
    /// A font pack was installed or removed: load the packs again.
    pub(crate) reload: bool,
    missing: Option<Subscription>,
}

/// Ask GPUI for the text it cannot draw: each report goes to the font manager, which suggests the
/// pack that draws it.
pub(crate) fn watch_missing(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    v.fonts_ui.missing = Some(cx.on_missing_glyphs(|glyphs, _| {
        for g in glyphs {
            fp::note_undrawn(g.grapheme());
        }
    }));
}

/// Bring the text system and the theme's fonts in line with the settings and the installed packs.
pub(crate) fn follow(v: &mut CobaltView, cx: &mut Context<CobaltView>) {
    GRID_PX.store((v.wb.settings.appearance.grid_font_size.clamp(9.0, 28.0) * 100.0) as u32, std::sync::atomic::Ordering::Relaxed);
    let f = &v.wb.settings.fonts;
    let key = (f.ui_font.trim().to_string(), f.mono_font.trim().to_string(), cx.theme().is_dark());
    let first = v.fonts_ui.applied.is_none();
    if !first && !v.fonts_ui.reload && v.fonts_ui.applied.as_ref() == Some(&key) {
        return;
    }
    let packs_changed = first || v.fonts_ui.reload;
    v.fonts_ui.reload = false;
    let theme_changed = v.fonts_ui.applied.as_ref().map(|a| a.2) != Some(key.2);
    if v.fonts_ui.defaults.is_none() || theme_changed {
        // the theme's fonts as it set them (Theme::change puts them back)
        let t = cx.theme();
        v.fonts_ui.defaults = Some((t.font_family.clone(), t.mono_font_family.clone()));
    }
    let dir = fp::fonts_dir(&v.wb.paths);
    let reg = fp::registry();
    let locale = fp::locale();
    if packs_changed {
        let mut families: Vec<String> = Vec::new();
        for e in reg.entries.iter().filter(|e| e.kind == "fallback" && e.is_installed(&dir)) {
            for (path, index) in e.installed_faces(&dir, &locale) {
                if let Some(fam) = load(&mut v.fonts_ui.loaded, &path, index, cx) {
                    if !families.iter().any(|f| f.as_str() == fam.as_ref()) {
                        families.push(fam.to_string());
                    }
                }
            }
        }
        fp::set_installed(fp::installed_bits(&dir));
        v.fonts_ui.fallbacks = (!families.is_empty()).then(|| FontFallbacks::from_fonts(families));
    }
    let (ui_default, mono_default) = v.fonts_ui.defaults.clone().unwrap_or_default();
    let mut chosen = |choice: &str, default: SharedString| -> SharedString {
        if choice.is_empty() {
            return default;
        }
        // a downloaded entry's first face, a font file, or (anything else) a family name
        let face = match reg.entries.iter().find(|e| e.id == choice) {
            Some(e) => e.installed_faces(&dir, &locale).into_iter().next(),
            None if Path::new(choice).is_file() => Some((PathBuf::from(choice), 0)),
            None => return SharedString::from(choice.to_string()),
        };
        face.and_then(|(path, index)| load(&mut v.fonts_ui.loaded, &path, index, cx)).unwrap_or(default)
    };
    let ui = chosen(&key.0, ui_default);
    let mono = chosen(&key.1, mono_default);
    if let Ok(mut m) = MONO.write() {
        *m = Some(mono.clone());
    }
    if cx.theme().font_family != ui || cx.theme().mono_font_family != mono {
        Theme::update(cx, |t| {
            t.font_family = ui;
            t.mono_font_family = mono;
        });
    }
    v.fonts_ui.applied = Some(key);
}

/// Hand a font file to the text system (once) and return the family its face `index` is known by.
fn load(loaded: &mut HashMap<(PathBuf, u32), Option<SharedString>>, path: &Path, index: u32, cx: &mut App) -> Option<SharedString> {
    if let Some(fam) = loaded.get(&(path.to_path_buf(), index)) {
        return fam.clone();
    }
    let already = loaded.keys().any(|(p, _)| p == path);
    let fam = match std::fs::read(path) {
        Ok(bytes) => {
            let fam = family(&bytes, index);
            if !already {
                if let Err(e) = cx.text_system().add_fonts(vec![Cow::Owned(bytes)]) {
                    tracing::warn!(path = %path.display(), "the font could not be loaded: {e}");
                }
            }
            fam
        }
        Err(e) => {
            tracing::warn!(path = %path.display(), "the font could not be read: {e}");
            None
        }
    };
    tracing::info!(path = %path.display(), index, family = ?fam, "font loaded");
    loaded.insert((path.to_path_buf(), index), fam.clone());
    fam
}

/// The family name of face `index` in a font file: the typographic family when it has one.
fn family(bytes: &[u8], index: u32) -> Option<SharedString> {
    let face = ttf_parser::Face::parse(bytes, index).ok()?;
    let names = face.names();
    let pick = |id: u16| names.into_iter().filter(|n| n.name_id == id && n.is_unicode()).find_map(|n| n.to_string());
    pick(ttf_parser::name_id::TYPOGRAPHIC_FAMILY).or_else(|| pick(ttf_parser::name_id::FAMILY)).map(SharedString::from)
}

#[cfg(test)]
mod tests {
    #[::core::prelude::v1::test]
    fn a_font_file_names_its_family() {
        let bytes = include_bytes!("../../../vendor/egui-phosphor/res/Phosphor-Bold.ttf");
        assert_eq!(super::family(bytes, 0).as_deref(), Some("Phosphor-Bold"));
        assert_eq!(super::family(b"not a font", 0), None);
    }
}
