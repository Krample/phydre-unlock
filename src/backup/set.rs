//! The files in a backup: `data.cpio` (contents), `data.meta` (`ls -dlnZ`), `data.sha1`, and
//! `SHA256SUMS` over them. A restore writes the same with the files that it is about to replace.
use super::{private, text};
use crate::Res;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{BufReader, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, PartialEq)]
pub struct Meta {
    pub kind: char,
    pub mode: u32,
    pub uid: u32,
    pub gid: u32,
    pub label: String,
}

#[derive(Clone, Debug)]
pub struct Entry {
    pub meta: Meta,
    pub sha1: Option<String>,
}

pub type Tree = BTreeMap<String, Entry>;

pub struct Set {
    pub dir: PathBuf,
    pub tree: Tree,
    /// Path to (offset, length, mtime) inside data.cpio.
    pub content: BTreeMap<String, (u64, u64, u32)>,
    /// Files that changed while the backup was made, so their copy may be inconsistent.
    pub changed: Vec<String>,
    /// Lines about files whose names we do not hand to a root shell. Never restored.
    pub odd: Vec<String>,
}

/// Names come from the headset and may hold any byte.
pub fn read_text(p: &Path) -> Res<String> {
    fs::read(p).map(|d| String::from_utf8_lossy(&d).into_owned()).map_err(text(p))
}

/// A path we are willing to hand to a root shell. Everything in a real backup of 7,222 entries
/// passes.
pub fn safe_path(p: &str) -> bool {
    (p == "data" || p == "persist" || p.starts_with("data/") || p.starts_with("persist/"))
        && p.len() < 1024
        && p.bytes().all(|b| (0x20..0x7f).contains(&b) && !b"'\"\\`$".contains(&b))
        && p.split('/').all(|c| !c.is_empty() && c != "." && c != ".." && !c.starts_with('-') && c.len() < 240)
        && p.trim() == p
}

fn mode_bits(s: &str) -> Option<u32> {
    let b = s.as_bytes();
    if b.len() != 10 {
        return None;
    }
    let mut m = 0;
    for i in 0..9 {
        let c = b[i + 1];
        let special = [(2, b's', b'S', 0o4000), (5, b's', b'S', 0o2000), (8, b't', b'T', 0o1000)];
        let bit = 1 << (8 - i);
        if c == b"rwxrwxrwx"[i] {
            m |= bit;
        } else if let Some(&(_, x, _, v)) = special.iter().find(|s| s.0 == i && (c == s.1 || c == s.2)) {
            m |= v | if c == x { bit } else { 0 };
        } else if c != b'-' {
            return None;
        }
    }
    Some(m)
}

/// `drwxrwx--x 32 1000   1000   u:object_r:system_data_file:s0    4096 1999-12-31 22:59 data`
fn meta_line(l: &str) -> Option<(String, Meta)> {
    let (mut rest, mut f) = (l, Vec::new());
    while f.len() < 8 {
        let (a, b) = rest.split_once(' ')?;
        f.push(a);
        // Exactly one blank before the name, so a name may start anywhere after it.
        rest = if f.len() < 8 { b.trim_start() } else { b };
    }
    let kind = f[0].chars().next()?;
    let name = if kind == 'l' { rest.split(" -> ").next().unwrap_or(rest) } else { rest };
    let label = f[4].to_string();
    if !label.bytes().all(|b| b.is_ascii_alphanumeric() || b":_,.-".contains(&b)) || !safe_path(name) {
        return None;
    }
    Some((name.to_string(), Meta { kind, mode: mode_bits(f[0])?, uid: f[2].parse().ok()?, gid: f[3].parse().ok()?, label }))
}

/// Every entry, and the lines that we do not take: a new line in a file's name gives such ones too.
pub fn parse_meta(text: &str) -> Res<(BTreeMap<String, Meta>, Vec<String>)> {
    let (mut out, mut odd) = (BTreeMap::new(), vec![]);
    for l in text.lines().filter(|l| !l.is_empty()) {
        match meta_line(l) {
            Some((name, m)) => {
                if out.insert(name.clone(), m).is_some() {
                    return Err(format!("listed twice: {name}"));
                }
            }
            None => odd.push(l.to_string()),
        }
    }
    Ok((out, odd))
}

pub fn parse_sha1(text: &str) -> BTreeMap<String, String> {
    text.lines().filter_map(|l| l.split_once("  ")).filter(|(h, _)| h.len() == 40).map(|(h, n)| (n.to_string(), h.to_string())).collect()
}

pub fn tree(meta: &str, sha1: &str) -> Res<(Tree, Vec<String>)> {
    let mut h = parse_sha1(sha1);
    let (all, odd) = parse_meta(meta)?;
    let all = all.into_iter().map(|(n, m)| {
        let s = h.remove(&n);
        (n, Entry { meta: m, sha1: s })
    });
    Ok((all.collect(), odd))
}

