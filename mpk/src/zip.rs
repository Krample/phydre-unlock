//! Reading ZIP archives (also over 4 GB) and writing small ones.
use crate::{fail, Error, Res};
use miniz_oxide::{inflate::stream::{inflate, InflateState}, DataFormat, MZError, MZFlush, MZStatus};
#[cfg(unix)]
use std::os::unix::fs::FileExt;
#[cfg(windows)]
use std::os::windows::fs::FileExt;
use std::{fs::File, sync::OnceLock};

/// Something that can be read at any place: a file, or bytes in memory.
pub trait Source {
    fn size(&self) -> Res<u64>;
    fn read(&self, at: u64, buf: &mut [u8]) -> Res<()>;

    fn part(&self, at: u64, length: usize) -> Res<Vec<u8>> {
        if at.checked_add(length as u64).is_none_or(|end| self.size().map_or(true, |s| end > s)) {
            return fail("the file ends too early");
        }
        let mut buf = vec![0; length];
        self.read(at, &mut buf)?;
        Ok(buf)
    }
}

impl Source for File {
    fn size(&self) -> Res<u64> {
        Ok(self.metadata()?.len())
    }
    fn read(&self, at: u64, buf: &mut [u8]) -> Res<()> {
        #[cfg(unix)]
        self.read_exact_at(buf, at)?;
        #[cfg(windows)]
        {
            let (mut buf, mut at) = (buf, at);
            while !buf.is_empty() {
                let n = self.seek_read(buf, at)?;
                if n == 0 {
                    return Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof).into());
                }
                (buf, at) = (&mut buf[n..], at + n as u64);
            }
        }
        Ok(())
    }
}

impl Source for Vec<u8> {
    fn size(&self) -> Res<u64> {
        Ok(self.len() as u64)
    }
    fn read(&self, at: u64, buf: &mut [u8]) -> Res<()> {
        let from = self.get(at as usize..).and_then(|d| d.get(..buf.len())).ok_or(Error("the file ends too early".into()))?;
        buf.copy_from_slice(from);
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub size: u64,
    pub packed: u64,
    pub time: [u8; 4],
    method: u16,
    encrypted: bool,
    crc: u32,
    offset: u64,
    /// Its record in the directory, as it stands in the file.
    record: Vec<u8>,
}

impl Entry {
    pub fn is_dir(&self) -> bool {
        self.name.ends_with('/')
    }
}

pub struct Archive<'a> {
    pub source: &'a dyn Source,
    pub entries: Vec<Entry>,
    /// Where the directory starts, and where the archive ends.
    pub directory: u64,
    pub end: u64,
}

fn u16_at(d: &[u8], i: usize) -> u16 {
    u16::from_le_bytes(d[i..i + 2].try_into().unwrap())
}
fn u32_at(d: &[u8], i: usize) -> u32 {
    u32::from_le_bytes(d[i..i + 4].try_into().unwrap())
}
fn u64_at(d: &[u8], i: usize) -> u64 {
    u64::from_le_bytes(d[i..i + 8].try_into().unwrap())
}

/// Finds the archive's end record: the last one whose directory lies right before it.
fn find_end(source: &dyn Source, content: u64) -> Res<(u64, u64, u64)> {
    let span = content.min(70_000 + 65_536);
    let start = content - span;
    let tail = source.part(start, span as usize)?;
    for i in (0..tail.len().saturating_sub(21)).rev() {
        if &tail[i..i + 4] != b"PK\x05\x06" {
            continue;
        }
        let at = start + i as u64;
        let end = at + 22 + u16_at(&tail, i + 20) as u64;
        if end > content {
            continue;
        }
        let (size, offset) = (u32_at(&tail, i + 12) as u64, u32_at(&tail, i + 16) as u64);
        if offset + size == at {
            return Ok((offset, at, end));
        }
        if at >= 20 {
            let locator = source.part(at - 20, 20)?;
            if locator.starts_with(b"PK\x06\x07") {
                let place = u64_at(&locator, 8);
                let big = source.part(place, 56)?;
                if big.starts_with(b"PK\x06\x06") && u64_at(&big, 48).checked_add(u64_at(&big, 40)) == Some(place) {
                    return Ok((u64_at(&big, 48), place, end));
                }
            }
        }
    }
    fail("not a ZIP archive, or its end is missing")
}

