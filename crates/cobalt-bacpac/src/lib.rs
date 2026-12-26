//! Reads the rows of a bacpac where they are, table by table, without a server; and writes bacpacs.
//!
//! A bacpac is a zip: `model.xml` has the schema, and `Data/<schema>.<table>/TableData-NNN-NNNNN.BCP`
//! the rows, in SQL Server's native bulk-copy format. Every part starts at a row, so parts can be
//! read at the same time; inside a part there is nothing to seek by. See
//! `docs/design/bacpac.md`, and `docs/research/bacpac_spike.md` for what was measured.

mod decode;
mod directory;
mod layout;
mod write;

pub use decode::PartReader;
pub use layout::{column_type, DataColumn, Layout};
pub use write::{put, Writer, PART};

use arrow::datatypes::{Field, Schema as ArrowSchema, SchemaRef};
use cobalt_core::{diag, SqlType};
use cobalt_schema::{dac, Name, Reading, Schema};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("the file could not be read as a zip: {0}")]
    Zip(&'static str),
    #[error("{0}")]
    Schema(#[from] cobalt_schema::Error),
    #[error("{0}")]
    Arrow(#[from] arrow::error::ArrowError),
    #[error("{column} ({of}): {what} at byte {at} of the part")]
    Row { column: String, of: SqlType, what: &'static str, at: u64 },
    #[error("Cobalt can't read the type of column {column}, {of}")]
    Type { column: String, of: String, built_in: bool },
    #[error("the file is compressed with method {0}, which Cobalt can't read")]
    Compressed(u16),
    #[error("{0}")]
    Other(String),
}

impl Error {
    /// The kind of error, for the diagnostics.
    pub fn kind(&self) -> &'static str {
        match self {
            Error::Io(e) => diag::io_kind(e),
            Error::Zip(_) => "the zip",
            Error::Schema(_) => "model.xml",
            Error::Arrow(_) => "a batch",
            Error::Row { .. } => "a row",
            Error::Type { .. } => "a type",
            Error::Compressed(_) => "the compression",
            Error::Other(_) => "another error",
        }
    }

    /// What went wrong without a name or a value from the file, for a report that can be shared.
    pub fn without_names(&self) -> String {
        match self {
            Error::Io(e) => format!("the file could not be read: {:?}", e.kind()),
            Error::Zip(_) => "the zip could not be read".into(),
            Error::Schema(_) => "model.xml could not be read".into(),
            Error::Arrow(_) => "a batch could not be made".into(),
            Error::Row { of, what, .. } => format!("{of}: {what}"),
            Error::Type { of, built_in: true, .. } => format!("the type {of}"),
            Error::Type { .. } => "a type that the database defines".into(),
            Error::Compressed(_) => self.to_string(),
            Error::Other(_) => "the rows are in a form that can't be read".into(),
        }
    }
}

pub type Result<T, E = Error> = std::result::Result<T, E>;

/// One file, read from many places at once: each copy has its own position.
#[derive(Clone)]
struct Shared {
    file: Arc<File>,
    at: u64,
    len: u64,
    reads: Arc<Reads>,
}

/// What reading the file has cost, for the diagnostics.
#[derive(Default)]
struct Reads {
    count: AtomicU64,
    bytes: AtomicU64,
    nanos: AtomicU64,
}

impl Reads {
    fn add(&self, bytes: usize, time: Duration) {
        self.count.fetch_add(1, Ordering::Relaxed);
        self.bytes.fetch_add(bytes as u64, Ordering::Relaxed);
        self.nanos.fetch_add(time.as_nanos() as u64, Ordering::Relaxed);
    }

    /// What was read since the last call goes with `step`.
    fn note(&self, step: &diag::Step) {
        let take = |n: &AtomicU64| n.swap(0, Ordering::Relaxed);
        step.n("reads", take(&self.count)).bytes("read", take(&self.bytes)).took("reading", Duration::from_nanos(take(&self.nanos)));
    }
}

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let start = Instant::now();
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(&*self.file, buf, self.at)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.at)?;
        self.reads.add(n, start.elapsed());
        self.at += n as u64;
        Ok(n)
    }
}

