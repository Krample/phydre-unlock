//! What is needed to make the changes fit another Lumin release, collected from a headset that runs it.
//!
//! The system partition is an ordinary ext4 file system. Contents and names are encrypted, but the
//! same content at the same place of the same file came out as the same bytes in every release that
//! was compared. So this finds the files without a key, sees which changes still fit, and only has to
//! fetch the files where one does not.
//!
//! The headset's side of it is `Engine::collect`. Nothing here writes to a headset.
use crate::{
    about, capture::Slot, files, hex, sha,
    table::{parity_of, Patch, Table, BUILD_PROP},
    Page, Res, BS,
};
use ml1_mpk::zip;
use std::{collections::{BTreeMap, BTreeSet}, fs, io::{Seek, SeekFrom, Write}, path::{Path, PathBuf}};

/// Blocks by their number inside the system partition.
pub type Blocks = BTreeMap<u32, Page>;

const NAMES: &str = include_str!("../data/collect.txt");
const PROP: &str = "/build.prop";
/// The blocks of the file system. Behind them lie the sums that Magic Leap signed for one headset;
/// they are of no use here, and stay there.
const FILES_END: u32 = 2_064_384;
/// The whole partition, for an image of it.
const ALL_BLOCKS: u64 = 2_097_152;
/// The largest file that is wanted has 99 blocks. A damaged table must not keep a headset busy for hours.
const LARGEST: usize = 512;
/// So many blocks may somebody ask for by number.
pub const MOST_ASKED: usize = 600;

/// Magic Leap's kernel is not in the system partition, and the root change holds distances inside it.
const NEEDS_KERNEL: &str = "root";
/// Never put on any more.
const RETIRED: &str = "old";

enum Stop {
    /// A block is missing that the headset still has.
    Later,
    Bad(String),
}
type Look<T> = Result<T, Stop>;

fn bad<T>(why: impl Into<String>) -> Look<T> {
    Err(Stop::Bad(why.into()))
}
fn u16_at(p: &[u8], at: usize) -> usize {
    u16::from_le_bytes([p[at], p[at + 1]]) as usize
}
fn u32_at(p: &[u8], at: usize) -> u32 {
    u32::from_le_bytes(p[at..at + 4].try_into().unwrap())
}

/// A file of the headset: its size, its blocks in their order, and the block with notes about it.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub size: u64,
    pub blocks: Vec<u32>,
    notes: Option<u32>,
}

/// How a change fits.
#[derive(Clone, Debug, PartialEq)]
pub enum Fit {
    /// The very block, where 0.98.35 has it.
    Same,
    /// The very block, somewhere else.
    Moved(u32),
    /// The pieces that change are the same, something else in the block is not.
    Near(u32),
    /// Another content.
    Other(u32),
    /// Not even the place is there.
    No(String),
    /// Not read yet.
    Open,
}

pub struct Found {
    pub files: Vec<(String, Result<Place, String>)>,
    /// In the order of the table.
    pub fits: Vec<(String, Fit)>,
    /// What has to be read before this can go on.
    pub need: Vec<u32>,
    /// What this rests on, so what somebody else needs to come to the same.
    pub used: BTreeSet<u32>,
}

struct Inode {
    folder: bool,
    size: u64,
    notes: u32,
    map: [u8; 60],
}

struct Reader<'a> {
    have: &'a Blocks,
    need: Vec<u32>,
    used: BTreeSet<u32>,
}

