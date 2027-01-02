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
    /// Which system partition it started last. Its place is only certain if this is the sum of a
    /// signature that is there, see `System::runs`.
    pub last: [u8; 32],
    /// White space before `last` that does not belong to it.
    pub blanks: usize,
}

const NOT_YET: &str = "Lumin has not written its boot verification settings yet. Start the headset once normally, wait for the first screen, and try again";

/// Worked out from the start-up program of 0.98.35, never seen on a headset.
pub const SLIPS: &str = "Lumin cannot keep its boot verification settings on this headset: it forgets them at every start, because of one byte in the signature of its system. After an unlock it would restart for ever";

/// What C's `isspace` takes for white space.
fn blank(b: u8) -> bool {
    matches!(b, b' ' | 9..=13)
}

/// Lumin's `init` looks for a note with `fscanf("%63s %u\n")`. That `\n` skips any white space, not only
/// the end of the line, so a value begins at the first other byte. `init` itself writes none there, but
/// leaves some behind when the sum of a signature begins with it, see `System::slips`.
///
/// So white space is taken before that one value, which the caller compares with the signature, and after
/// both notes that count, where it cannot move them. Anywhere else nothing explains or proves it.
pub fn verity(page: &Page) -> Res<Verity> {
    if page[..4] != 0x0156_4C54u32.to_le_bytes() {
        return Err(NOT_YET.into());
    }
    let (mut p, mut state, mut last) = (4, vec![], vec![]);
    while let Some(nl) = page[p..(p + 80).min(BS)].iter().position(|&b| b == b'\n').map(|i| p + i) {
        let w: Vec<&[u8]> = page[p..nl].split(|b| blank(*b)).filter(|w| !w.is_empty()).collect();
        let [tag, len] = w[..] else { break };
        let Some(len) = std::str::from_utf8(len).ok().and_then(|l| l.parse::<usize>().ok()) else { break };
        if tag == b"eod" || tag.len() > 63 || !tag.iter().all(u8::is_ascii_graphic) {
            break;
        }
        let blanks = page[nl + 1..].iter().take_while(|b| blank(**b)).count();
        let at = nl + 1 + blanks;
        if len > BS - at {
            return Err("the boot verification settings are damaged".into());
        }
        match &page[p..nl] {
            b"verity_lastsig_system 32" => last.push((at, blanks)),
            _ if blanks > 0 && (state.is_empty() || last.is_empty()) => {
                return Err("the boot verification settings cannot be read reliably".into());
            }
            b"verity_state_system 12" => state.push(at),
            _ => {}
        }
        p = at + len;
    }
    let ([at], [(sum, blanks)]) = (&state[..], &last[..]) else { return Err(NOT_YET.into()) };
    let word = |i: usize| u32::from_le_bytes(page[at + i..at + i + 4].try_into().unwrap());
    if word(0) != 0x83C0_AE9D || word(4) != 1 || word(8) > 2 {
        return Err("the boot verification settings have an unknown format".into());
    }
    Ok(Verity { page: *page, mode: word(8), mode_at: at + 8, last: page[*sum..sum + 32].try_into().unwrap(), blanks: *blanks })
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
        self.sum() == v.last
    }

    fn sum(&self) -> [u8; 32] {
        sha_raw(&self.blocks[&table::IDENTITY][8..264])
    }

    /// It started last, but the sum of its signature begins with white space. Lumin skips that when it
    /// looks for its note, so it finds something else, takes the system for a new one at every start,
    /// writes the sum again further on, and forbids changed blocks again. With a changed block such a
    /// headset would restart for ever, whatever was written into the notes.
    pub fn slips(&self, v: &Verity) -> bool {
        let sum = self.sum();
        let n = sum.iter().take_while(|b| blank(**b)).count();
        n > 0 && v.last.starts_with(&sum[n..])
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
