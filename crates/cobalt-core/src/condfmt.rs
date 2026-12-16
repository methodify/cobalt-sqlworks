//! Conditional formatting for result grids: a colour scale over a column's range, data bars,
//! and highlight rules (fill or text colour when a condition holds). Rules belong to a column
//! name; the grid asks [`cell_style`] how to draw each cell. Nothing here changes a value.

use serde::{Deserialize, Serialize};

/// An sRGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const GREEN: Rgb = Rgb(99, 190, 123);
    pub const YELLOW: Rgb = Rgb(255, 214, 102);
    pub const RED: Rgb = Rgb(240, 104, 104);
    pub const BLUE: Rgb = Rgb(90, 138, 230);
    pub const WHITE: Rgb = Rgb(255, 255, 255);
    pub const ORANGE: Rgb = Rgb(244, 160, 70);

    /// `t` = 0 gives `self`, 1 gives `other`.
    pub fn lerp(self, other: Rgb, t: f64) -> Rgb {
        let t = t.clamp(0.0, 1.0);
        let m = |a: u8, b: u8| (a as f64 + (b as f64 - a as f64) * t).round() as u8;
        Rgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }
    /// `#rrggbb` or a name (`red`, `green`, `yellow`, `blue`, `orange`, `white`).
    pub fn parse(s: &str) -> Option<Rgb> {
        let s = s.trim().to_ascii_lowercase();
        Some(match s.as_str() {
            "green" => Rgb::GREEN,
            "yellow" | "amber" => Rgb::YELLOW,
            "red" => Rgb::RED,
            "blue" => Rgb::BLUE,
            "orange" => Rgb::ORANGE,
            "white" => Rgb::WHITE,
            h if h.len() == 7 && h.starts_with('#') => Rgb(u8::from_str_radix(&h[1..3], 16).ok()?, u8::from_str_radix(&h[3..5], 16).ok()?, u8::from_str_radix(&h[5..7], 16).ok()?),
            _ => return None,
        })
    }
}

/// The comparison a highlight rule makes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CmpOp {
    Gt,
    Gte,
    Lt,
    Lte,
    Eq,
    Ne,
    Between,
    Contains,
    IsNull,
}

impl CmpOp {
    pub const ALL: [CmpOp; 9] = [CmpOp::Gt, CmpOp::Gte, CmpOp::Lt, CmpOp::Lte, CmpOp::Eq, CmpOp::Ne, CmpOp::Between, CmpOp::Contains, CmpOp::IsNull];
    pub fn label(self) -> &'static str {
        match self {
            CmpOp::Gt => ">",
            CmpOp::Gte => "≥",
            CmpOp::Lt => "<",
            CmpOp::Lte => "≤",
            CmpOp::Eq => "=",
            CmpOp::Ne => "≠",
            CmpOp::Between => "between",
            CmpOp::Contains => "contains",
            CmpOp::IsNull => "is NULL",
        }
    }
    pub fn parse(s: &str) -> Option<CmpOp> {
        Some(match s.trim().to_ascii_lowercase().as_str() {
            ">" | "gt" => CmpOp::Gt,
            ">=" | "gte" => CmpOp::Gte,
            "<" | "lt" => CmpOp::Lt,
            "<=" | "lte" => CmpOp::Lte,
            "=" | "eq" => CmpOp::Eq,
            "!=" | "<>" | "ne" => CmpOp::Ne,
            "between" => CmpOp::Between,
            "contains" => CmpOp::Contains,
            "is_null" | "null" => CmpOp::IsNull,
            _ => return None,
        })
    }
}

/// One conditional-formatting rule of a column.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum CondRule {
    /// Background from `low` (the column's minimum) to `high` (its maximum).
    Scale { low: Rgb, high: Rgb },
    /// A bar from the cell's left edge, as long as the value's share of the column's range.
    Bars { color: Rgb },
    /// A fill and/or text colour when the value satisfies `op` against `value` (`value2` for
    /// between). Numbers compare as numbers, everything else as case-insensitive text.
    Highlight { op: CmpOp, value: String, #[serde(default)] value2: String, fill: Option<Rgb>, text: Option<Rgb> },
}

impl CondRule {
    pub fn label(&self) -> String {
        match self {
            CondRule::Scale { .. } => "Colour scale".into(),
            CondRule::Bars { .. } => "Data bars".into(),
            CondRule::Highlight { op: CmpOp::Between, value, value2, .. } => format!("between {value} and {value2}"),
            CondRule::Highlight { op: CmpOp::IsNull, .. } => "is NULL".into(),
            CondRule::Highlight { op, value, .. } => format!("{} {value}", op.label()),
        }
    }
    /// Whether the rule needs the column's minimum and maximum.
    pub fn needs_range(&self) -> bool {
        matches!(self, CondRule::Scale { .. } | CondRule::Bars { .. })
    }
}

/// How one cell is drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CellStyle {
    pub fill: Option<Rgb>,
    pub text: Option<Rgb>,
    /// Data bar length as a share of the cell (0..=1), and its colour.
    pub bar: Option<(f64, Rgb)>,
}

