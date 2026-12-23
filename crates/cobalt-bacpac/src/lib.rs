//! Reads the rows of a bacpac where they are, table by table, without a server.
//!
//! A bacpac is a zip: `model.xml` has the schema, and `Data/<schema>.<table>/TableData-NNN-NNNNN.BCP`
//! the rows, in SQL Server's native bulk-copy format. Every part starts at a row, so parts can be
//! read at the same time; inside a part there is nothing to seek by. See
//! `docs/design/bacpac.md`, and `docs/research/bacpac_spike.md` for what was measured.

mod decode;
mod layout;

pub use decode::PartReader;
pub use layout::{column_type, DataColumn, Layout};

use arrow::datatypes::{Field, Schema as ArrowSchema, SchemaRef};
use cobalt_core::SqlType;
use cobalt_schema::{dac, Name, Reading};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Io(#[from] io::Error),
    #[error("{0}")]
    Zip(#[from] zip::result::ZipError),
    #[error("{0}")]
    Schema(#[from] cobalt_schema::Error),
    #[error("{0}")]
    Arrow(#[from] arrow::error::ArrowError),
    #[error("{column} ({of}): {what} at byte {at} of the part")]
    Row { column: String, of: SqlType, what: &'static str, at: u64 },
    #[error("Cobalt can't read the type of column {column}, {of}")]
    Type { column: String, of: String, built_in: bool },
    #[error("the rows are compressed with {0}, which Cobalt can't read")]
    Compressed(zip::CompressionMethod),
    #[error("{0}")]
    Other(String),
}

impl Error {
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
}

impl Read for Shared {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        #[cfg(windows)]
        let n = std::os::windows::fs::FileExt::seek_read(&*self.file, buf, self.at)?;
        #[cfg(unix)]
        let n = std::os::unix::fs::FileExt::read_at(&*self.file, buf, self.at)?;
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
    zip: zip::ZipArchive<Shared>,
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
        let file = File::open(path)?;
        let len = file.metadata()?.len();
        let shared = Shared { file: Arc::new(file), at: 0, len };
        let reading = dac::read_package(io::BufReader::new(shared.clone()))?;
        let mut zip = zip::ZipArchive::new(shared)?;
        let mut parts: BTreeMap<String, Vec<Part>> = BTreeMap::new();
        for index in 0..zip.len() {
            let e = zip.by_index_raw(index)?;
            let name = unescape(e.name());
            let Some((table, file)) = name.strip_prefix("Data/").and_then(|n| n.rsplit_once('/')) else { continue };
            parts.entry(table.to_string()).or_default().push(Part { index, name: file.to_string(), size: e.size(), compressed: e.compressed_size() });
        }
        let mut tables = Vec::new();
        for t in &reading.schema.tables {
            let mut own = parts.remove(&format!("{}.{}", t.name.schema, t.name.name)).unwrap_or_default();
            own.sort_by(|a, b| a.name.cmp(&b.name));
            let columns = t.columns.iter().filter(|c| c.computed.is_none()).map(|c| DataColumn::new(c, &reading.schema)).collect::<Result<Vec<_>>>();
            let (columns, problem) = match columns {
                Ok(c) => (c, None),
                Err(e) => (Vec::new(), Some(Arc::new(e))),
            };
            let schema = Arc::new(ArrowSchema::new(columns.iter().map(|c| field(c)).collect::<Vec<_>>()));
            tables.push(Table { name: t.name.clone(), columns, schema, parts: own, problem });
        }
        Ok(Bacpac { zip, reading, tables, strays: parts.into_keys().collect(), size: len })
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

    /// The bytes of a part, without the zip's compression.
    fn bytes(&self, part: &Part) -> Result<Box<dyn Read + Send>> {
        let (raw, how) = self.raw(part)?;
        let raw = io::BufReader::with_capacity(1 << 17, raw);
        match how {
            zip::CompressionMethod::Deflated => Ok(Box::new(flate2::read::DeflateDecoder::new(raw))),
            zip::CompressionMethod::Stored => Ok(Box::new(raw)),
            other => Err(Error::Compressed(other)),
        }
    }

    /// The part as it is in the file, and how it is compressed.
    fn raw(&self, part: &Part) -> Result<(io::Take<Shared>, zip::CompressionMethod)> {
        let mut zip = self.zip.clone();
        let e = zip.by_index_raw(part.index)?;
        let how = e.compression();
        let (start, len) = (e.data_start().ok_or_else(|| Error::Other(format!("{} has no data", part.name)))?, e.compressed_size());
        drop(e);
        let mut s = zip.into_inner();
        s.at = start;
        Ok((s.take(len), how))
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