/// The head of one entry in the archive ("newc"), with its name; the reader then stands at the
/// content.
pub struct Head {
    pub name: String,
    pub is_file: bool,
    pub size: u64,
    pub mtime: u32,
    /// Bytes from the head to the content.
    pub skip: u64,
}

impl Head {
    pub fn read(r: &mut impl Read) -> Res<Head> {
        let e = |e: std::io::Error| format!("the archive is cut short: {e}");
        let mut h = [0u8; 110];
        r.read_exact(&mut h).map_err(e)?;
        let field = |i: usize| std::str::from_utf8(&h[6 + i * 8..14 + i * 8]).ok().and_then(|s| u64::from_str_radix(s, 16).ok()).ok_or("the archive is damaged");
        let (mode, mtime, size, len) = (field(1)?, field(5)?, field(6)?, field(11)?);
        if &h[..6] != b"070701" || len == 0 || len > 4096 {
            return Err("the archive is damaged".into());
        }
        let skip = (110 + len).next_multiple_of(4);
        let mut name = vec![0u8; (skip - 110) as usize];
        r.read_exact(&mut name).map_err(e)?;
        name.truncate(len as usize - 1);
        Ok(Head { name: String::from_utf8_lossy(&name).into_owned(), is_file: mode & 0o170000 == 0o100000, size, mtime: mtime as u32, skip })
    }
}

/// Where each file's content lies in the archive.
fn index(path: &Path) -> Res<BTreeMap<String, (u64, u64, u32)>> {
    let mut r = BufReader::new(File::open(path).map_err(text(path))?);
    let (mut at, mut out) = (0u64, BTreeMap::new());
    loop {
        let h = Head::read(&mut r)?;
        if h.name == "TRAILER!!!" {
            return Ok(out);
        }
        let body = at + h.skip;
        if h.is_file {
            out.insert(h.name, (body, h.size, h.mtime));
        }
        let next = (body + h.size).next_multiple_of(4);
        r.seek_relative((next - body) as i64).map_err(text(path))?;
        at = next;
    }
}

pub struct CpioWriter<W: Write> {
    w: W,
    ino: u32,
}

impl<W: Write> CpioWriter<W> {
    pub fn new(w: W) -> Self { CpioWriter { w, ino: 1 } }
    pub fn file(&mut self, name: &str, mtime: u32, size: u64, body: &mut dyn Read) -> Res<()> {
        self.header(name, 0o100600, mtime, size)?;
        let n = std::io::copy(&mut body.take(size), &mut self.w).map_err(|e| e.to_string())?;
        if n != size {
            return Err(format!("{name}: {n} of {size} bytes"));
        }
        self.pad(size)
    }
    pub fn header(&mut self, name: &str, mode: u32, mtime: u32, size: u64) -> Res<()> {
        let size = u32::try_from(size).map_err(|_| format!("{name}: too large for cpio"))?;
        let mut h = b"070701".to_vec();
        for x in [self.ino, mode, 0, 0, 1, mtime, size, 0, 0, 0, 0, name.len() as u32 + 1, 0] {
            h.extend(format!("{x:08x}").bytes());
        }
        self.ino += 1;
        h.extend(name.bytes().chain([0]));
        let n = h.len() as u64;
        self.w.write_all(&h).map_err(|e| e.to_string())?;
        self.pad(n)
    }
    fn pad(&mut self, n: u64) -> Res<()> { self.w.write_all(&[0; 3][..(n.next_multiple_of(4) - n) as usize]).map_err(|e| e.to_string()) }
    pub fn finish(mut self) -> Res<()> {
        self.header("TRAILER!!!", 0, 0, 0)?;
        self.w.flush().map_err(|e| e.to_string())
    }
}

pub fn sha256_file(p: &Path) -> Res<String> {
    let mut h = Sha256::new();
    std::io::copy(&mut File::open(p).map_err(text(p))?, &mut h).map_err(|e| e.to_string())?;
    Ok(crate::hex::to(&h.finalize()))
}

pub fn write_sums(dir: &Path, files: &[&str]) -> Res<()> {
    let mut s = String::new();
    for f in files {
        s += &format!("{}  {f}\n", sha256_file(&dir.join(f))?);
    }
    private(&dir.join("SHA256SUMS"))?.write_all(s.as_bytes()).map_err(|e| e.to_string())
}

