//! The storage chip (UFS): switch it on, read, write and flush single blocks of 4096 bytes.
//!
//! The order of the register writes is a fact about this hardware. It was found by the ML1
//! community on real headsets, and chip-sim compares ours with that proven one.
use crate::hw::*;

const CAR: u32 = 0x0500_0000; // clocks and resets
const HC: u32 = 0x0245_0000; // storage controller
const AUX: u32 = 0x0246_0014;
const MPHY: [u32; 2] = [0x0247_0000, 0x0248_0000];
const PLL: [u32; 2] = [0x0250_0000, 0x0258_0000];
const LANE: [u32; 2] = [0x0256_0000, 0x0257_0000];
const MEMORY_ERRORS: u32 = 0x02c1_0000;

/// The controller sees the memory at another address than we do.
const DMA: u32 = 0x1000_0000;
const LIST: u32 = 0x4004_0000; // list of requests
const TASKS: u32 = 0x4004_0400; // list of management requests, unused but required
const REQ: u32 = 0x4004_0800; // request, answer at +0x200, data list at +0x400
/// Where a block arrives, and from where one is written.
pub const DATA: u32 = 0x4004_1000;
pub const BS: u32 = 4096;

/// A step that failed, and what the hardware said.
pub struct Fail {
    pub step: &'static str,
    pub code: u32,
    /// No answer at all. Nothing more may be sent then.
    pub silent: bool,
}
type Res<T> = Result<T, Fail>;

fn fail<T>(step: &'static str, code: u32) -> Res<T> {
    Err(Fail { step, code, silent: false })
}

fn clocks() -> Res<()> {
    let c = |at| CAR + at;
    if get(c(0x3f_0010)) & 1 << 31 == 0 {
        return fail("USB-CLOCK", 0);
    }
    change(c(0x42_0010), 1 << 24, 0);
    sleep(5);
    change(c(0x42_000c), 0x1f_ffff, 0x2_7d0c);
    change(c(0x42_000c), 0, 1 << 30);
    sleep(2);
    if !wait(10_000, || get(c(0x42_0010)) & 1 << 27 != 0) {
        return fail("CLOCK", get(c(0x42_0010)));
    }
    const PHY_CLOCKS: u32 = 0xe000_809b;
    for (at, clear, set) in [
        (0x8d_1000, 0, 1 | 1 << 31),
        (0x8d_3000, 0xe000_00ff, 1 << 29 | 0xe),
        (0x8d_3004, 0xe000_00ff, 0),
        (0x65_1000, 0, PHY_CLOCKS),
        (0x65_3000, 0xff, 4),
        (0x65_3004, 0xff, 0x4a),
        (0x65_0000, 0x1_0303, 0),
        (0xb0_000c, 1, 0),
        (0x8d_0000, 2, 0),
        (0x8d_0000, 1, 0),
    ] {
        change(c(at), clear, set);
        sleep(1);
    }
    change(0x0c36_00f4, 1, 0); // power gate
    // Resets of the shared high-speed lanes: all, then the clocks, the PLLs, our two lanes.
    change(c(0x4_0000), 1, 0);
    sleep(2);
    change(c(0x4_000c), 1, 0);
    sleep(2);
    for at in [0x5f_0000, 0x5f_0004, 0x5f_0008] {
        change(c(at), 0, 1 << 8);
    }
    sleep(2);
    change(c(0x4_0000), 1 << 7 | 1 << 15, 0);
    sleep(2);
    change(c(0x4_0000), 1 << 20 | 1 << 21, 0);
    sleep(10);
    Ok(())
}

fn lanes() {
    // Reading PLL 0 first, or at once, made the chip hang.
    sleep(20_000);
    for at in [PLL[1], AUX, LANE[0], LANE[1]] {
        get_far(at);
    }
    sleep(20_000);
    for l in LANE {
        change_far(l + 0x284, 7, 3);
    }
    for (p, a, b) in [(PLL[0], 0x0900_0199, 0x0901_01c4), (PLL[1], 0x0900_0118, 0x0901_011c)] {
        change_far(p, 0, 0x10);
        change_far(p + 4, 0, 0x8004);
        put_far(p + 0xc, a);
        put_far(p + 0xc, b);
    }
    for p in PLL {
        change_far(p, 1, 0);
        change_far(p, 6, 0);
        change_far(p + 4, 0, 1);
        sleep(200);
        change_far(p + 4, 1, 0);
        sleep(200);
        change_far(p, 0, 8);
        sleep(20);
        change_far(p + 4, 0, 0x3000);
        sleep(10);
        change_far(p + 4, 0x1000, 0);
        sleep(5);
        change_far(p + 4, 0x2000, 0);
    }
    sleep(20);
    let fuse = get(0x0382_04a0); // set in the factory for each chip
    let (a, b, c) = (fuse & 3, fuse >> 2 & 3, fuse >> 4 & 3);
    for l in LANE {
        change_far(l, 0x300_0000, a << 24);
        for (at, v) in [(0x80, 0x1108_1108), (0x84, 0x1108_1108), (0x88, 0x1108), (0x8c, 0xa_0000), (0x90, 0x0808_000f)] {
            put_far(l + at, v);
        }
        for _ in 0..8 {
            put_far(l + 0x14, 0x0901_0004);
        }
        put_far(l + 0x14, 0x0923_0000 | c | b << 1 | b << 3);
        put_far(l + 0x244, 0x22);
        put_far(l + 0x240, 2);
        change_far(l + 8, 0, 0x800);
    }
    for l in LANE {
        change_far(l + 0x284, 0x100, 0x200);
    }
}