impl Seek for Shared {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let at = match to {
            SeekFrom::Start(n) => Some(n),
            SeekFrom::End(n) => self.len.checked_add_signed(n),
            SeekFrom::Current(n) => self.at.checked_add_signed(n),
        };
        self.at = at.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "a position before the file"))?;
        Ok(self.at)
    }
}

/// One file of a table's rows.
#[derive(Debug, Clone)]
pub struct Part {
    index: usize,
    pub name: String,
    pub size: u64,
    pub compressed: u64,
}

#[derive(Debug, Clone)]
pub struct Table {
    pub name: Name,
    /// The columns the file has: all but the computed ones.
    pub columns: Vec<DataColumn>,
    pub schema: SchemaRef,
    /// Empty when the table has no rows.
    pub parts: Vec<Part>,
    /// Why the rows can't be read, if they can't: `columns` is empty then.
    pub problem: Option<Arc<Error>>,
}

impl Table {
    /// Without any rows.
    pub fn new(t: &cobalt_schema::Table, of: &Schema) -> Table {
        let columns = t.columns.iter().filter(|c| c.computed.is_none()).map(|c| DataColumn::new(c, of)).collect::<Result<Vec<_>>>();
        let (columns, problem) = match columns {
            Ok(c) => (c, None),
            Err(e) => (Vec::new(), Some(Arc::new(e))),
        };
        let schema = Arc::new(ArrowSchema::new(columns.iter().map(field).collect::<Vec<_>>()));
        Table { name: t.name.clone(), columns, schema, parts: Vec::new(), problem }
    }

    pub fn size(&self) -> u64 {
        self.parts.iter().map(|p| p.size).sum()
    }

    /// About how many rows there are, by the size of the data and of a row; a long text counts as 40
    /// bytes, and a short one as half of what it may have.
    pub fn rows_estimate(&self) -> u64 {
        let width = |c: &DataColumn| match c.layout {
            Layout::Fixed(n) => n,
            Layout::Prefixed(n) => n + if c.lengths.min > 0 { c.lengths.min } else { (c.lengths.max / 2).min(40) },
            Layout::Variant => 12,
            Layout::Missing => 0,
        };
        self.size() / self.columns.iter().map(width).sum::<usize>().max(1) as u64
    }
}

pub struct Bacpac {
    file: Shared,
    /// The files in the zip.
    entries: Vec<directory::Entry>,
    pub reading: Reading,
    /// In the order of `reading.schema.tables`.
    pub tables: Vec<Table>,
    /// Folders with rows of something that is no table in `model.xml`.
    pub strays: Vec<String>,
    /// The size of the file.
    pub size: u64,
}

impl Bacpac {
    /// Reads the schema and the list of parts. No rows.
    pub fn open(path: &Path) -> Result<Bacpac> {
        Bacpac::open_telling(path, |_| {})
    }