impl Set {
    /// Checks SHA256SUMS first; nothing from a damaged set is used.
    pub fn open(dir: &Path) -> Res<Set> {
        let read = |f: &str| read_text(&dir.join(f));
        let sums = read("SHA256SUMS")?;
        let mut seen = Vec::new();
        for l in sums.lines() {
            let (h, f) = l.split_once("  ").ok_or("bad line in SHA256SUMS")?;
            if f.contains('/') || sha256_file(&dir.join(f))? != h {
                return Err(format!("{f} does not match SHA256SUMS: the backup set is damaged"));
            }
            seen.push(f);
        }
        for need in ["data.cpio", "data.meta", "data.sha1"] {
            if !seen.contains(&need) {
                return Err(format!("{need} is not in SHA256SUMS"));
            }
        }
        let (tree, odd) = tree(&read("data.meta")?, &read("data.sha1")?)?;
        let content = index(&dir.join("data.cpio"))?;
        let changed = read("data.differences").unwrap_or_default().lines().filter_map(|l| l.split_once('\t')).map(|(_, n)| n.to_string()).collect();
        Ok(Set { dir: dir.into(), tree, content, changed, odd })
    }

    pub fn body(&self, name: &str) -> Res<(File, u64, u32)> {
        let &(at, len, mtime) = self.content.get(name).ok_or_else(|| format!("no content in the backup for {name}"))?;
        let mut f = File::open(self.dir.join("data.cpio")).map_err(|e| e.to_string())?;
        f.seek(SeekFrom::Start(at)).map_err(|e| e.to_string())?;
        Ok((f, len, mtime))
    }

    pub fn body_sha1(&self, name: &str) -> Res<String> {
        let (f, len, _) = self.body(name)?;
        hash(f.take(len))
    }
}

pub fn hash(mut r: impl Read) -> Res<String> {
    let mut s = sha1::Sha1::new();
    std::io::copy(&mut r, &mut s).map_err(|e| e.to_string())?;
    Ok(crate::hex::to(&s.finalize()))
}

pub fn mode_text(kind: char, m: u32) -> String {
    let mut s: Vec<char> = (0..9).map(|i| if m & (1 << (8 - i)) != 0 { b"rwxrwxrwx"[i] as char } else { '-' }).collect();
    for (i, bit, x, no) in [(2, 0o4000, 's', 'S'), (5, 0o2000, 's', 'S'), (8, 0o1000, 't', 'T')] {
        if m & bit != 0 {
            s[i] = if s[i] == 'x' { x } else { no };
        }
    }
    std::iter::once(kind).chain(s).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_units_listing() {
        let t = "drwxrwx--x 32 1000   1000   u:object_r:system_data_file:s0                   4096 1999-12-31 22:59 data\n\
                 drwxrws--- 2 1002 3008 u:object_r:bluetooth_data_file:s0 4096 1999-12-31 22:59 data/misc\n\
                 -rw------- 1 0 0 u:object_r:app_data_file:s0:c513,c768 5 1999-12-31 22:59 data/a b {1}\n\
                 lrwxrwxrwx 1 0 0 u:object_r:system_data_file:s0 9 1999-12-31 22:59 data/l -> /system/x\n";
        let (m, odd) = parse_meta(t).unwrap();
        assert!(odd.is_empty());
        assert_eq!((m["data"].mode, m["data/misc"].mode, m["data/a b {1}"].mode), (0o771, 0o2770, 0o600));
        assert_eq!((m["data/l"].kind, m["data"].uid, m["data/misc"].gid), ('l', 1000, 3008));
        assert!(m["data/a b {1}"].label.ends_with("c513,c768"));
        for bad in ["-rw------- 1 0 0 u:o:x:s0 5 1999-12-31 22:59 data/../etc/x", "-rw------- 1 0 0 u:o:x:s0 5 1999-12-31 22:59 system/x", "garbage"] {
            let (m, odd) = parse_meta(bad).unwrap();
            assert!(m.is_empty() && odd == [bad], "{bad}");
        }
        assert!(parse_meta(&t.repeat(2)).is_err(), "a forged second line about the same file");
    }

    /// ML1_BACKUP_SET=<the files of a real backup>. Prints no names.
    #[test]
    fn reads_a_real_backup() {
        let Some(p) = std::env::var_os("ML1_BACKUP_SET") else { return eprintln!("skipped: ML1_BACKUP_SET is not set") };
        let s = Set::open(Path::new(&p)).unwrap();
        let files = || s.tree.iter().filter(|(p, e)| e.meta.kind == '-' && !s.changed.contains(p));
        assert!(s.odd.is_empty() && files().count() > 1000);
        assert!(files().all(|(p, e)| Some(s.body_sha1(p).unwrap()) == e.sha1));
        eprintln!("{} entries, {} files equal their sums", s.tree.len(), files().count());
    }

    #[test]
    fn mode_text_round_trips() {
        for m in 0..0o10000 {
            assert_eq!(mode_bits(&mode_text('-', m)), Some(m));
        }
    }

    #[test]
    fn only_safe_paths() {
        for ok in ["data", "persist/wearable_cal/a", "data/user/1/a b/{x}+y"] { assert!(safe_path(ok)) }
        for bad in ["", "/data", "data/", "data//x", "data/../x", "data/a'b", "data/$x", "data/a\tb", "data/-rf", "data/x ", "database/x", "dev/block/sda1"] { assert!(!safe_path(bad), "{bad}") }
    }
}