/// Switches the storage chip off and on, so that it starts from a known state.
fn kick() {
    change_far(AUX, 1, 0);
    change_far(AUX, 2, 0);
    change(CAR + 0x65_4000, 0, 1);
    sleep(1000);
    change(CAR + 0x65_4000, 1, 0);
    sleep(1000);
    change_far(AUX, 0, 1);
    change_far(AUX, 0, 2);
    sleep(10_000);
}

/// A command to the link between controller and storage chip. 1 get, 2 set, 0x16 start.
fn link(cmd: u32, attr: u32, value: u32) -> Res<u32> {
    put_far(HC + 0x94, attr << 16);
    if cmd == 2 {
        put_far(HC + 0x98, 0);
        put_far(HC + 0x9c, value);
    }
    put_far(HC + 0x90, cmd);
    if !wait(500_000, || get_far(HC + 0x20) & 1 << 10 != 0) {
        return fail("LINK-SILENT", attr);
    }
    put_far(HC + 0x20, 1 << 10);
    if get_far(HC + 0x98) & 0xff != 0 {
        return fail("LINK-REFUSED", attr);
    }
    Ok(if cmd == 1 { get_far(HC + 0x9c) } else { 0 })
}

fn connect() -> Res<()> {
    change_far(HC + 0x34, 0, 1);
    if !wait(500_000, || get_far(HC + 0x34) & 1 != 0) {
        return fail("CONTROLLER", 0);
    }
    put_far(HC + 0xfc, 0x33);
    sleep(2000);
    for m in MPHY {
        change_far(m + 0x88, 0x3f << 24, 0xf << 24);
        change_far(m + 0x94, 0x3f3f, 0xf0f);
        change_far(m + 0x8c, 0xf << 24, 5 << 24);
        change_far(m + 0x98, 0xf << 16 | 7, 0xa << 16);
    }
    link(2, 0x155e, 0)?;
    link(2, 0xd084, 0)?;
    for m in MPHY {
        change_far(m + 0x184, 0, 1);
        sleep(10_000);
    }
    get_far(MPHY[1] + 0x184);
    let up = || matches!(get_far(HC + 0x30), 0xf | 0x10f);
    if !up() {
        // Whether it worked shows in the state, not in the answer.
        let _ = link(0x16, 0, 0);
    }
    if !wait(2_000_000, up) {
        return fail("NO-LINK", get_far(HC + 0x30));
    }
    for m in MPHY {
        change_far(m + 0x184, 0, 1 << 15);
    }
    let _ = link(1, 0x4020, 0);
    link(2, 0x4020, 1)?;
    let _ = link(1, 0x4020, 0);
    // Waiting times. The proven program goes on when one is refused, so this one does too.
    for (attr, v) in [(0xd041, 0x1fff), (0xd042, 0xffff), (0xd043, 0x7fff), (0x15b0, 0x1fff), (0x15b1, 0xffff), (0x15b2, 0x7fff)] {
        let _ = link(1, attr, 0);
        let _ = link(2, attr, v);
        let _ = link(1, attr, 0);
    }
    Ok(())
}

