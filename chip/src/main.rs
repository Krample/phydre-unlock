//! The program that runs on the headset's chip in recovery mode, before any Lumin code.
//!
//! It does one job (job.rs), or two on the same connection, tells about it over USB, and stops.
//! It reads and changes single blocks in three partitions, and has no code for anything else: not
//! for the chip's own boot storage, not for user data, not for erasing.
//!
//! Order of a job with changes:
//!   1. read every block concerned, twice; all of them must be as expected
//!   2. write one block, flush it, read it back, compare; then the next one
//!   3. read all of them once more
//! If the disk refuses something in between, the blocks changed so far are put back.
//! If the disk stops answering, the program stops too.
//!
//! Only after a job that was done completely may it restart the headset, if the job says so. After
//! any trouble it stays where it is, dark, until somebody holds Power.
//!
//! The usual way is one connection: a job that reads, then the program waits, then the job that
//! changes. So the headset cannot start in between. If no second job comes, or not all of it, it
//! goes back into recovery mode.
#![no_std]
#![no_main]

mod hw;
mod job;
mod sha;
mod start;
mod ufs;

use hw::{byte, change, get, put, put_byte, sleep};
use job::{Change, Job};
use ufs::{Fail, BS, DATA};

/// 64 KB before the storage controller's lists. Text and blocks leave from here.
const OUT: u32 = 0x4003_0000;
/// Block of 4096 bytes and 16 bytes of header. The chip took 13 transfers in one run and
/// stopped at the 14th. So blocks travel by fifteen, together with the text around them: as many
/// as fit into the 64 KB that one transfer may span.
const FRAME: u32 = 16 + BS;
const FRAMES: u32 = 15;
/// A block as it was before we changed it. Behind DATA.
const OLD: u32 = 0x4004_3000;

/// What is waiting to be sent, all at once: text, blocks, and text behind them.
struct Text {
    len: u32,
    /// Text may grow up to here.
    end: u32,
}
/// Room for text before the blocks, and again behind them.
const ROOM: u32 = 0x400;
const _: () = assert!(2 * ROOM + FRAMES * FRAME <= 0x1_0000);
impl Text {
    const fn new() -> Text {
        Text { len: 0, end: ROOM }
    }
    fn str(&mut self, t: &str) -> &mut Self {
        for b in t.bytes() {
            if self.len < self.end {
                put_byte(OUT + self.len, b);
                self.len += 1;
            }
        }
        self
    }
    fn hex(&mut self, v: u32) -> &mut Self {
        self.str(" ");
        for i in (0..8).rev() {
            let d = (v >> (4 * i) & 15) as u8;
            let c = [if d < 10 { b'0' + d } else { b'a' + d - 10 }];
            self.str(core::str::from_utf8(&c).unwrap_or("?"));
        }
        self
    }
    /// One line "ML1 word number".
    fn line(&mut self, word: &str, v: u32) {
        if self.len + 0x80 > self.end {
            self.send();
        }
        self.str("ML1 ").str(word).hex(v).str("\r\n");
    }
    /// False: the computer did not take it.
    fn send(&mut self) -> bool {
        let taken = self.len == 0 || start::usb_send(OUT as usize, self.len as usize);
        *self = Text::new();
        taken
    }
    fn fail(&mut self, f: &Fail) {
        self.str("ML1 FAIL ").str(f.step).hex(f.code).str(if f.silent { " silent\r\n" } else { "\r\n" });
    }
}

fn copy(from: u32, to: u32) {
    for i in (0..BS).step_by(4) {
        put(to + i, get(from + i));
    }
}

