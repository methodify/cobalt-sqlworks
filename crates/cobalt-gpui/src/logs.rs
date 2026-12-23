//! The log: standard error, and `cobalt.log` in the app's log folder (a Windows release has no
//! console, so the file is the only place its log can be read). Settings > Advanced > Log level
//! sets what is written and takes effect at once; `COBALT_LOG` (tracing's filter syntax) wins.

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use tracing_subscriber::{fmt, layer::SubscriberExt, reload, util::SubscriberInitExt, EnvFilter};

/// The levels Settings offers.
pub const LEVELS: [&str; 6] = ["off", "error", "warn", "info", "debug", "trace"];
/// At this size the file becomes `cobalt.old.log` and a new one starts, so the two stay under
/// twice this.
const MAX_BYTES: u64 = 5 * 1024 * 1024;

struct LogFile {
    path: PathBuf,
    file: File,
    len: u64,
}

impl LogFile {
    fn open(path: PathBuf) -> io::Result<Self> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let len = file.metadata()?.len();
        Ok(Self { path, file, len })
    }

    fn write(&mut self, line: &[u8]) -> io::Result<()> {
        if self.len + line.len() as u64 > MAX_BYTES {
            // another Cobalt may hold the file: then keep writing to it, and try again later
            self.len = 0;
            if std::fs::rename(&self.path, self.path.with_extension("old.log")).is_ok() {
                *self = Self::open(self.path.clone())?;
            }
        }
        self.len += line.len() as u64;
        self.file.write_all(line)
    }
}

static FILE: Mutex<Option<LogFile>> = Mutex::new(None);
/// The level in use, and how to change it. Unset when `COBALT_LOG` decides.
static LEVEL: OnceLock<(Mutex<String>, reload::Handle<EnvFilter, tracing_subscriber::Registry>)> = OnceLock::new();

/// Writes to the log file once `open` has one; until then lines go to standard error only.
struct ToFile;

impl Write for ToFile {
    fn write(&mut self, line: &[u8]) -> io::Result<usize> {
        if let Some(f) = FILE.lock().unwrap_or_else(|e| e.into_inner()).as_mut() {
            // a full disk must not turn into an error about the log, in the log
            let _ = f.write(line);
        }
        Ok(line.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The filter for a level: from `debug` on, only Cobalt's own code gets that detailed, because the
/// libraries below it would drown it out.
fn directives(level: &str) -> String {
    match level {
        "off" | "error" | "warn" => level.to_string(),
        "debug" | "trace" => format!("info,cobalt={level}"),
        _ => "info".to_string(),
    }
}

/// Start logging, at `info` until the settings are read.
pub fn init() {
    let from_env = EnvFilter::try_from_env("COBALT_LOG").ok();
    let fixed = from_env.is_some();
    let (filter, handle) = reload::Layer::new(from_env.unwrap_or_else(|| EnvFilter::new(directives("info"))));
    let done = tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(io::stderr))
        .with(fmt::layer().with_ansi(false).with_writer(|| ToFile))
        .try_init();
    if done.is_ok() && !fixed {
        let _ = LEVEL.set((Mutex::new("info".into()), handle));
    }
}

/// Start the log file in `dir`. A launch that hands its files to a running Cobalt never gets here.
pub fn open(dir: &Path) {
    match LogFile::open(file(dir)) {
        Ok(f) => *FILE.lock().unwrap_or_else(|e| e.into_inner()) = Some(f),
        Err(e) => tracing::warn!(error = %e, dir = %dir.display(), "no log file"),
    }
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "Cobalt started");
}

/// The log file in the app's log folder.
pub fn file(dir: &Path) -> PathBuf {
    dir.join("cobalt.log")
}

/// Whether `COBALT_LOG` decides what is logged, not Settings.
pub fn from_env() -> bool {
    LEVEL.get().is_none()
}

/// Follow Settings > Advanced > Log level (called every tick; does nothing when it hasn't changed).
pub fn set_level(level: &str) {
    let Some((now, handle)) = LEVEL.get() else { return };
    {
        let mut now = now.lock().unwrap_or_else(|e| e.into_inner());
        if *now == level {
            return;
        }
        *now = level.to_string();
    }
    let _ = handle.reload(EnvFilter::new(directives(level)));
    tracing::info!(level, "log level");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_level_as_a_filter() {
        assert_eq!(directives("warn"), "warn");
        assert_eq!(directives("debug"), "info,cobalt=debug");
        assert_eq!(directives("loud"), "info", "a value nobody knows");
        for l in LEVELS {
            assert!(EnvFilter::builder().parse(directives(l)).is_ok(), "{l}");
        }
    }

    #[test]
    fn a_full_log_starts_over_and_keeps_the_last_one() {
        let dir = std::env::temp_dir().join(format!("cobalt-log-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut f = LogFile::open(file(&dir)).unwrap();
        f.write(b"first\n").unwrap();
        f.len = MAX_BYTES;
        f.write(b"second\n").unwrap();
        f.write(b"third\n").unwrap();
        drop(f);
        assert_eq!(std::fs::read_to_string(dir.join("cobalt.old.log")).unwrap(), "first\n");
        assert_eq!(std::fs::read_to_string(file(&dir)).unwrap(), "second\nthird\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