fn lists() -> Res<()> {
    for i in 0..0x200 {
        put(LIST + 4 * i, 0);
    }
    put_far(HC + 0x50, LIST - DMA);
    put_far(HC + 0x54, 0);
    put_far(HC + 0x70, TASKS - DMA);
    put_far(HC + 0x74, 0);
    change_far(HC + 0x80, 0, 1);
    change_far(HC + 0x60, 0, 1);
    if !wait(500_000, || get_far(HC + 0x30) & 6 == 6) {
        return fail("LISTS", get_far(HC + 0x30));
    }
    // The storage chip needs at least 64 us to wake up.
    let unit = link(1, 0x15aa, 0)? as usize;
    let count = link(1, 0x15a8, 0)?;
    let (Some(us), Some(need)) = ([0u32, 1, 4, 8, 16, 32, 100].get(unit), [0u32, 64, 16, 8, 4, 2, 1].get(unit)) else {
        return fail("WAKE-TIME", unit as u32);
    };
    if us.saturating_mul(count) < 64 {
        link(2, 0x15a8, *need)?;
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    None = 0,
    ToDisk = 1,
    FromDisk = 2,
}

/// Sends one request and waits for its answer. `size`: bytes at DATA that go along.
fn request(step: &'static str, head: &[(u32, u8)], way: Way, size: u32, us: u32) -> Res<()> {
    for i in 0..0x180 {
        put(REQ + 4 * i, 0);
    }
    for (at, v) in head {
        put_byte(REQ + at, *v);
    }
    if size > 0 {
        put(REQ + 12, size.to_be());
        put(REQ + 0x400, DATA - DMA);
        put(REQ + 0x40c, size - 1);
    }
    let table = if size > 0 { 256 << 16 | 1 } else { 0 };
    for (i, v) in [1 << 28 | (way as u32) << 25, 0, 0xf, 0, REQ - DMA, 0, 0x80_0080, table].into_iter().enumerate() {
        put(LIST + 4 * i as u32, v);
    }
    put_far(HC + 0x58, 1);
    if !wait(us, || get_far(HC + 0x58) & 1 == 0) {
        return Err(Fail { step, code: get_far(HC + 0x20), silent: true });
    }
    let code = get(LIST + 8) & 0xff;
    if code != 0 {
        return fail(step, 0x100 | code);
    }
    // The answer must be the one to this kind of request.
    let kind = byte(REQ + 0x200);
    let want = head.first().map_or(0, |h| h.1) | 0x20;
    if kind != want {
        return fail(step, 0x200 | kind as u32);
    }
    Ok(())
}

/// A disk command. `Ok(false)`: the disk refused it, details in the answer.
fn disk(step: &'static str, op: u8, extra: u8, block: u32, count: u8, way: Way, size: u32) -> Res<()> {
    let b = block.to_be_bytes();
    let flags = [0, 0x20, 0x40][way as usize];
    request(
        step,
        &[(0, 1), (1, flags), (16, op), (17, extra), (18, b[0]), (19, b[1]), (20, b[2]), (21, b[3]), (24, count)],
        way,
        size,
        2_000_000,
    )?;
    match byte(REQ + 0x207) {
        0 => Ok(()),
        // Refused: sense key, code, detail.
        s => fail(step, (s as u32) << 24 | (byte(REQ + 0x224) as u32) << 16 | (byte(REQ + 0x22e) as u32) << 8 | byte(REQ + 0x22f) as u32),
    }
}

fn clear_data() {
    for i in 0..BS / 4 {
        put(DATA + 4 * i, 0);
    }
}

/// Brings one block to DATA.
pub fn read(block: u32) -> Res<()> {
    clear_data();
    disk("READ", 0x28, 0, block, 1, Way::FromDisk, BS)
}
/// Writes DATA. The disk must not answer before the block is really stored.
pub fn write(block: u32) -> Res<()> {
    disk("WRITE", 0x2a, 8, block, 1, Way::ToDisk, BS)
}
pub fn flush(block: u32) -> Res<()> {
    disk("FLUSH", 0x35, 0, block, 1, Way::None, 0)
}

/// Everything from cold to a storage chip that answers. Returns its last block.
pub fn start() -> Res<u32> {
    clocks()?;
    lanes();
    kick();
    connect()?;
    lists()?;
    request("HELLO", &[(0, 0), (3, 0x11)], Way::None, 0, 500_000)?;
    put_far(MEMORY_ERRORS, 1 << 6); // an old error of the USB part; new ones would stay visible
    put_far(HC + 0x20, !0);
    // "Get ready", and ask until it is.
    const FLAG: &str = "GET-READY";
    request(FLAG, &[(0, 0x16), (5, 0x81), (12, 6), (13, 1)], Way::None, 0, 2_000_000)?;
    let begin = now();
    loop {
        sleep(5000);
        request(FLAG, &[(0, 0x16), (5, 1), (12, 5), (13, 1)], Way::None, 0, 2_000_000)?;
        if byte(REQ + 0x217) & 1 == 0 {
            break;
        }
        if now().wrapping_sub(begin) > 4_000_000 {
            return fail(FLAG, 0);
        }
    }
    let size = || {
        clear_data();
        disk("SIZE", 0x25, 0, 0, 0, Way::FromDisk, 8)
    };
    // The first command after a start is always refused once.
    match size() {
        Err(f) if !f.silent && f.code >> 24 == 2 => {
            sleep(5000);
            size()?
        }
        r => r?,
    }
    let (last, bs) = (u32::from_be(get(DATA)), u32::from_be(get(DATA + 4)));
    if bs != BS {
        return fail("BLOCK-SIZE", bs);
    }
    Ok(last)
}
