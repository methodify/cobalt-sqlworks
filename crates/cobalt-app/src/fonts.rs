//! Glyph coverage beyond Latin. egui's bundled fonts (Ubuntu, Hack, Noto Emoji) have no CJK,
//! Arabic, Hebrew, Indic, Thai, mathematical alphanumerics… so those drew as tofu boxes.
//! Three layers fix that, cheapest first:
//!
//! 1. **System fonts on demand.** The text-painting sites (grid cells, the editor, tree rows,
//!    messages, typed input) call [`note`] with what they draw; a byte scan spots the scripts,
//!    and the first time a script shows up its font pack is read from the OS font folder on a
//!    worker thread and appended to both egui families as a fallback (`Context::add_font`).
//! 2. **Downloaded packs.** A registry (`assets/fonts.json`, overridden by the copy at
//!    cobaltsql.org/fonts.json when it can be fetched) lists Noto packs the user can download
//!    from Settings › Fonts into the app data folder; installed packs load at startup ahead of
//!    any system font. When a script has no system font, the app suggests the pack that covers
//!    it (once per session, switchable off).
//! 3. **Chosen fonts.** Settings › Fonts lets the user put a downloaded or any local font file
//!    first in the UI family or the editor / grid family.
//!
//! Han (kanji / hanzi) is unified across Japanese, Simplified and Traditional Chinese, and the
//! fonts differ in glyph style: kana or halfwidth katakana in the text picks the Japanese
//! pack, bopomofo the Traditional pack, hangul Korean, otherwise the user's locale decides.

use egui::epaint::text::{FontData, FontInsert, FontPriority, InsertFontFamily};
use egui::{Context, FontDefinitions, FontFamily};
pub use cobalt_workbench::font_packs::*;
use parking_lot::Mutex;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};

// ---------------------------------------------------------------------------------------------
// The font definitions: bundled + chosen + installed + system fonts loaded so far
// ---------------------------------------------------------------------------------------------

/// A font loaded this session (kept so a rebuild of the definitions keeps it).
#[derive(Clone)]
struct Loaded {
    name: String,
    data: Arc<FontData>,
}

/// System fonts loaded on demand this session, in load order (which packs were asked for is
/// kept by `font_packs`).
static SYSTEM: OnceLock<Mutex<Vec<Loaded>>> = OnceLock::new();

fn system() -> &'static Mutex<Vec<Loaded>> {
    SYSTEM.get_or_init(|| Mutex::new(Vec::new()))
}

/// Build the full font set: egui's bundled fonts and the icon font, the chosen UI and editor
/// fonts first in their families, the installed packs, then the system fonts loaded so far.
pub fn definitions(settings: &cobalt_core::Settings, paths: &cobalt_store::AppPaths) -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
    let dir = fonts_dir(paths);
    let reg = registry();
    let loc = locale();
    // the chosen fonts go first
    for (choice, family) in [(&settings.fonts.ui_font, FontFamily::Proportional), (&settings.fonts.mono_font, FontFamily::Monospace)] {
        if choice.trim().is_empty() {
            continue;
        }
        let faces: Vec<(PathBuf, u32)> = match reg.entries.iter().find(|e| e.id == *choice) {
            Some(e) => e.installed_faces(&dir, &loc).into_iter().take(1).collect(),
            None => vec![(PathBuf::from(choice), 0)],
        };
        if let Some((path, index)) = faces.first() {
            match std::fs::read(path) {
                Ok(bytes) => {
                    let name = format!("chosen-{:?}-{}", family, path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                    fonts.font_data.insert(name.clone(), Arc::new({ let mut fd = FontData::from_owned(bytes); fd.index = *index; fd }));
                    fonts.families.entry(family.clone()).or_default().insert(0, name);
                }
                Err(e) => tracing::warn!(path = %path.display(), "the chosen font could not be read: {e}"),
            }
        }
    }
    // installed packs, as fallbacks for both families
    let mut installed_bits = 0u32;
    for e in reg.entries.iter().filter(|e| e.kind == "fallback" && e.is_installed(&dir)) {
        for (path, index) in e.installed_faces(&dir, &loc) {
            match std::fs::read(&path) {
                Ok(bytes) => {
                    let name = format!("pack-{}-{}-{index}", e.id, path.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default());
                    fonts.font_data.insert(name.clone(), Arc::new({ let mut fd = FontData::from_owned(bytes); fd.index = index; fd }));
                    for fam in [FontFamily::Proportional, FontFamily::Monospace] {
                        fonts.families.entry(fam).or_default().push(name.clone());
                    }
                }
                Err(err) => tracing::warn!(path = %path.display(), "installed font pack could not be read: {err}"),
            }
        }
        for p in e.pack_set() {
            installed_bits |= p.bit();
        }
    }
    // system fonts already loaded this session stay
    set_installed(installed_bits);
    for s in system().lock().iter() {
        fonts.font_data.insert(s.name.clone(), Arc::clone(&s.data));
        for fam in [FontFamily::Proportional, FontFamily::Monospace] {
            fonts.families.entry(fam).or_default().push(s.name.clone());
        }
    }
    fonts
}

