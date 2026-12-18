//! Font packs: the scripts a downloadable font covers, and the downloads in flight (the fonts
//! themselves are installed by each front end).

use parking_lot::Mutex;
use std::collections::HashMap;
use std::sync::Arc;

/// A set of scripts one font covers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize)]
pub enum Pack {
    Japanese,
    ChineseSimplified,
    ChineseTraditional,
    Korean,
    /// Arabic, Hebrew, Syriac, Thaana, Armenian, Georgian… (Segoe UI on Windows).
    MiddleEast,
    /// Devanagari … Sinhala.
    Indic,
    /// Thai, Lao, Khmer.
    Thai,
    Ethiopic,
    Myanmar,
    Tibetan,
    Mongolian,
    /// Cherokee, Canadian syllabics.
    Cherokee,
    /// Arrows, math, mathematical alphanumerics, dingbats, box drawing, emoji beyond Noto Emoji.
    Symbols,
}

pub const ALL: [Pack; 13] = [Pack::Japanese, Pack::ChineseSimplified, Pack::ChineseTraditional, Pack::Korean, Pack::MiddleEast, Pack::Indic, Pack::Thai, Pack::Ethiopic, Pack::Myanmar, Pack::Tibetan, Pack::Mongolian, Pack::Cherokee, Pack::Symbols];

impl Pack {
    pub fn name(self) -> &'static str {
        match self {
            Pack::Japanese => "Japanese",
            Pack::ChineseSimplified => "Chinese (Simplified)",
            Pack::ChineseTraditional => "Chinese (Traditional)",
            Pack::Korean => "Korean",
            Pack::MiddleEast => "Arabic, Hebrew and neighbours",
            Pack::Indic => "Indic scripts",
            Pack::Thai => "Thai, Lao, Khmer",
            Pack::Ethiopic => "Ethiopic",
            Pack::Myanmar => "Myanmar",
            Pack::Tibetan => "Tibetan",
            Pack::Mongolian => "Mongolian",
            Pack::Cherokee => "Cherokee and Canadian syllabics",
            Pack::Symbols => "Symbols and mathematical letters",
        }
    }
    pub fn bit(self) -> u32 {
        1 << (ALL.iter().position(|p| *p == self).unwrap_or(0) as u32)
    }
    /// The registry's spelling (`"Japanese"`, `"ChineseSimplified"`…).
    pub fn parse(s: &str) -> Option<Pack> {
        ALL.iter().copied().find(|p| format!("{p:?}") == s)
    }
}

/// Download progress of packs in flight, keyed by entry id (shared between Settings and the
/// suggestion window).
pub type Downloads = HashMap<String, Arc<Mutex<crate::update::DownloadProgress>>>;