impl<'a> Reader<'a> {
    fn page(&mut self, block: u32) -> Look<&'a Page> {
        if block >= FILES_END {
            return bad(format!("block {block} lies behind the file system"));
        }
        if let Some(p) = self.have.get(&block) {
            self.used.insert(block);
            return Ok(p);
        }
        if !self.need.contains(&block) {
            self.need.push(block);
        }
        Err(Stop::Later)
    }

    /// Asks for all of them before it gives up, so that the headset is asked once.
    fn pages(&mut self, blocks: &[u32]) -> Look<Vec<&'a Page>> {
        let all: Vec<_> = blocks.iter().map(|b| self.page(*b)).collect();
        all.into_iter().collect()
    }

    /// The block that holds it, its place there, and its size.
    fn inode_at(&mut self, number: u32) -> Look<(u32, usize, usize)> {
        let top = &self.page(0)?[1024..2048];
        if u16_at(top, 0x38) != 0xEF53 || u32_at(top, 0x18) != 2 {
            return bad("no file system that this program knows");
        }
        let (per_group, size, more) = (u32_at(top, 0x28), u16_at(top, 0x58), u32_at(top, 0x60));
        // Known: types in folders, a journal to replay, extents, 64 bits, groups together, encryption.
        if more & !0x1_02C6 != 0 || per_group == 0 || !(128..=BS).contains(&size) || BS % size != 0 {
            return bad(format!("a file system with other features ({more:#x})"));
        }
        let entry = if more & 0x80 != 0 { u16_at(top, 0xFE) } else { 32 };
        if !(32..=1024).contains(&entry) || BS % entry != 0 || number == 0 || number > u32_at(top, 0) {
            return bad("damaged file system");
        }
        let (group, n) = (((number - 1) / per_group) as usize, ((number - 1) % per_group) as usize);
        let g = self.page(1 + (group * entry / BS) as u32)?;
        let Some(table) = u32_at(g, group * entry % BS + 8).checked_add((n * size / BS) as u32) else { return bad("damaged file system") };
        Ok((table, n * size % BS, size))
    }

    fn inode(&mut self, number: u32) -> Look<Inode> {
        let (block, at, size) = self.inode_at(number)?;
        let i = &self.page(block)?[at..at + size];
        Ok(Inode {
            folder: u16_at(i, 0) & 0xF000 == 0x4000,
            size: u32_at(i, 4) as u64 | (u32_at(i, 108) as u64) << 32,
            notes: u32_at(i, 104),
            // The flag for a list of extents.
            map: if u32_at(i, 32) & 0x8_0000 != 0 { i[40..100].try_into().unwrap() } else { return bad("an old kind of block list") },
        })
    }

    fn extents(&mut self, node: &[u8], depth: usize, out: &mut Vec<u32>) -> Look<()> {
        let (count, level) = (u16_at(node, 2), u16_at(node, 6));
        if u16_at(node, 0) != 0xF30A || 12 + 12 * count > node.len() || depth > 5 {
            return bad("damaged block list");
        }
        for e in node[12..12 + 12 * count].chunks(12) {
            if level > 0 {
                let below = self.page(u32_at(e, 4))?;
                self.extents(below, depth + 1, out)?;
                continue;
            }
            let (from, len, first) = (u32_at(e, 0) as usize, u16_at(e, 4), u32_at(e, 8));
            // A hole, a part that was never written, or a number beyond 32 bits: none of them occurs here.
            if from != out.len() || len > 0x8000 || u16_at(e, 6) != 0 || out.len() + len > LARGEST || first.checked_add(len as u32).is_none_or(|end| end > FILES_END) {
                return bad("an unusual block list, or a very large file");
            }
            out.extend(first..first + len as u32);
        }
        Ok(())
    }

    fn blocks(&mut self, i: &Inode) -> Look<Vec<u32>> {
        let mut out = vec![];
        self.extents(&i.map, 0, &mut out)?;
        Ok(out)
    }

    /// The number behind a name. Names are compared as they are stored.
    fn entry(&mut self, folder: &Inode, name: &[u8]) -> Look<u32> {
        if !folder.folder {
            return bad("a file lies where a folder should be");
        }
        let list = self.blocks(folder)?;
        let mut all = vec![];
        for p in self.pages(&list)? {
            let mut at = 0;
            while at + 8 <= BS {
                let (number, len, n) = (u32_at(p, at), u16_at(p, at + 4), p[at + 6] as usize);
                if len < 8 || at + len > BS || 8 + n > len {
                    return bad("damaged folder");
                }
                if number != 0 && &p[at + 8..at + 8 + n] == name {
                    return Ok(number);
                }
                all.extend((number != 0).then_some(number));
                at += len;
            }
        }
        // Somebody with the key can read the names later. With these at hand, that person knows at once
        // where each file lies, and asks the headset's owner only once more.
        let mut tables = BTreeSet::new();
        for number in all {
            if let Ok((block, ..)) = self.inode_at(number) {
                tables.insert(block);
            }
        }
        for block in tables.into_iter().take(LARGEST).chain((folder.notes != 0).then_some(folder.notes)) {
            let _ = self.page(block);
        }
        bad("it is not there, or its name is encrypted in another way")
    }

    fn file(&mut self, path: &str, names: &BTreeMap<&str, Vec<u8>>) -> Look<Place> {
        let mut i = self.inode(2)?;
        let ends = path.match_indices('/').skip(1).map(|m| m.0).chain([path.len()]);
        for end in ends {
            let Some(name) = names.get(&path[..end]) else { return bad("this program does not know its stored name") };
            let number = self.entry(&i, name)?;
            i = self.inode(number)?;
        }
        if i.folder {
            return bad("a folder lies where a file should be");
        }
        let blocks = self.blocks(&i)?;
        if blocks.len() != i.size.div_ceil(BS as u64) as usize {
            return bad("damaged file system");
        }
        Ok(Place { size: i.size, blocks, notes: Some(i.notes).filter(|n| *n != 0) })
    }
}

