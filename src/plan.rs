//! Compares what was read with what is wanted, and makes the list of writes.
use crate::{
    capture::{System, Verity, NOTES},
    hex,
    job::{self, Job},
    sha,
    table::{max_units, Patch, Table, FEC_HEADER, IDENTITY},
    Page, Res, BS,
};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    Stock,
    Patched,
    /// The code is changed, its check bytes are not, or the other way round.
    Half,
}

/// The check bytes as they were before we touched them, by block. Kept per headset and system.
pub type Kept = BTreeMap<u32, [u8; 2]>;

#[derive(Clone)]
pub struct Write {
    pub block: u32,
    pub before: Page,
    pub after: Page,
    pub why: String,
}

/// Everything that one session changes, in the order of writing.
#[derive(Clone)]
pub struct Plan {
    pub system: System,
    pub notes: Verity,
    /// How strictly changed blocks are treated from now on. First when it allows them, last
    /// when it forbids them, so that the headset can start at any moment in between.
    pub mode: Option<u32>,
    pub writes: Vec<Write>,
    /// Also finishes or takes back something that was half done and is not part of the goal.
    pub more: bool,
}

fn flip(b: [u8; 2]) -> [u8; 2] {
    [!b[0], !b[1]]
}

fn parity_now(s: &System, p: &Patch) -> [u8; 2] {
    s.blocks[&p.parity_block][p.parity_at..p.parity_at + 2].try_into().unwrap()
}

/// Is the code changed? Are its check bytes?
fn look(s: &System, p: &Patch, kept: &Kept) -> Res<(bool, bool)> {
    let have = sha(&s.blocks[&p.block]);
    let code = if have == p.old_sha {
        false
    } else if have == p.new_sha {
        true
    } else {
        return Err(format!(
            "{}: block {} of {} is neither the shipped nor the patched one. \
             Another release or another tool's change; nothing will be written",
            p.name, p.block, p.file
        ));
    };
    let now = parity_now(s, p);
    let known = kept.get(&p.parity_block).copied().or(p.usual);
    let check = match known {
        Some(k) if now == k => false,
        Some(k) if now == flip(k) => true,
        Some(_) if kept.contains_key(&p.parity_block) => {
            return Err(format!("{}: the check bytes in block {} are not what this tool left there", p.name, p.parity_block))
        }
        // Not comparable with anything. They then belong to the code beside them.
        _ => code,
    };
    Ok((code, check))
}

pub fn state(s: &System, p: &Patch, kept: &Kept) -> Res<State> {
    Ok(match look(s, p, kept)? {
        (false, false) => State::Stock,
        (true, true) => State::Patched,
        _ => State::Half,
    })
}

/// Patches whose block hash matches neither the shipped nor the patched 0.98.35 block.
pub fn strangers<'a>(s: &System, table: &'a Table) -> Vec<&'a Patch> {
    table
        .0
        .iter()
        .filter(|p| {
            s.blocks.get(&p.block).is_none_or(|page| {
                let have = sha(page);
                have != p.old_sha && have != p.new_sha
            })
        })
        .collect()
}

/// Plain-English comparison of every known patch block against 0.98.35. Never writes or fails.
pub fn compare(s: &System, table: &Table) -> String {
    let total = table.0.len();
    let bad = strangers(s, table);
    if bad.is_empty() {
        return format!("all {total} checked blocks match 0.98.35");
    }
    let matched = total - bad.len();
    let list: Vec<String> = bad.iter().map(|p| format!("{} (block {})", p.name, p.block)).collect();
    format!("checksums differ from 0.98.35 in {} of {total} blocks ({matched} matched): {}", bad.len(), list.join(", "))
}

/// Same comparison with 16-hex SHA-256 prefixes of differing blocks for `journal.txt` and reports.
pub fn journal_compare(s: &System, table: &Table) -> String {
    let total = table.0.len();
    let bad = strangers(s, table);
    if bad.is_empty() {
        return format!("compare: all {total} blocks match 0.98.35");
    }
    let matched = total - bad.len();
    let list: Vec<String> = bad
        .iter()
        .map(|p| match s.blocks.get(&p.block) {
            Some(page) => format!("{}@{}={}", p.name, p.block, &sha(page)[..16]),
            None => format!("{}@{}=missing", p.name, p.block),
        })
        .collect();
    format!("compare: {matched}/{total} match 0.98.35, {} differ: {}", bad.len(), list.join(", "))
}