    /// [`Bacpac::open`], telling what it does as it goes: words for the person who waits.
    pub fn open_telling(path: &Path, tell: impl Fn(&'static str)) -> Result<Bacpac> {
        tell("Opening the file");
        let step = diag::step("bacpac.file");
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        step.bytes("size", len);
        drop(step);
        let reads = Arc::<Reads>::default();
        let shared = Shared { file: Arc::new(file), at: 0, len, reads: Arc::clone(&reads) };
        let step = diag::step("bacpac.directory");
        let entries = directory::read(&mut shared.clone(), len)?;
        reads.note(&step);
        step.n("files", entries.len());
        drop(step);
        tell("Reading the schema");
        let step = diag::step("bacpac.model");
        let model = entries.iter().find(|e| e.name == "model.xml").ok_or(Error::Zip("it has no model.xml"))?;
        step.bytes("size", model.size);
        let reading = dac::read_model(io::BufReader::with_capacity(1 << 16, bytes(&shared, model)?))?;
        reads.note(&step);
        step.n("tables", reading.schema.tables.len()).n("modules", reading.schema.modules.len()).n("alias types", reading.schema.alias_types.len());
        drop(step);
        tell("Working out the columns");
        let step = diag::step("bacpac.parts");
        let mut parts: BTreeMap<String, Vec<Part>> = BTreeMap::new();
        for (index, e) in entries.iter().enumerate() {
            let name = unescape(&e.name);
            let Some((table, file)) = name.strip_prefix("Data/").and_then(|n| n.rsplit_once('/')) else { continue };
            parts.entry(table.to_string()).or_default().push(Part { index, name: file.to_string(), size: e.size, compressed: e.compressed });
        }
        drop(step);
        let step = diag::step("bacpac.columns");
        let mut tables = Vec::new();
        for t in &reading.schema.tables {
            let mut own = parts.remove(&format!("{}.{}", t.name.schema, t.name.name)).unwrap_or_default();
            own.sort_by(|a, b| a.name.cmp(&b.name));
            tables.push(Table { parts: own, ..Table::new(t, &reading.schema) });
        }
        step.n("columns", tables.iter().map(|t| t.columns.len()).sum::<usize>()).n("tables with rows", tables.iter().filter(|t| !t.parts.is_empty()).count());
        step.n("tables that can't be read", tables.iter().filter(|t| t.problem.is_some()).count());
        drop(step);
        Ok(Bacpac { file: shared, entries, reading, tables, strays: parts.into_keys().collect(), size: len })
    }

    pub fn table(&self, schema: &str, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.name.schema == schema && t.name.name == name)
    }

    /// The rows of one part, in batches of `rows`. `projection`: the columns wanted, in the order of
    /// the table's; `None` for all. The reader owns all it needs, so it can go to another thread.
    pub fn read(&self, table: &Table, part: &Part, projection: Option<&[usize]>, rows: usize) -> Result<PartReader<Box<dyn Read + Send>>> {
        if let Some(p) = &table.problem {
            return Err(match &**p {
                Error::Type { column, of, built_in } => Error::Type { column: column.clone(), of: of.clone(), built_in: *built_in },
                e => Error::Other(e.to_string()),
            });
        }
        PartReader::new(self.bytes(part)?, table, projection, rows)
    }

    fn bytes(&self, part: &Part) -> Result<Box<dyn Read + Send>> {
        bytes(&self.file, &self.entries[part.index])
    }

    /// Only undoes the compression: what a read costs at the least. Gives the bytes.
    pub fn inflate(&self, part: &Part) -> Result<u64> {
        let mut r = self.bytes(part)?;
        let mut buf = vec![0u8; 1 << 18];
        let mut n = 0;
        loop {
            match r.read(&mut buf)? {
                0 => return Ok(n),
                k => n += k as u64,
            }
        }
    }
}

/// The bytes of a file in the zip, without its compression.
fn bytes(file: &Shared, e: &directory::Entry) -> Result<Box<dyn Read + Send>> {
    let mut raw = file.clone();
    raw.at = e.data(&mut raw)?;
    let raw = io::BufReader::with_capacity(1 << 17, raw.take(e.compressed));
    match e.method {
        8 => Ok(Box::new(flate2::read::DeflateDecoder::new(raw))),
        0 => Ok(Box::new(raw)),
        other => Err(Error::Compressed(other)),
    }
}

/// The key of a field's metadata that holds its [`SqlType`], as JSON: Arrow has no `money` and no
/// `geography`.
pub const SQL_TYPE: &str = "cobalt.sql_type";

fn field(c: &DataColumn) -> Field {
    let of = serde_json::to_string(&c.sql_type).unwrap_or_default();
    Field::new(&c.name, c.sql_type.arrow_type(), true).with_metadata([(SQL_TYPE.to_string(), of)].into())
}

/// `ETL%20Cutoff` as `ETL Cutoff`.
fn unescape(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| b.get(i + 1..i + 3)).flatten().and_then(|h| std::str::from_utf8(h).ok()).and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(c) => {
                out.push(c);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