pub(crate) fn names() -> (BTreeMap<&'static str, Vec<u8>>, Vec<u32>) {
    let (mut names, mut likely) = (BTreeMap::new(), vec![]);
    for l in NAMES.lines() {
        let mut w = l.split(' ');
        match w.next() {
            Some("name") => {
                let (path, name) = (w.next().unwrap_or_default(), w.next().and_then(hex::from));
                names.insert(path, name.expect("the built-in list is good"));
            }
            Some("likely") => likely.extend(w.map(|b| b.parse::<u32>().expect("the built-in list is good"))),
            _ => {}
        }
    }
    (names, likely)
}

/// Where these things lie in 0.98.35. Worth a try before anything is known.
pub fn likely() -> Vec<u32> {
    names().1
}

fn judge(r: &mut Reader, p: &Patch, place: &Result<Place, Stop>) -> Fit {
    let as_known = |page: &Page| [&p.old_sha, &p.new_sha].contains(&&sha(page));
    let block = match place {
        Ok(f) => match f.blocks.get(p.offset / BS) {
            Some(b) => *b,
            None => return Fit::No(format!("the file is shorter ({} bytes)", f.size)),
        },
        // Without a way to the file its usual place still tells something.
        Err(why) => {
            return match (r.have.get(&p.block), why) {
                (Some(page), _) if as_known(page) => {
                    r.used.insert(p.block);
                    Fit::Same
                }
                (_, Stop::Later) => Fit::Open,
                (_, Stop::Bad(why)) => Fit::No(why.clone()),
            }
        }
    };
    match r.page(block) {
        Err(Stop::Later) => Fit::Open,
        Err(Stop::Bad(why)) => Fit::No(why),
        Ok(page) if as_known(page) => if block == p.block { Fit::Same } else { Fit::Moved(block) },
        Ok(page) if p.units.iter().all(|u| page[u.at..u.at + 16] == u.old) => Fit::Near(block),
        Ok(_) => Fit::Other(block),
    }
}

