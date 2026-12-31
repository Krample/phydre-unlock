//! Takes apart what the program on the chip sent back.
use crate::{job::crc32, sha, sha_raw, table, Page, Res, BS};
use std::collections::BTreeMap;

/// Block with the notes of Lumin's start-up program, in the partition MDA.
pub const NOTES: u32 = 0x44A845;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    A,
    B,
}

impl Slot {
    pub fn first(self) -> u32 {
        match self {
            Slot::A => 0xDD41,
            Slot::B => 0x20DD41,
        }
    }
    pub fn letter(self) -> &'static str {
        match self {
            Slot::A => "a",
            Slot::B => "b",
        }
    }
}

/// One block as the program sends it.
#[cfg(test)]
pub fn frame(lba: u32, page: &Page) -> Vec<u8> {
    [&b"UFEB"[..], &lba.to_le_bytes(), &(BS as u32).to_le_bytes(), &crc32(page).to_le_bytes(), page].concat()
}

/// The lines of the program. Blocks between them are left out.
pub fn lines(answer: &[u8]) -> Vec<String> {
    let mut v = vec![];
    let mut at = 0;
    while at < answer.len() {
        if answer[at..].starts_with(b"UFEB") {
            at += 16 + BS;
            continue;
        }
        let end = answer[at..].iter().position(|b| *b == b'\n').map_or(answer.len(), |i| at + i + 1);
        if let Some(l) = String::from_utf8_lossy(&answer[at..end]).trim().strip_prefix("ML1 ") {
            v.push(l.to_string());
        }
        at = end;
    }
    v
}

/// Blocks by their number on the disk. The answer must be whole and hold exactly these.
pub fn blocks(answer: &[u8], want: &[u32]) -> Res<BTreeMap<u32, Page>> {
    let mut out = BTreeMap::new();
    let mut at = 0;
    while at < answer.len() {
        if !answer[at..].starts_with(b"UFEB") {
            at += answer[at..].iter().position(|b| *b == b'\n').map_or(answer.len() - at, |i| i + 1);
            continue;
        }
        let Some(f) = answer.get(at..at + 16 + BS) else { return Err("the answer is cut off".into()) };
        let word = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
        let page: Page = f[16..].try_into().unwrap();
        if word(8) != BS as u32 || crc32(&page) != word(12) {
            return Err("a block arrived damaged".into());
        }
        if out.insert(word(4), page).is_some() {
            return Err(format!("block {} arrived twice", word(4)));
        }
        at += 16 + BS;
    }
    let want: std::collections::BTreeSet<u32> = want.iter().copied().collect();
    if !out.keys().eq(want.iter()) {
        return Err(format!("{} blocks were expected, {} arrived", want.len(), out.len()));
    }
    Ok(out)
}

/// What Lumin's start-up program noted about the system partition.
#[derive(Clone)]
pub struct Verity {
    pub page: Page,
    /// 0 stopped after an error, 1 only log, 2 restart on a changed block (as shipped)
    pub mode: u32,
    pub mode_at: usize,
    /// Which system partition it started last.
    pub last: [u8; 32],
}

const NOT_YET: &str = "Lumin has not written its boot verification settings yet. Start the headset once normally, wait for the first screen, and try again";

pub fn verity(page: &Page) -> Res<Verity> {
    if page[..4] != 0x0156_4C54u32.to_le_bytes() {
        return Err(NOT_YET.into());
    }
    let (mut p, mut state, mut last) = (4, vec![], None);
    while let Some(nl) = page[p..(p + 80).min(BS)].iter().position(|&b| b == b'\n').map(|i| p + i) {
        let line = String::from_utf8_lossy(&page[p..nl]).into_owned();
        let w: Vec<&str> = line.split_whitespace().collect();
        let Some(len) = (w.len() == 2 && w[0] != "eod").then(|| w[1].parse::<usize>().ok()).flatten() else { break };
        let at = nl + 1;
        if at + len > BS {
            return Err("the boot verification settings are damaged".into());
        }
        // The start-up program skips white space here, so the places would not be certain.
        if len > 0 && matches!(page[at], b' ' | 9..=13) {
            return Err("the boot verification settings cannot be read reliably".into());
        }
        match w[0] {
            "verity_state_system" if len == 12 => state.push(at),
            "verity_lastsig_system" if len == 32 => last = Some(page[at..at + 32].try_into().unwrap()),
            _ => {}
        }
        p = at + len;
    }
    let ([at], Some(last)) = (&state[..], last) else { return Err(NOT_YET.into()) };
    let word = |i: usize| u32::from_le_bytes(page[at + i..at + i + 4].try_into().unwrap());
    if word(0) != 0x83C0_AE9D || word(4) != 1 || word(8) > 2 {
        return Err("the boot verification settings have an unknown format".into());
    }
    Ok(Verity { page: *page, mode: word(8), mode_at: at + 8, last })
}