/// Writes that bring one group of patches to the wanted state. Empty: nothing to do.
pub fn group(s: &System, patches: &[&Patch], on: bool, kept: &mut Kept) -> Res<Vec<Write>> {
    let (mut code, mut check) = (vec![], vec![]);
    let order: Vec<&&Patch> = if on { patches.iter().collect() } else { patches.iter().rev().collect() };
    for p in order {
        let (is_code, is_check) = look(s, p, kept)?;
        let page = &s.blocks[&p.block];
        let verb = if on { "patched" } else { "back to stock" };
        if is_code != on {
            let after = if on { p.patched(page)? } else { p.stock(page)? };
            code.push(Write { block: p.block, before: *page, after, why: format!("{} {verb}: {}", p.name, p.file) });
        }
        let now = parity_now(s, p);
        kept.entry(p.parity_block).or_insert(if is_check { flip(now) } else { now });
        if is_check != on {
            let before = s.blocks[&p.parity_block];
            let mut after = before;
            after[p.parity_at..p.parity_at + 2].copy_from_slice(&flip(now));
            check.push(Write {
                block: p.parity_block,
                before,
                after,
                why: format!("{} check bytes at {:#x}: {} -> {}", p.name, p.parity_at, hex::to(&now), hex::to(&flip(now))),
            });
        }
    }
    // Until its check bytes are changed too, a changed block is silently corrected back.
    // So the code goes first and comes back last, and the check bytes switch it on and off.
    Ok(if on { [code, check] } else { [check, code] }.concat())
}

/// Rules for every write, whoever made the list. The program on the chip has the same ones.
pub fn verify(w: &[Write]) -> Res<()> {
    for (i, x) in w.iter().enumerate() {
        let units = (0..BS).step_by(16).filter(|&u| x.before[u..u + 16] != x.after[u..u + 16]).count();
        if units == 0 || units > max_units(x.block) || x.block >= FEC_HEADER - 9 || x.block == IDENTITY || w[..i].iter().any(|y| y.block == x.block) {
            return Err(format!("the write to block {} breaks a safety rule", x.block));
        }
    }
    Ok(())
}

pub fn patches<'a>(t: &'a Table, groups: &[&str]) -> Vec<&'a Patch> {
    t.0.iter().filter(|p| groups.contains(&p.group.as_str())).collect()
}

impl Plan {
    pub fn is_empty(&self) -> bool {
        self.mode.is_none() && self.writes.is_empty()
    }

    pub fn job(&self) -> Res<Job> {
        verify(&self.writes)?;
        // Only this proves that the notes were read at the places where Lumin reads them.
        if !self.system.runs(&self.notes) {
            return Err("the start-up notes do not belong to this system".into());
        }
        let first = self.system.slot.first();
        let mut changes: Vec<job::Change> =
            self.writes.iter().map(|w| job::Change { block: first + w.block, before: w.before, after: w.after }).collect();
        if let Some(m) = self.mode {
            if !matches!((self.notes.mode, m), (2, 1) | (1, 2)) {
                return Err(format!("no write for a change from {} to {m}", self.notes.mode));
            }
            let c = job::Change { block: NOTES, before: self.notes.page, after: self.notes.with_mode(m) };
            changes.insert(if m == 1 { 0 } else { changes.len() }, c);
        }
        let mut matches = vec![(first + IDENTITY, self.system.blocks[&IDENTITY])];
        // A change of the notes compares them anyway. Otherwise: no start since the read, please.
        if self.mode.is_none() {
            matches.push((NOTES, self.notes.page));
        }
        Ok(Job {
            // The program sends the finished blocks back, as a proof.
            reads: changes.iter().map(|c| c.block).collect(),
            matches,
            changes,
            // From here on the headset is as wanted, so it may start.
            end: job::End::Lumin,
        })
    }

    /// All the details, for the records and for whoever wants to see them.
    pub fn text(&self) -> String {
        let line = |a: &Page, b: &Page| format!("sum {} -> {}", &sha(a)[..16], &sha(b)[..16]);
        let mut t = format!("system partition {}, release {}\n", self.system.slot.letter().to_uppercase(), self.system.release().unwrap_or("not found".into()));
        let mut lines: Vec<String> = self.writes.iter().map(|w| format!("  block {:<8} {}\n                 {}\n", w.block, w.why, line(&w.before, &w.after))).collect();
        if let Some(m) = self.mode {
            let n = &self.notes;
            let l = format!(
                "  start-up notes {} changed system blocks (byte {:#x}: {} -> {m})\n                 {}\n",
                if m == 1 { "allow" } else { "forbid" },
                n.mode_at,
                n.mode,
                line(&n.page, &n.with_mode(m))
            );
            lines.insert(if m == 1 { 0 } else { lines.len() }, l);
        }
        t.extend(lines);
        t
    }
}
