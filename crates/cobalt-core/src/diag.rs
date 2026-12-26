//! Steps and how long they took, for a report that a user can share when something is slow or fails.
//!
//! A step holds only what its types allow: words from Cobalt's source (`&'static str`), numbers,
//! sizes, and times. There is no way to put a run-time text in one, so a server, a table, a path, a
//! query, or an error's message can't get into the report by mistake. Keep it so: where a table
//! matters, give its number; where an error matters, its kind and its code.
//!
//! Nothing is kept until [`start`]. Design: `docs/design/diagnostics.md`.

use std::collections::{BTreeMap, VecDeque};
use std::fmt::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

/// Past this many steps the oldest go.
const KEEP: usize = 5_000;

/// What is known about a step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fact {
    N(u64),
    Bytes(u64),
    Took(Duration),
    Word(&'static str),
    Version([u32; 3]),
}

#[derive(Clone, Debug)]
struct Event {
    id: u64,
    name: &'static str,
    at: Duration,
    /// `None` while it runs.
    took: Option<Duration>,
    facts: Vec<(&'static str, Fact)>,
    error: Option<(&'static str, Option<i64>)>,
}

#[derive(Default)]
struct Log {
    since: Option<Instant>,
    /// Counts the collections, so that a step of an earlier one stays out of this one.
    round: u64,
    next: u64,
    done: VecDeque<Event>,
    running: BTreeMap<u64, Event>,
    dropped: u64,
}

static ON: AtomicBool = AtomicBool::new(false);
static LOG: Mutex<Log> = Mutex::new(Log { since: None, round: 0, next: 0, done: VecDeque::new(), running: BTreeMap::new(), dropped: 0 });

fn log() -> MutexGuard<'static, Log> {
    LOG.lock().unwrap_or_else(PoisonError::into_inner)
}

pub fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Forget what was collected, and collect.
pub fn start() {
    let mut l = log();
    *l = Log { since: Some(Instant::now()), round: l.round + 1, ..Default::default() };
    ON.store(true, Ordering::Relaxed);
}

/// Collect no more. What there is stays for [`report`].
pub fn stop() {
    ON.store(false, Ordering::Relaxed);
}

/// How many steps there are, those that still run included.
pub fn count() -> usize {
    let l = log();
    l.done.len() + l.running.len()
}

struct Open {
    round: u64,
    id: u64,
    start: Instant,
}

/// A step that runs until this is dropped. Costs next to nothing while nothing is collected.
pub struct Step(Option<Open>);

/// Begin a step. Its name is `area.what`, such as `bacpac.model`.
pub fn step(name: &'static str) -> Step {
    if !is_on() {
        return Step(None);
    }
    let start = Instant::now();
    let mut l = log();
    let Some(since) = l.since else { return Step(None) };
    let id = l.next;
    l.next += 1;
    l.running.insert(id, Event { id, name, at: start.saturating_duration_since(since), took: None, facts: Vec::new(), error: None });
    Step(Some(Open { round: l.round, id, start }))
}

impl Step {
    fn edit(&self, f: impl FnOnce(&mut Event)) {
        let Some(o) = &self.0 else { return };
        let mut l = log();
        if l.round == o.round {
            if let Some(e) = l.running.get_mut(&o.id) {
                f(e);
            }
        }
    }

    pub fn add(&self, name: &'static str, fact: Fact) -> &Self {
        self.edit(|e| e.facts.push((name, fact)));
        self
    }

    pub fn n(&self, name: &'static str, n: impl TryInto<u64>) -> &Self {
        self.add(name, Fact::N(n.try_into().unwrap_or(u64::MAX)))
    }

    pub fn bytes(&self, name: &'static str, n: u64) -> &Self {
        self.add(name, Fact::Bytes(n))
    }

    pub fn took(&self, name: &'static str, d: Duration) -> &Self {
        self.add(name, Fact::Took(d))
    }

    pub fn word(&self, name: &'static str, word: &'static str) -> &Self {
        self.add(name, Fact::Word(word))
    }