/// Goes as far as these blocks allow.
pub fn find(table: &Table, have: &Blocks) -> Found {
    let (names, _) = names();
    let mut r = Reader { have, need: vec![], used: BTreeSet::new() };
    let wanted: Vec<&Patch> = table.0.iter().filter(|p| p.group != RETIRED).collect();
    let mut files: Vec<&str> = vec![PROP];
    for p in &wanted {
        let path = p.file.strip_prefix("/system").unwrap_or(&p.file);
        if !files.contains(&path) {
            files.push(path);
        }
    }
    let (mut places, mut fits) = (vec![], vec![]);
    for path in files {
        let place = r.file(path, &names);
        let mine: Vec<&&Patch> = wanted.iter().filter(|p| p.file.strip_prefix("/system") == Some(path)).collect();
        let all: Vec<Fit> = mine.iter().map(|p| judge(&mut r, p, &place)).collect();
        if let Ok(f) = &place {
            if let Some(n) = f.notes.filter(|_| all.iter().any(|x| *x != Fit::Same)) {
                let _ = r.page(n);
            }
            // Somebody has to find the new place by reading the program.
            if path == PROP || all.iter().any(|x| matches!(x, Fit::Near(_) | Fit::Other(_) | Fit::No(_))) {
                let _ = r.pages(&f.blocks);
            }
        }
        // Without a way to the list of properties, its usual place may still name the release.
        if path == PROP && matches!(place, Err(Stop::Bad(_))) {
            let _ = r.pages(&BUILD_PROP);
        }
        fits.extend(mine.iter().map(|p| p.name.clone()).zip(all));
        places.push((path.to_string(), place.map_err(|e| match e {
            Stop::Later => "not read yet".into(),
            Stop::Bad(why) => why,
        })));
    }
    let order = |n: &str| table.0.iter().position(|p| p.name == n);
    fits.sort_by_key(|f| order(&f.0));
    Found { files: places, fits, need: r.need, used: r.used }
}

/// A line of the readable list of properties.
pub fn property(have: &Blocks, found: &Found, key: &str) -> Option<String> {
    let blocks = found.files.iter().find(|f| f.0 == PROP).and_then(|f| f.1.as_ref().ok()).map_or(BUILD_PROP.to_vec(), |p| p.blocks.clone());
    let text: Vec<u8> = blocks.iter().filter_map(|b| have.get(b)).flatten().copied().collect();
    String::from_utf8_lossy(&text).lines().find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(|v| v.trim().chars().filter(|c| !c.is_control()).take(120).collect()))
}

/// For a person, and for whoever makes the port.
pub fn report(table: &Table, have: &Blocks) -> String {
    let found = find(table, have);
    let release = property(have, &found, "ro.build.fingerprint");
    let mut t = format!("release   {}\n\n", release.as_deref().unwrap_or("not found"));
    for (path, place) in &found.files {
        t += &match place {
            Ok(p) => format!("file      {path}: {} bytes, {} blocks from {}\n", p.size, p.blocks.len(), p.blocks.first().map_or("-".into(), u32::to_string)),
            Err(why) => format!("file      {path}: {why}\n"),
        };
    }
    t.push('\n');
    let fitting = release.as_deref().is_some_and(about::fits);
    for (name, fit) in &found.fits {
        let p = patch(table, name);
        t += &format!("{name:<9} {}\n", match fit {
            Fit::Same => "the same block at the same place".into(),
            Fit::Moved(b) => format!("the same block, now at {b} (0.98.35: {})", p.block),
            Fit::Near(b) => format!("block {b}: the pieces to change are the same, the rest of the block is not. Somebody has to read the code"),
            Fit::Other(b) => format!("block {b}: another content. The place has to be found anew"),
            Fit::No(why) => why.clone(),
            Fit::Open => "not read yet".into(),
        });
    }
    let (same, all) = (found.fits.iter().filter(|f| matches!(f.1, Fit::Same | Fit::Moved(_))).count(), found.fits.len());
    t += &format!("\n{same} of {all} changes find the very block that they were made for.\n");
    if !fitting && found.fits.iter().any(|f| patch(table, &f.0).group == NEEDS_KERNEL) {
        t += "The changes ROOT-1 to ROOT-3 also depend on the headset's kernel, which lies in another partition and is not read. They need more than this.\n";
    }
    t
}

fn patch<'a>(table: &'a Table, name: &str) -> &'a Patch {
    table.0.iter().find(|p| p.name == name).expect("made from this table")
}

