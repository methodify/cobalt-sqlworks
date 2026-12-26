//! Writes a bacpac: the rows as they come, in parts that are compressed at the same time, then the
//! files that describe them.

use crate::layout::{DataColumn, Layout};
use crate::{Error, Result};
use cobalt_schema::pack::{uri, write_files, About, Exported};
use cobalt_schema::{Name, Schema, State};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufWriter, Cursor, Write};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{sync_channel, Receiver, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

/// About how many bytes of rows a part has: what Microsoft's tools write.
pub const PART: usize = 4 << 20;

/// Adds one value to a row: what comes before it, then its bytes.
pub fn put(c: &DataColumn, value: Option<&[u8]>, to: &mut Vec<u8>) -> Result<(), &'static str> {
    match (c.layout, value) {
        (Layout::Fixed(n), Some(v)) if v.len() == n => to.extend_from_slice(v),
        (Layout::Fixed(_), Some(_)) => return Err("a value of the wrong size"),
        (Layout::Fixed(_), None) => return Err("NULL in a column that doesn't take it"),
        (Layout::Prefixed(k), None) => to.extend(std::iter::repeat_n(0xff, k)),
        (Layout::Prefixed(k), Some(v)) => {
            if v.len() > c.lengths.max || v.len() < c.lengths.min {
                return Err("a value of the wrong size");
            }
            to.extend_from_slice(&(v.len() as u64).to_le_bytes()[..k]);
            to.extend_from_slice(v);
        }
        (Layout::Variant, v) => {
            to.extend((v.map_or(0, |v| v.len()) as u32).to_le_bytes());
            to.extend_from_slice(v.unwrap_or_default());
        }
        (Layout::Missing, _) => {}
    }
    Ok(())
}

fn zip(e: zip::result::ZipError) -> Error {
    match e {
        zip::result::ZipError::Io(e) => Error::Io(e),
        e => Error::Other(format!("the zip could not be written: {e}")),
    }
}

type Zip = zip::ZipWriter<BufWriter<File>>;

struct Part {
    path: String,
    bytes: Vec<u8>,
}

/// Beside the file until it is finished, so that a file that is there stays whole until then.
pub struct Writer {
    path: PathBuf,
    unfinished: PathBuf,
    parts: Option<SyncSender<Part>>,
    workers: Vec<JoinHandle<Result<()>>>,
    zip: Arc<Mutex<Option<Zip>>>,
    names: Vec<(String, Name)>,
    rows: u64,
    size: u64,
    done: bool,
}

impl Writer {
    pub fn create(path: &Path) -> Result<Writer> {
        let mut unfinished = path.as_os_str().to_owned();
        unfinished.push(".part");
        let unfinished = PathBuf::from(unfinished);
        let file = BufWriter::with_capacity(1 << 20, File::create(&unfinished)?);
        let zip = Arc::new(Mutex::new(Some(zip::ZipWriter::new(file))));
        // the rest of the processor is for the connection, and for the app
        let threads = std::thread::available_parallelism().map_or(2, |n| n.get() / 2).clamp(1, 8);
        let (tx, rx) = sync_channel(threads);
        let rx = Arc::new(Mutex::new(rx));
        let workers = (0..threads)
            .map(|_| {
                let (rx, zip) = (rx.clone(), zip.clone());
                std::thread::spawn(move || work(&rx, &zip))
            })
            .collect();
        Ok(Writer { path: path.into(), unfinished, parts: Some(tx), workers, zip, names: Vec::new(), rows: 0, size: 0, done: false })
    }

    /// Rows of `table`, whole ones, as the next of its parts. Waits while there is much to compress.
    pub fn part(&mut self, table: &Name, bytes: Vec<u8>, rows: u64) -> Result<()> {
        let n = self.names.iter().rev().take_while(|(_, t)| t == table).count();
        // the first number is for the thread that read the part
        let path = format!("Data/{}.{}/TableData-{:03}-{:05}.BCP", uri(&table.schema), uri(&table.name), n / 100_000, n % 100_000);
        self.size += bytes.len() as u64;
        let sent = self.parts.as_ref().is_some_and(|tx| tx.send(Part { path: path.clone(), bytes }).is_ok());
        if !sent {
            // the threads are gone because something went wrong, and one of them knows what
            return Err(self.join().err().unwrap_or_else(|| Error::Other("the file could not be written".into())));
        }
        self.names.push((path, table.clone()));
        self.rows += rows;
        Ok(())
    }

    fn join(&mut self) -> Result<()> {
        self.parts = None;
        let mut result = Ok(());
        for w in self.workers.drain(..) {
            let r = w.join().unwrap_or_else(|_| Err(Error::Other("a thread that compresses rows stopped".into())));
            result = result.and(r);
        }
        result
    }

    /// The rows are in: writes what describes them, and gives the file its name. Gives what the
    /// package does not have, and the size of the rows and of the file.
    pub fn finish(mut self, schema: &Schema, about: &About, state: State) -> Result<(BTreeMap<String, usize>, u64, u64)> {
        self.join()?;
        let mut z = self.zip.lock().unwrap().take().ok_or(Error::Zip("it could not be written"))?;
        let exported = Exported { state, rows: self.rows, parts: std::mem::take(&mut self.names) };
        let left_out = write_files(&mut z, schema, about, Some(&exported))?;
        let mut file = z.finish().map_err(zip)?;
        file.flush()?;
        let file = file.into_inner().map_err(|e| e.into_error())?;
        file.sync_all()?;
        let len = file.metadata()?.len();
        drop(file);
        std::fs::rename(&self.unfinished, &self.path)?;
        self.done = true;
        Ok((left_out, self.size, len))
    }
}

impl Drop for Writer {
    /// Without [`Writer::finish`], nothing stays.
    fn drop(&mut self) {
        let _ = self.join();
        if !self.done {
            drop(self.zip.lock().ok().and_then(|mut z| z.take()));
            let _ = std::fs::remove_file(&self.unfinished);
        }
    }
}

fn work(rx: &Mutex<Receiver<Part>>, out: &Mutex<Option<Zip>>) -> Result<()> {
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    loop {
        let part = rx.lock().map(|rx| rx.recv());
        let Ok(Ok(Part { path, bytes })) = part else { return Ok(()) };
        // a zip of its own, whose one entry goes into the file as it is
        let mut one = zip::ZipWriter::new(Cursor::new(Vec::with_capacity(bytes.len() / 4)));
        one.start_file(&path, options).map_err(zip)?;
        one.write_all(&bytes)?;
        let mut one = one.finish_into_readable().map_err(zip)?;
        let entry = one.by_index_raw(0).map_err(zip)?;
        let mut out = out.lock().map_err(|_| Error::Zip("it could not be written"))?;
        out.as_mut().ok_or(Error::Zip("it could not be written"))?.raw_copy_file(entry).map_err(zip)?;
    }
}