    /// It failed: the kind of error, and its number when it has one.
    pub fn fails(&self, kind: &'static str, code: Option<i64>) -> &Self {
        self.edit(|e| e.error = Some((kind, code)));
        self
    }
}

impl Drop for Step {
    fn drop(&mut self) {
        let Some(o) = &self.0 else { return };
        let took = o.start.elapsed();
        let mut l = log();
        if l.round != o.round {
            return;
        }
        let Some(mut e) = l.running.remove(&o.id) else { return };
        e.took = Some(took);
        if l.done.len() == KEEP {
            l.done.pop_front();
            l.dropped += 1;
        }
        l.done.push_back(e);
    }
}

/// An I/O error's kind as a fixed word.
pub fn io_kind(e: &std::io::Error) -> &'static str {
    use std::io::ErrorKind as K;
    match e.kind() {
        K::NotFound => "not found",
        K::PermissionDenied => "permission denied",
        K::ConnectionRefused => "connection refused",
        K::ConnectionReset | K::ConnectionAborted | K::BrokenPipe => "connection lost",
        K::TimedOut => "timed out",
        K::UnexpectedEof => "ends early",
        K::InvalidData | K::InvalidInput => "invalid data",
        K::OutOfMemory => "out of memory",
        _ => "input or output",
    }
}

/// The kind of place a file is in, which decides how fast it reads. Blocks while Windows looks.
pub fn place(path: &std::path::Path) -> &'static str {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GetDriveTypeW(root: *const u16) -> u32;
        }
        // FILE_ATTRIBUTE_OFFLINE, RECALL_ON_OPEN, RECALL_ON_DATA_ACCESS
        if std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & (0x1000 | 0x40000 | 0x40_0000) != 0) {
            return "a cloud file that isn't on this computer yet";
        }
        let full = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
        let Some(std::path::Component::Prefix(p)) = full.components().next() else { return "unknown" };
        let root = match p.kind() {
            std::path::Prefix::UNC(..) | std::path::Prefix::VerbatimUNC(..) => return "a network share",
            std::path::Prefix::Disk(d) | std::path::Prefix::VerbatimDisk(d) => [d as u16, b':' as u16, b'\\' as u16, 0],
            _ => return "unknown",
        };
        // SAFETY: `root` ends with a zero, and the call only reads it
        match unsafe { GetDriveTypeW(root.as_ptr()) } {
            2 => "a removable drive",
            3 => "a local drive",
            4 => "a network drive",
            _ => "unknown",
        }
    }
    #[cfg(not(windows))]
    {
        let _ = path;
        "unknown"
    }
}

/// What the report says about the computer.
pub fn computer() -> Vec<(&'static str, Fact)> {
    let mut out = vec![("System", Fact::Word(std::env::consts::OS))];
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Version {
            size: u32,
            numbers: [u32; 3],
            platform: u32,
            service_pack: [u16; 128],
        }
        #[repr(C)]
        struct Memory {
            size: u32,
            load: u32,
            sizes: [u64; 7],
        }
        #[link(name = "ntdll")]
        unsafe extern "system" {
            fn RtlGetVersion(v: *mut Version) -> i32;
        }
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn GlobalMemoryStatusEx(m: *mut Memory) -> i32;
        }
        let mut v = Version { size: size_of::<Version>() as u32, numbers: [0; 3], platform: 0, service_pack: [0; 128] };
        // SAFETY: both are the structures the calls fill, with their sizes set
        if unsafe { RtlGetVersion(&mut v) } == 0 {
            out.push(("Version", Fact::Version(v.numbers)));
        }
        let mut m = Memory { size: size_of::<Memory>() as u32, load: 0, sizes: [0; 7] };
        if unsafe { GlobalMemoryStatusEx(&mut m) } != 0 {
            out.push(("Memory", Fact::Bytes(m.sizes[0])));
            out.push(("Memory that is free", Fact::Bytes(m.sizes[1])));
        }
    }
    out.push(("Processor", Fact::Word(std::env::consts::ARCH)));
    out.push(("Processor threads", Fact::N(std::thread::available_parallelism().map_or(0, |n| n.get() as u64))));
    out
}

fn number(n: u64) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn time(d: Duration) -> String {
    let ms = d.as_secs_f64() * 1000.0;
    if ms < 10.0 { format!("{ms:.2} ms") } else if ms < 10_000.0 { format!("{} ms", number(ms.round() as u64)) } else { format!("{:.1} s", ms / 1000.0) }
}

fn size(n: u64) -> String {
    let f = n as f64;
    match n {
        0..10_000 => format!("{} bytes", number(n)),
        10_000..10_000_000 => format!("{:.0} KB", f / 1e3),
        10_000_000..10_000_000_000 => format!("{:.0} MB", f / 1e6),
        _ => format!("{:.1} GB", f / 1e9),
    }
}

