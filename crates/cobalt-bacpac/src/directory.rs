//! A zip's directory: where each file is, from the list at the end of the zip.
//!
//! The `zip` crate reads that list a few bytes at a time, and gives nothing about a file before it
//! has also read that file's own header. A bacpac can have tens of thousands of parts all over
//! gigabytes, so opening one cost a seek for each. This reads the list in one go, and a file's
//! header when the file itself is read.

use crate::{Error::Zip as bad, Result};
use std::io::{self, Read, Seek, SeekFrom};

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub method: u16,
    pub size: u64,
    pub compressed: u64,
    header: u64,
}

fn u16_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?) as u64)
}

fn u32_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?) as u64)
}

fn u64_at(b: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_le_bytes(b.get(at..at + 8)?.try_into().ok()?))
}

fn read_at(file: &mut (impl Read + Seek), at: u64, len: usize) -> io::Result<Vec<u8>> {
    file.seek(SeekFrom::Start(at))?;
    let mut b = vec![0; len];
    file.read_exact(&mut b)?;
    Ok(b)
}

/// The files of a zip that is `len` bytes long.
pub fn read(file: &mut (impl Read + Seek), len: u64) -> Result<Vec<Entry>> {
    // the end record: 22 bytes, then a comment of up to 64 KB
    let tail_len = len.min(22 + 0xffff);
    let tail_at = len - tail_len;
    let tail = read_at(file, tail_at, tail_len as usize)?;
    let end = (0..tail.len().saturating_sub(21))
        .rev()
        .find(|&i| tail[i..].starts_with(b"PK\x05\x06") && u16_at(&tail, i + 20).is_some_and(|c| i as u64 + 22 + c <= tail_len))
        .ok_or_else(|| bad("it has no list of files at its end, so it isn't complete"))?;
    let field = |v: Option<u64>| v.ok_or_else(|| bad("its list of files ends early"));
    let mut size = field(u32_at(&tail, end + 12))?;
    let mut start = field(u32_at(&tail, end + 16))?;
    // a zip over 4 GB, or with over 65,535 files, has another record, and a pointer to it here
    if let Some(i) = end.checked_sub(20).filter(|&i| tail[i..].starts_with(b"PK\x06\x07")) {
        let b = read_at(file, field(u64_at(&tail, i + 8))?, 56)?;
        if !b.starts_with(b"PK\x06\x06") {
            return Err(bad("the record of its list of files isn't where it should be"));
        }
        size = field(u64_at(&b, 40))?;
        start = field(u64_at(&b, 48))?;
    }
    if start.checked_add(size).is_none_or(|e| e > len) {
        return Err(bad("its list of files isn't where it should be"));
    }
    let list = read_at(file, start, size as usize)?;
    entries(&list).ok_or_else(|| bad("its list of files can't be read"))
}

fn entries(list: &[u8]) -> Option<Vec<Entry>> {
    let mut out = Vec::new();
    let mut at = 0;
    while list.get(at..)?.starts_with(b"PK\x01\x02") {
        let b = &list[at..];
        let (name, extra, comment) = (u16_at(b, 28)? as usize, u16_at(b, 30)? as usize, u16_at(b, 32)? as usize);
        let mut e = Entry {
            name: String::from_utf8_lossy(b.get(46..46 + name)?).into_owned(),
            method: u16_at(b, 10)? as u16,
            compressed: u32_at(b, 20)?,
            size: u32_at(b, 24)?,
            header: u32_at(b, 42)?,
        };
        wide(b.get(46 + name..46 + name + extra)?, &mut e)?;
        out.push(e);
        at += 46 + name + extra + comment;
    }
    // what follows the files can be a signature; anything else is a list that went wrong
    (at == list.len() || list[at..].starts_with(b"PK\x05\x05")).then_some(out)
}

/// The sizes and the position that don't fit in 32 bits are in an extra field, in this order, each
/// only when its own place is full of ones.
fn wide(mut extra: &[u8], e: &mut Entry) -> Option<()> {
    const FULL: u64 = u32::MAX as u64;
    if ![e.size, e.compressed, e.header].contains(&FULL) {
        return Some(());
    }
    while extra.len() >= 4 {
        let (id, len) = (u16_at(extra, 0)?, u16_at(extra, 2)? as usize);
        let body = extra.get(4..4 + len)?;
        if id == 1 {
            let mut at = 0;
            for v in [&mut e.size, &mut e.compressed, &mut e.header] {
                if *v == FULL {
                    *v = u64_at(body, at)?;
                    at += 8;
                }
            }
            return Some(());
        }
        extra = &extra[4 + len..];
    }
    Some(())
}

impl Entry {
    /// Where the file's bytes start: after its own header, whose length only the header has.
    pub fn data(&self, file: &mut (impl Read + Seek)) -> Result<u64> {
        let b = read_at(file, self.header, 30)?;
        if !b.starts_with(b"PK\x03\x04") {
            return Err(bad("a file isn't where the list of files says"));
        }
        let n = |at| u16_at(&b, at).unwrap_or_default();
        Ok(self.header + 30 + n(26) + n(28))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Cursor, Write};
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod::{Deflated, Stored};

    fn check(bytes: Vec<u8>) {
        let mut theirs = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
        let mut file = Cursor::new(&bytes);
        let ours = read(&mut file, bytes.len() as u64).unwrap();
        assert_eq!(ours.len(), theirs.len());
        for (i, e) in ours.iter().enumerate() {
            let t = theirs.by_index_raw(i).unwrap();
            let how = if t.compression() == Deflated { 8 } else { 0 };
            assert_eq!((e.name.as_str(), e.size, e.compressed, e.method, Some(e.data(&mut file).unwrap())), (t.name(), t.size(), t.compressed_size(), how, t.data_start()));
        }
    }

    fn make(files: usize, large: bool, comment: &str) -> Vec<u8> {
        let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
        for i in 0..files {
            z.start_file(format!("Data/dbo.T{i}/é.BCP"), SimpleFileOptions::default().compression_method(if i % 2 == 0 { Deflated } else { Stored }).large_file(large)).unwrap();
            z.write_all(&vec![b'x'; i % 50]).unwrap();
        }
        let _ = z.set_comment(comment);
        z.finish().unwrap().into_inner()
    }

    #[test]
    fn like_the_zip_crate() {
        check(make(0, false, ""));
        check(make(9, false, ""));
        check(make(9, true, "a comment with PK\u{5}\u{6} in it"));
        // more files than the short record can count
        check(make(66_000, false, ""));
    }

    #[test]
    fn sizes_over_4_gb() {
        let mut b = b"PK\x01\x02".to_vec();
        b.resize(46, 0);
        b[20..28].fill(0xff);
        b[42..46].fill(0xff);
        (b[28], b[30]) = (1, 34);
        b.extend(b"n\x99\x99\x02\x00zz\x01\x00\x18\x00");
        b.extend([5_000_000_000u64, 4_900_000_000, 7_000_000_000].iter().flat_map(|n| n.to_le_bytes()));
        let e = &entries(&b).unwrap()[0];
        assert_eq!((e.size, e.compressed, e.header), (5_000_000_000, 4_900_000_000, 7_000_000_000));
        // a length that lies
        b[30] = 200;
        assert!(entries(&b).is_none());
    }

    #[test]
    fn a_broken_zip_is_an_error() {
        let whole = make(9, false, "");
        for cut in [0, 10, whole.len() / 2, whole.len() - 1] {
            assert!(read(&mut Cursor::new(&whole[..cut]), cut as u64).is_err(), "{cut}");
        }
    }
}