/// The beginning of a patch table for that release. Only what can be told without a key.
pub fn draft(table: &Table, have: &Blocks) -> String {
    let found = find(table, have);
    let mut t = format!(
        "# DRAFT, never tried on a headset. Made by comparing blocks, not by reading the code.\n# {}\n",
        property(have, &found, "ro.build.fingerprint").unwrap_or("release not found".into())
    );
    for (name, fit) in &found.fits {
        let p = patch(table, name);
        let (block, note) = match fit {
            Fit::Same => (p.block, ""),
            Fit::Moved(b) => (*b, ""),
            Fit::Near(b) => (*b, "# The rest of this block is another one: read the code before you trust it.\n"),
            _ => (0, ""),
        };
        t.push('\n');
        if block == 0 || p.group == NEEDS_KERNEL && *fit != Fit::Same {
            t += &format!("# {name}: has to be made anew\n");
            continue;
        }
        let (mut old, mut new) = (have[&block], have[&block]);
        for u in &p.units {
            old[u.at..u.at + 16].copy_from_slice(&u.old);
            new[u.at..u.at + 16].copy_from_slice(&u.new);
        }
        let first = p.units.iter().flat_map(|u| (0..16).filter(|i| u.old[*i] != u.new[*i]).map(|i| u.at + i)).min().unwrap_or(0);
        let (parity, at) = parity_of(block, first);
        if p.group == NEEDS_KERNEL {
            t += "# Only right if the kernel is that of 0.98.35, too.\n";
        }
        t += &format!("{note}patch {name} {} {}\nfile {} {:#x}\nblock {block} {} {}\n", p.group, p.what, p.file, p.offset, sha(&old), sha(&new));
        for u in &p.units {
            t += &format!("unit {:#05x} {} {}\n", u.at, hex::to(&u.old), hex::to(&u.new));
        }
        t += &format!("parity {parity} {at:#05x} -\n");
    }
    t
}

/// The finished collection of one headset.
pub struct Collection {
    pub blocks: Blocks,
    /// What a person reads first. Without a serial number.
    pub text: String,
    /// Why something is missing.
    pub missing: Option<String>,
    /// Which system it is from, if it is not sure that the headset starts that one.
    guess: Option<Slot>,
}

const ABOUT: &str = "about.txt";
const DATA: &str = "blocks.bin";

impl Collection {
    /// `have`: also more than is needed. Only what the result rests on goes out, and what was asked for.
    pub fn new(table: &Table, have: &Blocks, asked: &[u32], system: &str, missing: Option<String>, guess: Option<Slot>) -> Collection {
        let found = find(table, have);
        let blocks: Blocks = have.iter().filter(|(b, _)| found.used.contains(b) || asked.contains(b)).map(|(b, p)| (*b, *p)).collect();
        let text = format!(
            "Collected by Phydre Unlock {} on {}, to make it fit another Lumin release.\n\n\
             This file holds {} blocks of 4096 bytes of the headset's system software, as Magic Leap shipped it: folders, the\n\
             readable list of versions, and the program files that are not the same as in 0.98.35. No serial number, no\n\
             account, nothing that you saved. The program files belong to Magic Leap: send this file to the person who makes\n\
             the port, and do not publish it.\n\n\
             system    {system}\n{}{}",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            blocks.len(),
            report(table, have),
            missing.as_ref().map_or(String::new(), |w| format!("\nNOT COMPLETE: {w}\n")),
        );
        Collection { blocks, text, missing, guess }
    }

    pub fn bytes(&self) -> Res<Vec<u8>> {
        let (mut data, mut records) = (vec![], vec![]);
        // 1 January 2026. The same content gives the same file.
        let time = [0, 0, 0x21, 0x5c];
        let all: Vec<u8> = self.blocks.iter().flat_map(|(b, p)| b.to_le_bytes().into_iter().chain(*p)).collect();
        zip::append(&mut data, &mut records, ABOUT, self.text.as_bytes(), time, 0o644, false);
        // Encrypted, so there is nothing to gain by packing most of it.
        zip::append(&mut data, &mut records, DATA, &all, time, 0o644, false);
        zip::finish(data, &records).map_err(|e| e.to_string())
    }