impl std::fmt::Display for Fact {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Fact::N(n) => f.write_str(&number(*n)),
            Fact::Bytes(n) => f.write_str(&size(*n)),
            Fact::Took(d) => f.write_str(&time(*d)),
            Fact::Word(w) => f.write_str(w),
            Fact::Version([a, b, c]) => write!(f, "{a}.{b}.{c}"),
        }
    }
}

/// The report, as text. `about`: the app and the computer.
pub fn report(about: &[(&'static str, Fact)]) -> String {
    let l = log();
    let now = l.since.map(|s| s.elapsed()).unwrap_or_default();
    let mut out = String::from("Cobalt diagnostics\nStep names, times, counts, and sizes. No names, paths, queries, values, or accounts.\n\n");
    for (name, fact) in about {
        let _ = writeln!(out, "{name}: {fact}");
    }
    let mut all: Vec<&Event> = l.done.iter().chain(l.running.values()).collect();
    all.sort_by_key(|e| (e.at, e.id));
    if all.is_empty() {
        out.push_str("\nNothing happened while Cobalt collected.\n");
        return out;
    }
    let _ = writeln!(out, "\n{:>10}  {:>10}  Step (indented: it ran during the one above it)", "Started", "Took");
    if l.dropped > 0 {
        let _ = writeln!(out, "The first {} steps were left out.", number(l.dropped));
    }
    let end = |e: &Event| e.took.map_or(now, |t| e.at + t);
    let mut around: Vec<Duration> = Vec::new();
    for e in &all {
        while around.last().is_some_and(|until| *until < end(e) || *until <= e.at) {
            around.pop();
        }
        let took = e.took.map_or_else(|| "running".to_string(), time);
        let _ = write!(out, "{:>10}  {took:>10}  {}{}", format!("{:.2} s", e.at.as_secs_f64()), "  ".repeat(around.len()), e.name);
        if e.took.is_none() {
            let _ = write!(out, " (so far {})", time(now.saturating_sub(e.at)));
        }
        for (i, (name, fact)) in e.facts.iter().enumerate() {
            let _ = write!(out, "{} {name} {fact}", if i == 0 { ":" } else { "," });
        }
        if let Some((kind, code)) = e.error {
            let _ = write!(out, " | failed: {kind}{}", code.map(|c| format!(" {c}")).unwrap_or_default());
        }
        out.push('\n');
        around.push(end(e));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    // one test: the log is the whole process's
    #[test]
    fn steps_become_a_report() {
        drop(step("test.before"));
        assert_eq!(count(), 0, "nothing is kept until it starts");
        start();
        let outer = step("test.outer");
        outer.n("tables", 15_000usize).bytes("read", 1_500_000_000).word("engine", "bacpac");
        {
            let inner = step("test.inner");
            inner.fails("server error", Some(208));
        }
        let open = step("test.open");
        drop(outer);
        let text = report(&[("Cobalt", Fact::Version([0, 19, 4]))]);
        let line = |n: &str| text.lines().find(|l| l.contains(n)).unwrap_or_default().to_string();
        assert!(text.contains("\nCobalt: 0.19.4\n"), "{text}");
        assert!(line("test.outer").ends_with("  test.outer: tables 15,000, read 1500 MB, engine bacpac"), "{text}");
        assert!(line("test.inner").ends_with("    test.inner | failed: server error 208"), "{text}");
        assert!(line("test.open").contains("running") && line("test.open").contains("so far"), "{text}");
        stop();
        drop(step("test.after"));
        assert_eq!(count(), 3);
        let here = place(&std::env::temp_dir());
        assert!(if cfg!(windows) { here == "a local drive" } else { here == "unknown" }, "{here}");
        assert!(report(&computer()).contains("Processor threads: "));
        // a step that outlives its collection stays out of the next one
        start();
        drop(open);
        assert_eq!(count(), 0);
        assert!(report(&[]).contains("Nothing happened"));
        stop();
        assert_eq!([number(7), number(1_234), number(1_234_567)], ["7", "1,234", "1,234,567"]);
        assert_eq!([time(Duration::from_micros(1500)), time(Duration::from_millis(1500)), time(Duration::from_secs(186))], ["1.50 ms", "1,500 ms", "186.0 s"]);
    }
}
