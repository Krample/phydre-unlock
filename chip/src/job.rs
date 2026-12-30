//! The job: what to read, or what to change. It lies behind the program in the same file.
//!
//! All numbers are little endian, all block numbers count from the start of the disk.
//!
//!   0  "ML1J"   4 version 1   8 length of the whole job   12 CRC-32 of everything from 16 on
//!  16  number of blocks to read   20 of blocks that must match   24 of changes
//!  28 what to do when all of it was done: 0 stop, 1 back into recovery mode, 2 start normally,
//!     3 wait for one more job on the same connection
//!  then the blocks to read, 4 bytes each
//!  then the blocks that must match: number, SHA-256
//!  then the changes: number, count of pieces, SHA-256 before, SHA-256 after,
//!       and for each piece its place in the block (4 bytes) and 16 bytes to XOR into it
//!
//! A change is its own undo, and it can hardly do harm by mistake: the block must have the
//! first sum before it is touched, and the second sum before it is written.
use crate::{hw::{byte, get, put}, start, ufs::BS};

const AT: u32 = 0x4002_8000;
const ROOM: u32 = 0x8000;
/// The second job always comes in this size, zeros behind it. No multiple of a USB packet, so its
/// end is plain to see.
const LETTER: u32 = 0x7ff0;

/// The partitions this program knows, by first and last block. Nothing else is ever touched.
pub const NOTES: (u32, u32) = (0x44_A841, 0x44_AA40);
pub const SYSTEMS: [(u32, u32); 2] = [(0xDD41, 0x20_DD40), (0x20_DD41, 0x40_DD40)];
/// In a system partition: its signed table, and the first block that may hold a header of the
/// error correction. A wrong header there stops the headset from starting.
const SIGNED_TABLE: u32 = 2_080_693;
const HEADERS: u32 = 2_097_142;
/// In the partition with the start-up notes: the block with the one byte that matters.
const NOTES_BLOCK: u32 = NOTES.0 + 4;

pub const MAX_READS: u32 = 96;
pub const MAX_CHANGES: u32 = 48;

pub struct Job {
    pub reads: u32,
    pub matches: u32,
    pub changes: u32,
    pub end: u32,
    pub sum: u32,
    bound: u32,
}

#[derive(Clone, Copy)]
pub struct Change {
    pub block: u32,
    pub pieces: u32,
    at: u32,
}

pub fn crc32(from: u32, len: u32) -> u32 {
    let mut c = !0u32;
    for i in 0..len {
        c ^= byte(from + i) as u32;
        for _ in 0..8 {
            c = c >> 1 ^ 0xEDB8_8320 & (c & 1).wrapping_neg();
        }
    }
    !c
}

pub fn system_of(block: u32) -> Option<(u32, u32)> {
    SYSTEMS.into_iter().find(|s| s.0 <= block && block <= s.1)
}

impl Change {
    /// Address of the 32 bytes that the block must have before or after.
    pub fn sum(&self, after: bool) -> u32 {
        self.at + 8 + 32 * after as u32
    }
    /// Place in the block, and address of the 16 bytes.
    pub fn piece(&self, i: u32) -> (u32, u32) {
        let p = self.at + 72 + 20 * i;
        (get(p), p + 4)
    }
    fn size(&self) -> u32 {
        72 + 20 * self.pieces
    }

    fn allowed(&self) -> bool {
        let mut last = None;
        for i in 0..self.pieces {
            let (at, x) = self.piece(i);
            let zero = (0..16).all(|j| byte(x + j) == 0);
            if at % 16 != 0 || at >= BS || last.is_some_and(|l| at <= l) || zero {
                return false;
            }
            last = Some(at);
        }
        if self.block == NOTES_BLOCK {
            // One byte, between 1 (allow changes) and 2 (as shipped).
            let x = self.piece(0).1;
            return self.pieces == 1
                && (0..16).filter(|&j| byte(x + j) != 0).count() == 1
                && (0..16).any(|j| byte(x + j) == 3);
        }
        system_of(self.block).is_some_and(|s| {
            let rel = self.block - s.0;
            rel != SIGNED_TABLE && rel < HEADERS
        })
    }
}

/// Waits for the second job. It is checked like the first one, by `Job::load`.
pub fn receive() -> bool {
    // Half a job must never look like the old one.
    put(AT, 0);
    start::usb_receive(AT as usize, LETTER)
}

impl Job {
    /// Err: which rule is broken.
    pub fn load() -> Result<Job, u32> {
        let len = get(AT + 8);
        if get(AT) != u32::from_le_bytes(*b"ML1J") || get(AT + 4) != 1 || !(32..=ROOM).contains(&len) || len % 4 != 0 {
            return Err(1);
        }
        let sum = crc32(AT + 16, len - 16);
        if sum != get(AT + 12) {
            return Err(2);
        }
        let j = Job { reads: get(AT + 16), matches: get(AT + 20), changes: get(AT + 24), end: get(AT + 28), sum, bound: AT + len };
        if j.reads > MAX_READS || j.changes > MAX_CHANGES || j.matches > 8 || j.end > 3 || j.reads + j.changes == 0 {
            return Err(3);
        }
        for i in 0..j.reads {
            let b = j.read(i);
            if system_of(b).is_none() && !(NOTES.0..=NOTES.1).contains(&b) {
                return Err(4);
            }
        }
        j.check_changes()?;
        Ok(j)
    }

    pub fn read(&self, i: u32) -> u32 {
        get(AT + 32 + 4 * i)
    }
    /// Block number, and address of its sum.
    pub fn matching(&self, i: u32) -> (u32, u32) {
        let p = AT + 32 + 4 * self.reads + 36 * i;
        (get(p), p + 4)
    }

    fn next(&self, at: u32) -> Result<Change, u32> {
        if at + 72 > self.bound {
            return Err(5);
        }
        let c = Change { block: get(at), pieces: get(at + 4), at };
        if c.pieces == 0 || c.pieces > 32 || at + c.size() > self.bound {
            return Err(5);
        }
        Ok(c)
    }

    /// Only after `load` has walked over all of them.
    pub fn change(&self, n: u32) -> Change {
        let mut at = AT + 32 + 4 * self.reads + 36 * self.matches;
        for _ in 0..n {
            at += 72 + 20 * get(at + 4);
        }
        Change { block: get(at), pieces: get(at + 4), at }
    }

    fn check_changes(&self) -> Result<(), u32> {
        let mut at = AT + 32 + 4 * self.reads + 36 * self.matches;
        let mut system = None;
        for n in 0..self.changes {
            let c = self.next(at)?;
            if !c.allowed() {
                return Err(6);
            }
            if (0..n).any(|m| self.change(m).block == c.block) {
                return Err(7);
            }
            if let Some(s) = system_of(c.block) {
                if system.is_some_and(|o| o != s) {
                    return Err(8);
                }
                system = Some(s);
            }
            at += c.size();
        }
        if at != self.bound {
            return Err(5);
        }
        // Changes to a system partition are made for exactly one, known by its signed table.
        if let Some(s) = system {
            if !(0..self.matches).any(|i| self.matching(i).0 == s.0 + SIGNED_TABLE) {
                return Err(9);
            }
        }
        Ok(())
    }
}
