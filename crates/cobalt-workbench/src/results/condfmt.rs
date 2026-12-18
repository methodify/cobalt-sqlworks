//! The conditional formatting form's choices and the rule it describes (the dialog is in each front end).

use crate::state::CondDialog;
use cobalt_core::condfmt::{CmpOp, CondRule, Rgb};

/// Colour choices: (name, colour).
pub const COLORS: [(&str, Rgb); 5] = [("Red", Rgb::RED), ("Amber", Rgb::YELLOW), ("Green", Rgb::GREEN), ("Blue", Rgb::BLUE), ("Orange", Rgb::ORANGE)];

/// Colour scales: (name, low, high).
pub const SCALES: [(&str, Rgb, Rgb); 4] = [("White → red", Rgb::WHITE, Rgb::RED), ("White → green", Rgb::WHITE, Rgb::GREEN), ("Green → red", Rgb::GREEN, Rgb::RED), ("Red → green", Rgb::RED, Rgb::GREEN)];

impl CondDialog {
    pub fn new(column: usize) -> Self {
        CondDialog { column, kind: 0, op: CmpOp::Gt, value: String::new(), value2: String::new(), color: 0, text_only: false }
    }
    /// The rule the form describes.
    pub fn rule(&self) -> CondRule {
        match self.kind {
            1 => {
                let (_, lo, hi) = SCALES[self.color.min(SCALES.len() - 1)];
                CondRule::Scale { low: lo, high: hi }
            }
            2 => CondRule::Bars { color: COLORS[self.color.min(COLORS.len() - 1)].1 },
            _ => {
                let c = COLORS[self.color.min(COLORS.len() - 1)].1;
                CondRule::Highlight { op: self.op, value: self.value.clone(), value2: self.value2.clone(), fill: (!self.text_only).then_some(c), text: self.text_only.then_some(c) }
            }
        }
    }
}

