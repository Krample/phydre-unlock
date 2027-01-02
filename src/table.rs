//! The patch table: what changes, where, and how to recognise it.
//!
//! The blocks are stored encrypted, but the encryption gives the same bytes on every headset
//! with the same release. So the table can name the finished 16-byte pieces, and nobody needs
//! a key or a firmware file.
use crate::{hex, sha, Page, Res, BS};

/// Blocks covered by error correction, and its layout (Linux dm-verity-fec, RS(255,253)).
const COVERED: u32 = 2_080_701;
const ROUNDS: u32 = 8225;
/// The header of the error correction. Changing it stops the headset from starting.
pub const FEC_HEADER: u32 = 2_097_151;
/// Holds the signed table of the system partition. Read and compared, never written.
pub const IDENTITY: u32 = 2_080_693;
/// Could hold a second error correction header. Must not.
pub const SCAN: std::ops::RangeInclusive<u32> = 2_097_142..=2_097_150;
/// The release name lies here in readable form.
pub const BUILD_PROP: [u32; 2] = [175_183, 175_184];
/// Changed pieces of 16 bytes in one block. The one exception is a whole script (ROOT-4).
pub fn max_units(block: u32) -> usize {
    if block == 27_538 { 17 } else { 4 }
}

#[derive(Clone)]
pub struct Unit {
    pub at: usize,
    pub old: [u8; 16],
    pub new: [u8; 16],
}

#[derive(Clone)]
pub struct Patch {
    pub name: String,
    pub group: String,
    pub what: String,
    pub file: String,
    /// Where the change lies in that file.
    pub offset: usize,
    pub block: u32,
    pub old_sha: String,
    pub new_sha: String,
    pub units: Vec<Unit>,
    pub parity_block: u32,
    pub parity_at: usize,
    pub usual: Option<[u8; 2]>,
}

#[derive(Clone)]
pub struct Table(pub Vec<Patch>);

/// Where the two check bytes of a changed byte lie.
pub fn parity_of(block: u32, byte: usize) -> (u32, usize) {
    let pos = ((block % ROUNDS) as usize * BS + byte) * 2;
    (COVERED + (pos / BS) as u32, pos % BS)
}

impl Patch {
    fn swap(&self, page: &Page, to_new: bool) -> Res<Page> {
        let mut p = *page;
        for u in &self.units {
            let (from, to) = if to_new { (&u.old, &u.new) } else { (&u.new, &u.old) };
            if &p[u.at..u.at + 16] != from {
                return Err(format!("{}: block {} does not hold the expected bytes", self.name, self.block));
            }
            p[u.at..u.at + 16].copy_from_slice(to);
        }
        let want = if to_new { &self.new_sha } else { &self.old_sha };
        if &sha(&p) != want {
            return Err(format!("{}: the changed block {} is not the tested one", self.name, self.block));
        }
        Ok(p)
    }

    pub fn patched(&self, stock: &Page) -> Res<Page> {
        self.swap(stock, true)
    }

    pub fn stock(&self, patched: &Page) -> Res<Page> {
        self.swap(patched, false)
    }
}

impl Table {
    pub fn load() -> Table {
        Table::parse(include_str!("../data/patches-0.98.35.txt")).expect("the built-in table is good")
    }

    pub fn parse(text: &str) -> Res<Table> {
        let mut all: Vec<Patch> = vec![];
        for (n, line) in text.lines().enumerate() {
            let bad = || format!("patch table, line {}: {line}", n + 1);
            let w: Vec<&str> = line.split_whitespace().collect();
            if w.is_empty() || w[0].starts_with('#') {
                continue;
            }
            if w[0] == "patch" && w.len() > 3 {
                all.push(Patch {
                    name: w[1].into(),
                    group: w[2].into(),
                    what: w[3..].join(" "),
                    file: String::new(),
                    offset: 0,
                    block: 0,
                    old_sha: String::new(),
                    new_sha: String::new(),
                    units: vec![],
                    parity_block: 0,
                    parity_at: 0,
                    usual: None,
                });
                continue;
            }
            let p = all.last_mut().ok_or_else(bad)?;
            let at = |s: &str| usize::from_str_radix(s.trim_start_matches("0x"), 16).map_err(|_| bad());
            match (w[0], w.len()) {
                ("file", 3) => (p.file, p.offset) = (w[1].into(), at(w[2])?),
                ("block", 4) => {
                    p.block = w[1].parse().map_err(|_| bad())?;
                    p.old_sha = w[2].into();
                    p.new_sha = w[3].into();
                }
                ("unit", 4) => {
                    let get = |s: &str| hex::from(s).and_then(|v| v.try_into().ok()).ok_or_else(bad);
                    p.units.push(Unit { at: at(w[1])?, old: get(w[2])?, new: get(w[3])? });
                }
                ("parity", 4) => {
                    p.parity_block = w[1].parse().map_err(|_| bad())?;
                    p.parity_at = at(w[2])?;
                    if w[3] != "-" {
                        p.usual = Some(hex::from(w[3]).and_then(|v| v.try_into().ok()).ok_or_else(bad)?);
                    }
                }
                _ => return Err(bad()),
            }
        }
        let t = Table(all);
        t.check()?;
        Ok(t)
    }

    /// Rules that hold for every write, whatever the table says.
    fn check(&self) -> Res<()> {
        let mut seen = std::collections::HashSet::new();
        for p in &self.0 {
            let no = |why: &str| Err(format!("patch table, {}: {why}", p.name));
            if p.block >= COVERED || p.block == IDENTITY || BUILD_PROP.contains(&p.block) {
                return no("block out of bounds");
            }
            if p.units.is_empty() || p.units.len() > max_units(p.block) {
                return no("too many changed pieces");
            }
            if p.units.iter().any(|u| u.at % 16 != 0 || u.at >= BS || u.old == u.new) {
                return no("bad piece");
            }
            let u = p.units.iter().min_by_key(|u| u.at).unwrap();
            let first = u.at + (0..16).find(|&i| u.old[i] != u.new[i]).unwrap();
            if parity_of(p.block, first) != (p.parity_block, p.parity_at) {
                return no("the check bytes lie somewhere else");
            }
            if p.parity_block >= *SCAN.start() || !seen.insert(p.block) || !seen.insert(p.parity_block) {
                return no("two patches share a block");
            }
        }
        Ok(())
    }

    /// Everything one read session has to bring back.
    pub fn read_list(&self) -> Vec<u32> {
        let mut v: Vec<u32> = self.0.iter().flat_map(|p| [p.block, p.parity_block]).collect();
        v.push(IDENTITY);
        v.extend(BUILD_PROP);
        v.extend(SCAN);
        v.sort();
        v
    }

    #[cfg(test)]
    pub fn get(&self, name: &str) -> &Patch {
        self.0.iter().find(|p| p.name == name).unwrap_or_else(|| panic!("no patch {name}"))
    }
}
