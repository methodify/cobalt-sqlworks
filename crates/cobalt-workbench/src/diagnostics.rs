//! The report of Help > Collect Diagnostics: what `cobalt_core::diag` collected, under the app's
//! version, the computer, and the settings that decide speed (docs/design/diagnostics.md).

use cobalt_core::diag::{self, Fact};
use cobalt_core::Settings;

pub fn report(settings: &Settings) -> String {
    let mut version = [0; 3];
    for (n, part) in version.iter_mut().zip(env!("CARGO_PKG_VERSION").split('.')) {
        *n = part.parse().unwrap_or(0);
    }
    let mut about = vec![("Cobalt", Fact::Version(version)), ("Build", Fact::Word(if cfg!(debug_assertions) { "development" } else { "release" }))];
    about.extend(diag::computer());
    about.push(("Memory for results", Fact::Bytes(settings.advanced.memory_budget_bytes)));
    diag::report(&about)
}