impl Verity {
    pub fn with_mode(&self, mode: u32) -> Page {
        let mut p = self.page;
        p[self.mode_at..self.mode_at + 4].copy_from_slice(&mode.to_le_bytes());
        p
    }
}

/// One system partition, as read.
#[derive(Clone)]
pub struct System {
    pub slot: Slot,
    /// By their number inside the partition.
    pub blocks: BTreeMap<u32, Page>,
}

const SALT: &str = "aee087a5be3b982978c923f566a94613496b417f2af592639bc80d141e34dfe7";

impl System {
    /// The signed table must describe this very layout, and no second correction header may exist.
    pub fn check(&self) -> Res<()> {
        let id = &self.blocks[&table::IDENTITY];
        let len = u32::from_le_bytes(id[264..268].try_into().unwrap()) as usize;
        if id[..4] != [0x01, 0xB0, 0x01, 0xB0] || len == 0 || 268 + len > BS {
            return Err("the signed table of the system partition is not where it should be".into());
        }
        let text = String::from_utf8_lossy(&id[268..268 + len]).into_owned();
        let w: Vec<&str> = text.trim_end_matches('\0').split_whitespace().collect();
        if w.len() < 10 || w[3..6] != ["4096", "4096", "2064436"] || w[7] != "sha256" || w[9] != SALT {
            return Err("this system partition has another layout than the tested ones".into());
        }
        let magic = [0xFECF_ECFEu32.to_le_bytes(), 0xFECF_ECFEu32.to_be_bytes()];
        for b in table::SCAN {
            let p = &self.blocks[&b];
            if magic.iter().any(|m| &p[..4] == m || &p[BS - 64..BS - 60] == m) {
                return Err(format!("unexpected error correction header in block {b}"));
            }
        }
        Ok(())
    }

    /// Non-sensitive summary of the dm-verity table and release for `journal.txt` / reports.
    /// Never fails or panics on malformed or incomplete blocks and never logs raw table text or root digests.
    pub fn layout_summary(&self, runs: bool) -> String {
        let clean = |s: &str, max: usize| -> String {
            s.chars().filter(|c| c.is_ascii_graphic() || *c == ' ').take(max).collect()
        };
        let slot = self.slot.letter();
        let runs = if runs { "yes" } else { "no" };
        let release = self.release().map_or_else(|| "not found".into(), |r| clean(&r, 120));
        let Some(id) = self.blocks.get(&table::IDENTITY) else {
            return format!("layout {slot}: runs {runs}, table missing, identity missing, release {release}");
        };
        let id_hash = sha(id);
        let id_hex = &id_hash[..16];
        let len = u32::from_le_bytes(id[264..268].try_into().unwrap()) as usize;
        if id[..4] != [0x01, 0xB0, 0x01, 0xB0] || len == 0 || 268 + len > BS {
            return format!("layout {slot}: runs {runs}, table missing, identity {id_hex}, release {release}");
        }
        let text = String::from_utf8_lossy(&id[268..268 + len]);
        let w: Vec<&str> = text.trim_end_matches('\0').split_whitespace().collect();
        if w.len() < 10 {
            return format!("layout {slot}: runs {runs}, table short ({} fields), identity {id_hex}, release {release}", w.len());
        }
        let blocks = format!("{}/{}/{}", clean(w[3], 16), clean(w[4], 16), clean(w[5], 16));
        let hash = clean(w[7], 16);
        let salt = if w[9] == SALT { "matches" } else { "differs" };
        format!("layout {slot}: runs {runs}, table present, blocks {blocks}, hash {hash}, salt {salt}, identity {id_hex}, release {release}")
    }

    /// Is this the system that the headset really starts? A change to the other one has no effect.
    pub fn runs(&self, v: &Verity) -> bool {
        sha_raw(&self.blocks[&table::IDENTITY][8..264]) == v.last
    }

    pub fn release(&self) -> Option<String> {
        self.property("ro.build.fingerprint=")
    }

    /// The name of the product.
    pub fn model(&self) -> Option<String> {
        self.property("ro.product.model=")
    }

    fn property(&self, key: &str) -> Option<String> {
        let text: Vec<u8> = table::BUILD_PROP.iter().filter_map(|b| self.blocks.get(b)).flatten().copied().collect();
        let at = text.windows(key.len()).position(|w| w == key.as_bytes())? + key.len();
        let end = text[at..].iter().position(|&b| b == b'\n' || b == 0)? + at;
        Some(String::from_utf8_lossy(&text[at..end]).into_owned())
    }

    pub fn fingerprint(&self) -> String {
        sha(&self.blocks[&table::IDENTITY])
    }
}