/// The style of a cell given its column's rules, its number (if it has one), its display text,
/// whether it is NULL, and the column's (min, max) over the visible rows.
pub fn cell_style(rules: &[CondRule], number: Option<f64>, text: &str, is_null: bool, range: Option<(f64, f64)>) -> CellStyle {
    let mut style = CellStyle::default();
    let mut highlighted = false;
    let share = |v: f64| -> Option<f64> {
        let (lo, hi) = range?;
        Some(if hi > lo { (v - lo) / (hi - lo) } else { 1.0 })
    };
    for r in rules {
        match r {
            CondRule::Scale { low, high } => {
                if let Some(t) = number.and_then(share) {
                    style.fill = Some(low.lerp(*high, t));
                }
            }
            CondRule::Bars { color } => {
                if let Some(t) = number.and_then(share) {
                    style.bar = Some((t.clamp(0.0, 1.0), *color));
                }
            }
            CondRule::Highlight { op, value, value2, fill, text: text_color } => {
                if matches_rule(*op, value, value2, number, text, is_null) {
                    // a matching highlight paints over a scale; between highlights, the first wins
                    if let Some(f) = fill.filter(|_| !highlighted) {
                        style.fill = Some(f);
                    }
                    if style.text.is_none() {
                        style.text = *text_color;
                    }
                    highlighted = true;
                }
            }
        }
    }
    style
}

fn matches_rule(op: CmpOp, value: &str, value2: &str, number: Option<f64>, text: &str, is_null: bool) -> bool {
    if op == CmpOp::IsNull {
        return is_null;
    }
    if is_null {
        return false;
    }
    let num = |s: &str| s.trim().parse::<f64>().ok();
    match (op, number, num(value)) {
        (CmpOp::Between, Some(n), Some(a)) => num(value2).map(|b| n >= a.min(b) && n <= a.max(b)).unwrap_or(false),
        (CmpOp::Gt, Some(n), Some(a)) => n > a,
        (CmpOp::Gte, Some(n), Some(a)) => n >= a,
        (CmpOp::Lt, Some(n), Some(a)) => n < a,
        (CmpOp::Lte, Some(n), Some(a)) => n <= a,
        (CmpOp::Eq, Some(n), Some(a)) => n == a,
        (CmpOp::Ne, Some(n), Some(a)) => n != a,
        (CmpOp::Contains, _, _) => text.to_lowercase().contains(&value.to_lowercase()),
        (CmpOp::Eq, _, _) => text.eq_ignore_ascii_case(value.trim()),
        (CmpOp::Ne, _, _) => !text.eq_ignore_ascii_case(value.trim()),
        // text comparisons for dates and strings in their display form
        (CmpOp::Gt, None, _) => text > value,
        (CmpOp::Gte, None, _) => text >= value,
        (CmpOp::Lt, None, _) => text < value,
        (CmpOp::Lte, None, _) => text <= value,
        (CmpOp::Between, None, _) => text >= value && text <= value2,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scale_bars_and_highlights() {
        let scale = [CondRule::Scale { low: Rgb::WHITE, high: Rgb::RED }];
        assert_eq!(cell_style(&scale, Some(0.0), "0", false, Some((0.0, 10.0))).fill, Some(Rgb::WHITE));
        assert_eq!(cell_style(&scale, Some(10.0), "10", false, Some((0.0, 10.0))).fill, Some(Rgb::RED));
        assert_eq!(cell_style(&scale, None, "x", false, Some((0.0, 10.0))).fill, None);
        let bars = [CondRule::Bars { color: Rgb::BLUE }];
        assert_eq!(cell_style(&bars, Some(2.5), "", false, Some((0.0, 10.0))).bar, Some((0.25, Rgb::BLUE)));
        let hi = [CondRule::Highlight { op: CmpOp::Gt, value: "100".into(), value2: String::new(), fill: Some(Rgb::RED), text: None }];
        assert_eq!(cell_style(&hi, Some(101.0), "101", false, None).fill, Some(Rgb::RED));
        assert_eq!(cell_style(&hi, Some(100.0), "100", false, None).fill, None);
        let txt = [CondRule::Highlight { op: CmpOp::Contains, value: "boi".into(), value2: String::new(), fill: None, text: Some(Rgb::BLUE) }];
        assert_eq!(cell_style(&txt, None, "Boise", false, None).text, Some(Rgb::BLUE));
        let null = [CondRule::Highlight { op: CmpOp::IsNull, value: String::new(), value2: String::new(), fill: Some(Rgb::YELLOW), text: None }];
        assert_eq!(cell_style(&null, None, "", true, None).fill, Some(Rgb::YELLOW));
        assert_eq!(cell_style(&null, Some(1.0), "1", false, None).fill, None);
        let btw = [CondRule::Highlight { op: CmpOp::Between, value: "10".into(), value2: "5".into(), fill: Some(Rgb::GREEN), text: None }];
        assert_eq!(cell_style(&btw, Some(7.0), "7", false, None).fill, Some(Rgb::GREEN));
    }

    #[test]
    fn colours_parse_and_rules_serialise() {
        assert_eq!(Rgb::parse("#ff8000"), Some(Rgb(255, 128, 0)));
        assert_eq!(Rgb::parse("red"), Some(Rgb::RED));
        assert_eq!(Rgb::parse("nope"), None);
        let r = CondRule::Highlight { op: CmpOp::Lt, value: "0".into(), value2: String::new(), fill: None, text: Some(Rgb::RED) };
        let j = serde_json::to_string(&r).unwrap();
        assert_eq!(serde_json::from_str::<CondRule>(&j).unwrap(), r);
    }
}