impl<'a> Archive<'a> {
    /// `content`: length without the signature block.
    pub fn open(source: &'a dyn Source, content: u64) -> Res<Archive<'a>> {
        let (directory, directory_end, end) = find_end(source, content)?;
        if directory_end - directory > 256 << 20 {
            return fail("the archive's directory is too large");
        }
        let d = source.part(directory, (directory_end - directory) as usize)?;
        let (mut i, mut entries) = (0, vec![]);
        while i < d.len() {
            if d.len() - i < 46 || &d[i..i + 4] != b"PK\x01\x02" {
                return fail("the archive's directory is broken");
            }
            let (n, x, c) = (u16_at(&d, i + 28) as usize, u16_at(&d, i + 30) as usize, u16_at(&d, i + 32) as usize);
            let record = d.get(i..i + 46 + n + x + c).ok_or(Error("the archive's directory is broken".into()))?;
            let name = String::from_utf8(record[46..46 + n].to_vec()).map_err(|_| Error("a file name in the archive is not UTF-8".into()))?;
            let mut wide = [u32_at(record, 24) as u64, u32_at(record, 20) as u64, u32_at(record, 42) as u64];
            let mut extra = &record[46 + n..46 + n + x];
            while extra.len() >= 4 {
                let (id, len) = (u16_at(extra, 0), u16_at(extra, 2) as usize);
                let Some(body) = extra.get(4..4 + len) else { break };
                if id == 1 {
                    let mut words = body.as_chunks::<8>().0.iter().map(|w| u64::from_le_bytes(*w));
                    for v in wide.iter_mut().filter(|v| **v == u32::MAX as u64) {
                        *v = words.next().ok_or(Error("the archive's directory is broken".into()))?;
                    }
                }
                extra = &extra[4 + len..];
            }
            entries.push(Entry {
                name,
                size: wide[0],
                packed: wide[1],
                offset: wide[2],
                time: record[12..16].try_into().unwrap(),
                method: u16_at(record, 10),
                encrypted: record[8] & 1 != 0,
                crc: u32_at(record, 16),
                record: record.to_vec(),
            });
            i += record.len();
        }
        Ok(Archive { source, entries, directory, end })
    }

    pub fn find(&self, name: &str) -> Option<&Entry> {
        self.entries.iter().find(|e| e.name == name)
    }

    fn data_start(&self, e: &Entry) -> Res<u64> {
        let h = self.source.part(e.offset, 30)?;
        if !h.starts_with(b"PK\x03\x04") {
            return fail(format!("{}: broken archive entry", e.name));
        }
        Ok(e.offset + 30 + u16_at(&h, 26) as u64 + u16_at(&h, 28) as u64)
    }

    /// Hands out the unpacked file in pieces, until `take` says false.
    /// A file that is read to its end is checked against its checksum.
    pub fn stream(&self, e: &Entry, take: &mut dyn FnMut(&[u8]) -> bool) -> Res<()> {
        let broken = || Error(format!("{}: damaged in the archive", e.name));
        if e.encrypted || !matches!(e.method, 0 | 8) {
            return fail(format!("{}: packed in a way this tool does not know", e.name));
        }
        if e.method == 0 && e.packed != e.size {
            return Err(broken());
        }
        let mut at = self.data_start(e)?;
        let (mut left, mut sum, mut total) = (e.packed, Crc::new(), 0u64);
        let (mut out, mut state) = (vec![0u8; 1 << 17], InflateState::new_boxed(DataFormat::Raw));
        let mut done = e.method == 0;
        while left > 0 {
            let input = self.source.part(at, left.min(1 << 17) as usize)?;
            at += input.len() as u64;
            left -= input.len() as u64;
            if e.method == 0 {
                sum.add(&input);
                total += input.len() as u64;
                if !take(&input) {
                    return Ok(());
                }
                continue;
            }
            let mut rest = &input[..];
            loop {
                let r = inflate(&mut state, rest, &mut out, MZFlush::None);
                rest = &rest[r.bytes_consumed..];
                let piece = &out[..r.bytes_written];
                sum.add(piece);
                total += piece.len() as u64;
                if total > e.size {
                    return Err(broken());
                }
                if !piece.is_empty() && !take(piece) {
                    return Ok(());
                }
                match r.status {
                    Ok(MZStatus::StreamEnd) => {
                        done = true;
                        left = 0;
                        break;
                    }
                    Ok(_) if rest.is_empty() && r.bytes_written < out.len() => break,
                    Ok(_) => {}
                    Err(MZError::Buf) if rest.is_empty() => break,
                    Err(_) => return Err(broken()),
                }
            }
        }
        if done && total == e.size && sum.value() == e.crc { Ok(()) } else { Err(broken()) }
    }

    pub fn read(&self, e: &Entry, limit: u64) -> Res<Vec<u8>> {
        if e.size > limit {
            return fail(format!("{}: too large", e.name));
        }
        let mut all = vec![];
        self.stream(e, &mut |p| {
            all.extend(p);
            true
        })?;
        Ok(all)
    }

    /// The archive's own bytes without the entry `drop`, up to its directory, and the new directory.
    pub fn without(&self, drop: &str) -> Res<(Vec<u8>, Vec<Vec<u8>>)> {
        if self.directory > 3 << 30 || self.entries.iter().any(|e| e.record[42..46] == [0xff; 4]) {
            return fail("too large to sign with this tool");
        }
        // Entries lie one after the other; each ends where the next one starts.
        let mut starts: Vec<u64> = self.entries.iter().map(|e| e.offset).collect();
        starts.push(self.directory);
        starts.sort_unstable();
        if starts.windows(2).any(|pair| pair[0] == pair[1]) || self.entries.iter().any(|e| e.offset >= self.directory) {
            return fail("the archive's directory has overlapping entries");
        }
        if self.entries.iter().all(|e| e.name != drop) {
            return Ok((self.source.part(0, self.directory as usize)?, self.entries.iter().map(|e| e.record.clone()).collect()));
        }
        let (mut data, mut records) = (vec![], vec![]);
        for e in self.entries.iter().filter(|e| e.name != drop) {
            let next = *starts.iter().find(|s| **s > e.offset).ok_or(Error("the archive's directory is broken".into()))?;
            // With distinct offsets these slices cannot duplicate source bytes.
            if data.len() as u64 + next - e.offset > self.directory {
                return fail("too large to sign with this tool");
            }
            let mut record = e.record.clone();
            record[42..46].copy_from_slice(&(data.len() as u32).to_le_bytes());
            data.extend(self.source.part(e.offset, (next - e.offset) as usize)?);
            records.push(record);
        }
        Ok((data, records))
    }
}

/// Appends an entry. `mode`: Unix permissions. Large files are packed, `plain` ones are not.
pub fn append(data: &mut Vec<u8>, records: &mut Vec<Vec<u8>>, name: &str, body: &[u8], time: [u8; 4], mode: u32, plain: bool) {
    let mut sum = Crc::new();
    sum.add(body);
    let packed = if plain { body.to_vec() } else { miniz_oxide::deflate::compress_to_vec(body, 6) };
    // version 2.0, flags (UTF-8 name if needed), method, time, checksum, sizes, name length, no extra field
    let flags: u16 = if name.is_ascii() { 0 } else { 0x800 };
    let method: u16 = if plain { 0 } else { 8 };
    let common = [&20u16.to_le_bytes()[..], &flags.to_le_bytes(), &method.to_le_bytes(), &time, &sum.value().to_le_bytes(),
        &(packed.len() as u32).to_le_bytes(), &(body.len() as u32).to_le_bytes(), &(name.len() as u16).to_le_bytes(), &[0, 0]].concat();
    let offset = data.len() as u32;
    // made by: Unix (3), version 2.0
    records.push([&b"PK\x01\x02\x14\x03"[..], &common, &[0; 6], &(mode << 16).to_le_bytes(), &offset.to_le_bytes(), name.as_bytes()].concat());
    data.extend([&b"PK\x03\x04"[..], &common, name.as_bytes(), &packed].concat());
}

/// Adds the directory and the end record.
pub fn finish(mut data: Vec<u8>, records: &[Vec<u8>]) -> Res<Vec<u8>> {
    let (start, count) = (data.len() as u32, u16::try_from(records.len()).map_err(|_| Error("too many files".into()))?);
    records.iter().for_each(|r| data.extend(r));
    let size = data.len() as u32 - start;
    let n = count.to_le_bytes();
    data.extend([&b"PK\x05\x06\0\0\0\0"[..], &n, &n, &size.to_le_bytes(), &start.to_le_bytes(), &[0, 0]].concat());
    Ok(data)
}

struct Crc(u32);

impl Crc {
    fn new() -> Crc {
        Crc(!0)
    }
    fn add(&mut self, data: &[u8]) {
        static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
        let t = TABLE.get_or_init(|| std::array::from_fn(|i| (0..8).fold(i as u32, |c, _| if c & 1 != 0 { c >> 1 ^ 0xedb88320 } else { c >> 1 })));
        self.0 = data.iter().fold(self.0, |c, b| t[(c as u8 ^ b) as usize] ^ c >> 8);
    }
    fn value(&self) -> u32 {
        !self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Vec<u8> {
        let (mut data, mut records) = (vec![], vec![]);
        append(&mut data, &mut records, "a.txt", b"hello", [0, 0, 0x90, 0x59], 0o644, false);
        append(&mut data, &mut records, "b/large", &vec![42; 400_000], [0; 4], 0o644, false);
        append(&mut data, &mut records, "c", b"123456789", [0; 4], 0o600, true);
        finish(data, &records).unwrap()
    }

    #[test]
    fn what_is_written_can_be_read() {
        let file = [sample(), b"something behind it".to_vec()].concat();
        let z = Archive::open(&file, file.len() as u64).unwrap();
        assert_eq!(z.end as usize, sample().len());
        assert_eq!(z.read(z.find("a.txt").unwrap(), 9).unwrap(), b"hello");
        assert_eq!(z.read(z.find("b/large").unwrap(), 1 << 20).unwrap(), vec![42; 400_000]);
        assert_eq!(z.find("c").unwrap().crc, 0xcbf43926); // the known check value
        assert!(z.read(z.find("b/large").unwrap(), 9).is_err());
    }

    #[test]
    fn an_entry_can_be_taken_out() {
        let file = sample();
        let z = Archive::open(&file, file.len() as u64).unwrap();
        for (name, left) in [("a.txt", ["b/large", "c"]), ("b/large", ["a.txt", "c"]), ("c", ["a.txt", "b/large"])] {
            let (data, records) = z.without(name).unwrap();
            let new = finish(data, &records).unwrap();
            let y = Archive::open(&new, new.len() as u64).unwrap();
            assert_eq!(y.entries.iter().map(|e| &e.name[..]).collect::<Vec<_>>(), left);
            for e in &y.entries {
                assert_eq!(y.read(e, 1 << 20).unwrap(), z.read(z.find(&e.name).unwrap(), 1 << 20).unwrap());
            }
        }
    }

    #[test]
    fn stored_size_mismatch_never_reaches_consumer() {
        let mut file = sample();
        let z = Archive::open(&file, file.len() as u64).unwrap();
        let record = z.directory as usize + z.entries[0].record.len() + z.entries[1].record.len();
        file[record + 24..record + 28].copy_from_slice(&1u32.to_le_bytes());
        let z = Archive::open(&file, file.len() as u64).unwrap();
        let entry = z.find("c").unwrap();
        let mut delivered = 0;
        assert!(z.stream(entry, &mut |p| { delivered += p.len(); true }).is_err());
        assert_eq!(delivered, 0);
    }

    #[test]
    fn duplicate_offsets_cannot_amplify_signed_archive() {
        let mut file = sample();
        let z = Archive::open(&file, file.len() as u64).unwrap();
        let record = z.directory as usize + z.entries[0].record.len();
        let offset = z.entries[0].offset as u32;
        file[record + 42..record + 46].copy_from_slice(&offset.to_le_bytes());
        let z = Archive::open(&file, file.len() as u64).unwrap();
        assert!(z.without("c").is_err());
        assert!(z.without("not present").is_err());
    }

    #[test]
    fn damage_is_found_and_nothing_panics() {
        let file = sample();
        let mut found = 0;
        for i in (0..file.len()).step_by(3) {
            let mut bad = file.clone();
            bad[i] ^= 0x55;
            let Ok(z) = Archive::open(&bad, bad.len() as u64) else { found += 1; continue };
            found += z.entries.iter().any(|e| z.read(e, 1 << 20).is_err()) as usize;
        }
        assert!(found > file.len() / 3 / 2, "{found} of {}", file.len() / 3);
        for n in 0..file.len() {
            let _ = Archive::open(&file[..n].to_vec(), n as u64);
        }
    }
}