/// The partition table must be whole, and the partitions must lie where they always do.
fn check_partitions(last_block: u32) -> Result<(), Fail> {
    let bad = |code| Err(Fail { step: "PARTITIONS", code, silent: false });
    let long = |at: u32| if get(DATA + at + 4) == 0 { get(DATA + at) } else { !0 };
    ufs::read(1)?;
    if get(DATA) != u32::from_le_bytes(*b"EFI ") || get(DATA + 4) != u32::from_le_bytes(*b"PART") {
        return bad(1);
    }
    let (size, sum) = (get(DATA + 12), get(DATA + 16));
    put(DATA + 16, 0);
    if !(92..=BS).contains(&size) || job::crc32(DATA, size) != sum {
        return bad(2);
    }
    let (first, count, entry, all) = (long(72), get(DATA + 80), get(DATA + 84), get(DATA + 88));
    let blocks = (count.min(256) * 128).div_ceil(BS);
    if long(24) != 1 || entry != 128 || !(1..=256).contains(&count) || first < 2 || first > last_block - blocks {
        return bad(3);
    }
    let wanted = [("APP", job::SYSTEMS[0]), ("APP_b", job::SYSTEMS[1]), ("MDA", job::NOTES)];
    let mut found = [0u32; 3];
    // The sum covers all entries together, so they are collected first.
    for b in 0..blocks {
        ufs::read(first + b)?;
        copy(DATA, OUT + b * BS);
    }
    if job::crc32(OUT, count * 128) != all {
        return bad(4);
    }
    for i in 0..count {
        let e = OUT + 128 * i;
        for ((name, range), n) in wanted.iter().zip(&mut found) {
            let mut same = (0..16).any(|j| byte(e + j) != 0);
            for j in 0..36 {
                let c = name.as_bytes().get(j as usize).copied().unwrap_or(0);
                same &= byte(e + 56 + 2 * j) == c && byte(e + 57 + 2 * j) == 0;
                if c == 0 {
                    break;
                }
            }
            if same {
                let here = get(e + 32) == range.0 && get(e + 36) == 0 && get(e + 40) == range.1 && get(e + 44) == 0;
                *n += if here { 1 } else { 100 };
            }
        }
    }
    if found != [1; 3] {
        return bad(5);
    }
    Ok(())
}

/// Puts the blocks behind the text that waits. The last ones are not sent yet, so that the last
/// line can go with them.
fn send_blocks(j: &Job, t: &mut Text) -> Result<(), Fail> {
    for i in 0..j.reads {
        ufs::read(j.read(i))?;
        // A block begins at a whole word. The computer skips empty lines.
        while t.len % 4 != 0 {
            t.str("\n");
        }
        let f = OUT + t.len;
        copy(DATA, f + 16);
        for (k, v) in [u32::from_le_bytes(*b"UFEB"), j.read(i), BS, job::crc32(f + 16, BS)].into_iter().enumerate() {
            put(f + 4 * k as u32, v);
        }
        t.len += FRAME;
        t.end = t.len + ROOM;
        if (i + 1) % FRAMES == 0 && i + 1 < j.reads {
            t.send();
        }
    }
    Ok(())
}

fn flip(c: &Change) {
    for i in 0..c.pieces {
        let (at, x) = c.piece(i);
        for k in (0..16).step_by(4) {
            put(DATA + at + k, get(DATA + at + k) ^ get(x + k));
        }
    }
}

fn unexpected(step: &'static str, block: u32) -> Fail {
    Fail { step, code: block, silent: false }
}

/// Reads the block. True: it already is as wanted. False: it is as before.
fn already(c: &Change) -> Result<bool, Fail> {
    ufs::read(c.block)?;
    let sum = sha::of(DATA);
    match (sha::same(&sum, c.sum(false)), sha::same(&sum, c.sum(true))) {
        (true, false) => Ok(false),
        (false, true) => Ok(true),
        _ => Err(unexpected("UNEXPECTED", c.block)),
    }
}

/// Writes DATA, and makes sure that it arrived.
fn store(block: u32, sum: u32) -> Result<(), Fail> {
    if !sha::same(&sha::of(DATA), sum) {
        return Err(unexpected("NOT-PLANNED", block));
    }
    ufs::write(block)?;
    ufs::flush(block)?;
    ufs::read(block)?;
    if !sha::same(&sha::of(DATA), sum) {
        return Err(unexpected("NOT-STORED", block));
    }
    Ok(())
}

/// Names the changes before number `n` that stay.
fn left(j: &Job, n: u32, done: u64, t: &mut Text) {
    for i in (0..n).filter(|i| done >> i & 1 != 0) {
        t.line("LEFT", j.change(i).block);
    }
}

/// Puts back the changes before number `n`, last one first.
///
/// Stops at the first one that cannot be put back. The byte that allows changes comes first in
/// a job, so it goes back last, and never while a changed system block stays: such a headset
/// would restart for ever.
fn put_back(j: &Job, n: u32, done: u64, t: &mut Text) {
    for i in (0..n).rev().filter(|i| done >> i & 1 != 0) {
        let c = j.change(i);
        let r = already(&c).and_then(|is| {
            if is {
                flip(&c);
                store(c.block, c.sum(false))?;
            }
            Ok(())
        });
        if let Err(f) = r {
            t.fail(&f);
            return left(j, i + 1, done, t);
        }
        t.line("PUT-BACK", c.block);
    }
}