    /// Into a new file in this folder, which is made if it is not there.
    pub fn save(&self, table: &Table, folder: &Path) -> Res<PathBuf> {
        let release = property(&self.blocks, &find(table, &self.blocks), "ro.build.fingerprint");
        let part = release.as_deref().and_then(about::version).map_or("unknown".into(), |(v, b)| format!("{v}-{b}"));
        let part: String = part.chars().filter(|c| c.is_ascii_alphanumeric() || ".-".contains(*c)).take(60).collect();
        let part = part + self.guess.map_or(String::new(), |s| format!("-system-{}", s.letter())).as_str();
        let bytes = self.bytes()?;
        fs::create_dir_all(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
        for n in 1..1000 {
            let path = folder.join(if n == 1 { format!("phydre-files-{part}.zip") } else { format!("phydre-files-{part}-{n}.zip") });
            match files::private(&path).and_then(|mut f| f.write_all(&bytes).and_then(|_| f.sync_all())) {
                Ok(()) => return Ok(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
                Err(e) => return Err(format!("{}: {e}", path.display())),
            }
        }
        Err(format!("{}: too many files of this name", folder.display()))
    }
}

/// All of them, and what to tell about them.
pub fn save(all: &[Collection], table: &Table, folder: &Path) -> Res<String> {
    let files: Vec<PathBuf> = all.iter().map(|c| c.save(table, folder)).collect::<Res<_>>()?;
    Ok(crate::words::collected(&files, all.iter().find_map(|c| c.missing.as_deref())))
}

/// The folder for these files, beside the backups.
pub fn place(backups: &Path) -> PathBuf {
    backups.join("Files for developers")
}

/// Reads the blocks of a collection. It came from somebody else, so nothing in it is taken for granted.
pub fn open(path: &Path) -> Res<Blocks> {
    let no = |e: &dyn std::fmt::Display| format!("{}: {e}", path.display());
    let f = fs::File::open(path).map_err(|e| no(&e))?;
    let size = f.metadata().map_err(|e| no(&e))?.len();
    let z = zip::Archive::open(&f, size).map_err(|e| no(&e))?;
    let e = z.find(DATA).ok_or(no(&"not a file made by phydre collect"))?;
    let all = z.read(e, 64 << 20).map_err(|e| no(&e))?;
    let (each, rest) = all.as_chunks::<{ 4 + BS }>();
    let mut out = Blocks::new();
    for c in each {
        let block = u32_at(c, 0);
        if block >= FILES_END || out.insert(block, c[4..].try_into().unwrap()).is_some() {
            return Err(no(&"damaged"));
        }
    }
    if out.is_empty() || !rest.is_empty() { Err(no(&"damaged")) } else { Ok(out) }
}

/// A new image of the system partition that holds only these blocks, zeros elsewhere. It takes little
/// room where the disk allows files with gaps.
pub fn image(have: &Blocks, path: &Path) -> Res<()> {
    let no = |e: std::io::Error| files::not_made(&path.display().to_string(), e);
    let mut f = files::private(path).map_err(no)?;
    f.set_len(ALL_BLOCKS * BS as u64).map_err(no)?;
    for (b, p) in have {
        f.seek(SeekFrom::Start(*b as u64 * BS as u64)).and_then(|_| f.write_all(p)).map_err(no)?;
    }
    Ok(())
}

/// "5000", "5000-5010": what somebody who makes a port asks for besides.
pub fn asked(words: &[&str]) -> Res<Vec<u32>> {
    let mut all = BTreeSet::new();
    for w in words {
        let (a, b) = w.split_once('-').unwrap_or((w, w));
        let (Ok(a), Ok(b)) = (a.parse::<u32>(), b.parse::<u32>()) else { return Err(format!("{w}: not a block number, or two with a dash between them")) };
        if a > b || b >= FILES_END {
            return Err(format!("{w}: blocks go from 0 to {}", FILES_END - 1));
        }
        if (b - a) as usize >= MOST_ASKED || { all.extend(a..=b); all.len() > MOST_ASKED } {
            return Err(format!("at most {MOST_ASKED} blocks at once"));
        }
    }
    Ok(all.into_iter().collect())
}
