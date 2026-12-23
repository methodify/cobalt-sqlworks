//! Reads the rows of a bacpac where they are, table by table, without a server.
//!
//! A bacpac is a zip: `model.xml` has the schema, and `Data/<schema>.<table>/TableData-NNN-NNNNN.BCP`
//! the rows, in SQL Server's native bulk-copy format. Every part starts at a row, so parts can be
//! read at the same time; inside a part there is nothing to seek by. See
//! `docs/research/bacpac_spike.md` for what was measured and what is assumed.

mod decode;
mod layout;

pub use decode::PartReader;
pub use layout::{DataColumn, Layout};

use arrow::datatypes::{Field, Schema as ArrowSchema, SchemaRef};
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
    #[error("{column}: {what} at byte {at} of the part")]
    Row { column: String, what: &'static str, at: u64 },
    #[error("{0}")]
    Other(String),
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
}

impl Table {
    pub fn size(&self) -> u64 {
        self.parts.iter().map(|p| p.size).sum()
    }
}

pub struct Bacpac {
    zip: zip::ZipArchive<Shared>,
    pub reading: Reading,
    pub tables: Vec<Table>,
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
            let columns = t.columns.iter().filter(|c| c.computed.is_none()).map(|c| DataColumn::new(c, &reading.schema)).collect::<Result<Vec<_>>>()?;
            let schema = Arc::new(ArrowSchema::new(columns.iter().map(|c| Field::new(&c.name, c.sql_type.arrow_type(), true)).collect::<Vec<_>>()));
            tables.push(Table { name: t.name.clone(), columns, schema, parts: own });
        }
        if let Some(name) = parts.keys().next() {
            return Err(Error::Other(format!("the file has rows for {name}, and no such table")));
        }
        Ok(Bacpac { zip, reading, tables })
    }

    pub fn table(&self, schema: &str, name: &str) -> Option<&Table> {
        self.tables.iter().find(|t| t.name.schema == schema && t.name.name == name)
    }

    /// The rows of one part, in batches of `rows`. `projection`: the columns wanted, in the order of
    /// the table's; `None` for all. The reader owns all it needs, so it can go to another thread.
    pub fn read(&self, table: &Table, part: &Part, projection: Option<&[usize]>, rows: usize) -> Result<PartReader<impl Read + Send + use<>>> {
        PartReader::new(flate2::read::DeflateDecoder::new(io::BufReader::with_capacity(1 << 17, self.raw(part)?)), table, projection, rows)
    }

    /// The part as it is in the file.
    fn raw(&self, part: &Part) -> Result<io::Take<Shared>> {
        let mut zip = self.zip.clone();
        let e = zip.by_index_raw(part.index)?;
        if e.compression() != zip::CompressionMethod::Deflated {
            return Err(Error::Other(format!("{} is compressed in a way Cobalt can't read", part.name)));
        }
        let (start, len) = (e.data_start().ok_or_else(|| Error::Other(format!("{} has no data", part.name)))?, e.compressed_size());
        drop(e);
        let mut s = zip.into_inner();
        s.at = start;
        Ok(s.take(len))
    }

    /// Only undoes the compression: what a read costs at the least. Gives the bytes.
    pub fn inflate(&self, part: &Part) -> Result<u64> {
        let mut r = flate2::read::DeflateDecoder::new(io::BufReader::with_capacity(1 << 17, self.raw(part)?));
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