/// One change. `Some`: it failed and the block is as before. `Err`: nobody knows, or it is
/// known to be wrong; then the other blocks must stay as they are.
fn make_change(c: &Change, t: &mut Text) -> Result<Option<Fail>, Fail> {
    match already(c) {
        Ok(false) => {}
        Ok(true) => return Err(unexpected("UNSTABLE", c.block)),
        Err(f) if f.silent => return Err(f),
        Err(f) => return Ok(Some(f)),
    }
    copy(DATA, OLD);
    flip(c);
    let Err(f) = store(c.block, c.sum(true)) else { return Ok(None) };
    if f.silent {
        return Err(f);
    }
    t.fail(&f);
    copy(OLD, DATA);
    store(c.block, c.sum(false))?;
    t.line("PUT-BACK", c.block);
    Ok(Some(f))
}

fn make_changes(j: &Job, t: &mut Text) -> Result<(), Fail> {
    let mut todo = 0u64;
    for round in 0..2 {
        for i in 0..j.matches {
            let (block, sum) = j.matching(i);
            ufs::read(block)?;
            if !sha::same(&sha::of(DATA), sum) {
                return Err(unexpected("OTHER-HEADSET", block));
            }
        }
        for i in 0..j.changes {
            let c = j.change(i);
            let open = !already(&c)?;
            if round == 1 && (todo >> i & 1 != 0) != open {
                return Err(unexpected("UNSTABLE", c.block));
            }
            todo |= (open as u64) << i;
        }
    }
    t.line("CHECKED", j.changes);
    // Nobody listens any more: then better nothing is changed.
    if !t.send() {
        return Err(unexpected("USB", 0));
    }
    for i in (0..j.changes).filter(|i| todo >> i & 1 != 0) {
        match make_change(&j.change(i), t) {
            Ok(None) => {}
            Ok(Some(f)) => {
                put_back(j, i, todo, t);
                return Err(f);
            }
            Err(f) => {
                left(j, i + 1, todo, t);
                return Err(f);
            }
        }
    }
    // From here on an error means: written, but not confirmed a second time.
    t.line("WRITTEN", todo.count_ones());
    for i in 0..j.changes {
        let c = j.change(i);
        if !already(&c)? {
            return Err(unexpected("LOST", c.block));
        }
    }
    t.line("CONFIRMED", j.changes);
    Ok(())
}

/// `last`: the last block of the disk, once that is known. Then the storage chip is running.
fn run(t: &mut Text, last: &mut Option<u32>) -> Result<Job, Fail> {
    let j = Job::load().map_err(|rule| unexpected("JOB", rule))?;
    let first = last.is_none();
    let end = match *last {
        Some(l) => l,
        None => ufs::start()?,
    };
    *last = Some(end);
    // Collects in the same memory as the text, so nothing may wait there.
    check_partitions(end)?;
    t.line("READY", end);
    if first {
        t.send();
    }
    if j.changes > 0 {
        make_changes(&j, t)?;
    }
    send_blocks(&j, t).map(|_| j)
}

/// Restarts the headset: into recovery mode, or normally.
///
/// The word keeps the reason for the last restart; Lumin's kernel and the boot loader write it
/// too. Bit 1 asks for recovery mode, 30 for fastboot, 31 for the recovery system.
fn restart(into_recovery: bool) {
    const REASON: u32 = 0x0c39_2000;
    const POWER: u32 = 0x0c36_0000;
    // The computer takes the last line before the connection goes.
    sleep(1_000_000);
    change(REASON, 1 << 31 | 1 << 30 | 1 << 1, (into_recovery as u32) << 1);
    if get(REASON) >> 1 & 1 == into_recovery as u32 {
        change(POWER, 0, 1 << 4);
    }
}

pub fn main() {
    start::usb_start();
    // The BootROM may still be sending the chip's number.
    sleep(200_000);
    let mut t = Text::new();
    t.line("START", 1);
    t.send();
    sleep(200_000);
    let mut last = None;
    for more in [true, false] {
        let j = match run(&mut t, &mut last) {
            Ok(j) => j,
            Err(f) => {
                t.fail(&f);
                t.line("STOP", 0);
                t.send();
                return;
            }
        };
        t.line("DONE", j.sum);
        let taken = t.send();
        match j.end {
            0 => return,
            3 if more && taken && job::receive() => {}
            end => return restart(end != 2),
        }
    }
}