/// Rebuild and apply the definitions (a chosen font changed, a pack was installed or removed).
pub fn reload(ctx: &Context, settings: &cobalt_core::Settings, paths: &cobalt_store::AppPaths) {
    ctx.set_fonts(definitions(settings, paths));
    ctx.request_repaint();
}

/// Note a text about to be drawn: the scripts it uses get their fonts (once).
pub fn note(ctx: &Context, text: &str) {
    note_bytes(ctx, text.as_bytes());
}

pub fn note_bytes(ctx: &Context, bytes: &[u8]) {
    for p in claim(bytes) {
        let ctx = ctx.clone();
        std::thread::Builder::new()
            .name(format!("font-{p:?}"))
            .spawn(move || load_pack(&ctx, p))
            .ok();
    }
}

/// Read the pack's system font and hand it to egui as the last fallback of both families.
fn load_pack(ctx: &Context, pack: Pack) {
    let Some((path, index)) = find(pack) else {
        tracing::warn!(?pack, "no system font found for this script");
        mark_missing(pack);
        ctx.request_repaint();
        return;
    };
    let bytes = match std::fs::read(&path) {
        Ok(b) => b,
        Err(e) => {
            tracing::warn!(?pack, path = %path.display(), "could not read the font: {e}");
            mark_missing(pack);
            return;
        }
    };
    tracing::info!(?pack, path = %path.display(), index, size = bytes.len(), "system font loaded for glyph fallback");
    let data = Arc::new({ let mut fd = FontData::from_owned(bytes); fd.index = index; fd });
    let name = format!("system-{pack:?}");
    system().lock().push(Loaded { name: name.clone(), data: Arc::clone(&data) });
    ctx.add_font(FontInsert {
        name,
        data: (*data).clone(),
        families: vec![InsertFontFamily { family: FontFamily::Proportional, priority: FontPriority::Lowest }, InsertFontFamily { family: FontFamily::Monospace, priority: FontPriority::Lowest }],
    });
    ctx.request_repaint();
}

/// For the agent: what is loaded from where.
#[cfg_attr(not(feature = "agent"), allow(dead_code))]
pub fn status_json(settings: &cobalt_core::Settings, paths: &cobalt_store::AppPaths) -> serde_json::Value {
    let dir = fonts_dir(paths);
    let reg = registry();
    let (requested, locale) = requested_ids();
    let system = system().lock();
    serde_json::json!({
        "dir": dir,
        "registry_remote": remote_fetched(),
        "entries": reg.entries.iter().map(|e| serde_json::json!({"id": e.id, "name": e.name, "kind": e.kind, "packs": e.packs, "size": e.total_size(), "installed": e.is_installed(&dir)})).collect::<Vec<_>>(),
        "system_loaded": system.iter().map(|s| s.name.clone()).collect::<Vec<_>>(),
        "requested": requested,
        "ui_font": settings.fonts.ui_font,
        "mono_font": settings.fonts.mono_font,
        "suggest_downloads": settings.fonts.suggest_downloads,
        "locale": locale,
    })
}

