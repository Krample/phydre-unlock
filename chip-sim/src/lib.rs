//! An imitation of the headset's chip, just enough of it to run the real storage program:
//! the BootROM's USB functions, the clocks, the UFS storage controller and a disk.
//!
//! It is strict on purpose. A step that is missing, comes too early or uses a wrong address
//! ends in an error or in silence, as on the real chip. What it cannot know is timing and
//! analogue behaviour, so a pass here is necessary and not sufficient.
use std::{cell::RefCell, collections::{BTreeMap, HashMap, VecDeque}, rc::Rc};
use unicorn_engine::{Arch, ArmCpuModel, Mode, Prot, RegisterARM, RegisterARMCP, Unicorn};

pub const BLOCK: usize = 4096;
pub type Page = [u8; BLOCK];

/// First and last block of the partitions that matter, as on every headset seen.
pub const PARTITIONS: [(&str, u32, u32); 5] = [
    ("kernel-dtb", 0xDCB5, 0xDCFA),
    ("APP", 0xDD41, 0x20DD40),
    ("APP_b", 0x20DD41, 0x40DD40),
    ("MDA", 0x44A841, 0x44AA40),
    ("UDA", 0x44AA41, 0x1DCB7FA),
];
const DISK_BLOCKS: u32 = 0x1DCB800;

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut c, b| {
        c ^= *b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
        c
    })
}

/// Blocks 1 to 5 of a disk with the usual partitions.
pub fn partition_table(list: &[(&str, u32, u32)]) -> BTreeMap<u32, Page> {
    let mut entries = vec![0u8; 4 * BLOCK];
    for (i, (name, first, last)) in list.iter().enumerate() {
        let e = &mut entries[i * 128..][..128];
        e[..32].fill(0x11 + i as u8);
        e[32..40].copy_from_slice(&(*first as u64).to_le_bytes());
        e[40..48].copy_from_slice(&(*last as u64).to_le_bytes());
        for (j, c) in name.encode_utf16().enumerate() {
            e[56 + 2 * j..58 + 2 * j].copy_from_slice(&c.to_le_bytes());
        }
    }
    let mut h = [0u8; BLOCK];
    h[..8].copy_from_slice(b"EFI PART");
    for (at, v) in [(8, 0x10000u32), (12, 92), (80, 128), (84, 128), (88, crc32(&entries))] {
        h[at..at + 4].copy_from_slice(&v.to_le_bytes());
    }
    for (at, v) in [(24, 1u64), (32, DISK_BLOCKS as u64 - 1), (40, 6), (48, DISK_BLOCKS as u64 - 6), (72, 2)] {
        h[at..at + 8].copy_from_slice(&v.to_le_bytes());
    }
    let sum = crc32(&h[..92]);
    h[16..20].copy_from_slice(&sum.to_le_bytes());
    let mut out = BTreeMap::from([(1, h)]);
    for i in 0..4 {
        out.insert(2 + i as u32, entries[i * BLOCK..][..BLOCK].try_into().unwrap());
    }
    out
}

/// One command that reached the disk.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scsi {
    Capacity,
    Read(u32),
    Write(u32),
    Sync(u32),
}

/// What goes wrong at the n-th disk command (counted from 0).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// The disk says no; nothing is written.
    Error,
    /// The disk never answers; nothing is written.
    Silent,
    /// The disk says yes, but a wrong byte lands.
    Rot,
    /// The controller stops with an error code of its own.
    Host,
}

#[derive(Default)]
pub struct Report {
    /// Every USB transfer of the program, without the chip's own number.
    pub usb: Vec<Vec<u8>>,
    /// Writes to the hardware's registers, in order. Not the ones to the timer.
    pub registers: Vec<(u32, u32)>,
    pub scsi: Vec<Scsi>,
    /// Every request to the storage controller: its header, the request itself, its data list.
    pub requests: Vec<Vec<u8>>,
    pub errors: Vec<String>,
    /// The program came to its end, a loop that does nothing.
    pub finished: bool,
    /// It restarted the headset; `true`: into recovery mode.
    pub restarted: Option<bool>,
    pub clock_us: u32,
    /// How often it waited for a job, and how many transfers it had sent by then.
    pub waited: Vec<usize>,
}

/// What the computer sends to a program that waits.
#[derive(Clone, Debug)]
pub enum Letter {
    Whole(Vec<u8>),
    /// The same, but the hardware first calls without any news.
    Late(Vec<u8>),
    /// The connection goes when so much of it has arrived.
    Part(Vec<u8>),
    /// Nothing comes, and the hardware calls once without news.
    Lost,
}

impl Report {
    pub fn bytes(&self) -> Vec<u8> {
        self.usb.concat()
    }
}

#[derive(Default)]
struct Hw {
    regs: HashMap<u32, u32>,
    dme: HashMap<u16, u32>,
    disk: BTreeMap<u32, Page>,
    report: Report,
    faults: HashMap<usize, Fault>,
    linked: bool,
    flag_polls: u32,
    ready: bool,
    attention: bool,
    sent_id: bool,
    letters: VecDeque<Letter>,
    /// The USB transfer that runs: address and size. And what the next waits for it bring.
    running: Option<(u64, u64)>,
    turns: VecDeque<Turn>,
    sends: usize,
    late_sends: bool,
    lost_send: Option<usize>,
    /// Grows with everything the program does to the outside.
    activity: u64,
}

/// What one wait for USB news brings.
enum Turn {
    /// The BootROM says 8, and leaves the hardware's mark "somebody deals with it" as it is.
    NoNews,
    /// News, but not about our transfer.
    Other,
    Sent,
    Came(Vec<u8>),
    Fails(u32),
}

/// What the BootROM keeps about a transfer: size, and how many run.
const SIZE: u64 = 0x0d48_2404;
/// The USB hardware's register for the list of news.
const EVENTS: u32 = 0x0355_0020;

fn from_outside(at: u64, len: u64) -> bool {
    at < RAM || at + len > RAM + RAM_SIZE
}

impl Hw {
    fn turn(&mut self, uc: &mut Uc) -> u32 {
        let (at, len) = self.running.expect("a transfer runs");
        let over = |h: &mut Hw, uc: &mut Uc, size: usize| {
            h.running = None;
            uc.mem_write(SIZE, &[(size as u32).to_le_bytes(), [0; 4]].concat()).unwrap();
            0
        };
        match self.turns.pop_front() {
            Some(Turn::NoNews) => {
                *self.regs.entry(EVENTS).or_insert(0x4000_2000) |= 8;
                8
            }
            Some(Turn::Other) => 0,
            // Only now, so that the test sees it if the program changed the text in between.
            Some(Turn::Sent) => {
                let d = uc.mem_read_as_vec(at, len as usize).unwrap_or_default();
                self.report.usb.push(d);
                over(self, uc, len as usize)
            }
            Some(Turn::Came(d)) => {
                assert!(d.len() as u64 <= len, "the computer sends more than the program takes");
                uc.mem_write(at, &d).unwrap();
                let r = over(self, uc, d.len());
                match self.turns.pop_front() {
                    Some(Turn::Fails(why)) => why,
                    _ => r,
                }
            }
            // The BootROM forgets nothing here: size and count stay as they are.
            Some(Turn::Fails(why)) => {
                self.running = None;
                why
            }
            None => {
                self.wrong("waits for USB news that never come".into());
                3
            }
        }
    }
}

/// Why the headset restarted last. Survives the restart.
const REASON: u32 = 0x0c39_2000;
const UFS: u32 = 0x0245_0000;
const RAM: u64 = 0x4000_0000;
const RAM_SIZE: u64 = 0x5_0000;
const LOAD: u64 = 0x4002_0000;

pub struct Chip {
    pub disk: BTreeMap<u32, Page>,
    pub faults: HashMap<usize, Fault>,
    /// None left: nobody sends anything, and the waiting ends with an error.
    pub letters: VecDeque<Letter>,
    /// The hardware calls without news during every transfer to the computer.
    pub late_sends: bool,
    /// The computer does not take the transfer with this number, counted from 1.
    pub lost_send: Option<usize>,
}

type Uc<'a> = Unicorn<'a, ()>;

/// DMA sees the memory 0x1000_0000 lower than the processor does.
fn dma(at: u32, len: usize) -> Option<u64> {
    let cpu = at as u64 + 0x1000_0000;
    (cpu >= RAM && cpu + len as u64 <= RAM + RAM_SIZE).then_some(cpu)
}

impl Hw {
    fn wrong(&mut self, t: String) {
        if self.report.errors.len() < 50 {
            self.report.errors.push(t);
        }
    }

    fn read(&mut self, at: u32) -> u32 {
        let v = *self.regs.get(&at).unwrap_or(&0);
        match at {
            0x0c2e_0000 => {
                self.report.clock_us = self.report.clock_us.wrapping_add(7);
                self.report.clock_us
            }
            0x053f_0010 => v | 1 << 31,
            // The clock locks only when it was enabled and released.
            0x0542_0010 => {
                let on = self.regs.get(&0x0542_000c).unwrap_or(&0) & 1 << 30 != 0 && v & 1 << 24 == 0;
                v & !(1 << 27) | (on as u32) << 27
            }
            _ => v,
        }
    }

    fn uic(&mut self, cmd: u32) {
        let arg = self.regs.get(&(UFS + 0x94)).copied().unwrap_or(0);
        let attr = (arg >> 16) as u16;
        let clocks = self.regs.get(&(UFS + 0x34)).unwrap_or(&0) & 1 != 0;
        if !clocks {
            return self.wrong(format!("link command {cmd:#x} before the controller is on"));
        }
        self.regs.insert(UFS + 0x98, 0);
        match cmd {
            1 => {
                let v = self.dme.get(&attr).copied().unwrap_or(match attr { 0x15aa => 1, 0x15a8 => 10, _ => 0 });
                self.regs.insert(UFS + 0x9c, v);
            }
            2 => {
                let v = self.regs.get(&(UFS + 0x9c)).copied().unwrap_or(0);
                self.dme.insert(attr, v);
            }
            0x16 => {
                // Without these the real link does not come up.
                let need = [
                    (0x05b0_000c, 1, 0),
                    (0x0c36_00f4, 1, 0),
                    (0x058d_1000, 1, 1),
                    (0x058d_0000, 3, 0),
                    (0x0565_0000, 0x10303, 0),
                    (0x0504_0000, 1 | 1 << 7 | 1 << 15 | 3 << 20, 0),
                    (0x0504_000c, 1, 0),
                    (UFS + 0x1_0014, 3, 3),
                    (0x0257_0008, 0x800, 0x800),
                    (0x0256_0008, 0x800, 0x800),
                    (0x0247_0184, 1, 1),
                    (0x0248_0184, 1, 1),
                ];
                for (at, mask, want) in need {
                    let v = self.regs.get(&at).copied().unwrap_or(0);
                    if v & mask != want {
                        self.wrong(format!("link start with register {at:#x} = {v:#x}"));
                    }
                }
                self.linked = self.report.errors.is_empty();
                if self.linked {
                    self.regs.insert(UFS + 0x30, 0xf);
                }
            }
            _ => self.wrong(format!("unknown link command {cmd:#x}")),
        }
        *self.regs.entry(UFS + 0x20).or_default() |= 1 << 10;
    }
}

/// Runs the request in slot 0 of the controller's list.
fn doorbell(uc: &mut Uc, hw: &mut Hw, slots: u32) {
    let hold = |hw: &mut Hw| {
        hw.regs.insert(UFS + 0x58, slots);
    };
    if slots != 1 || !hw.linked {
        hw.wrong(format!("doorbell {slots:#x}, link {}", hw.linked));
        return hold(hw);
    }
    let word = |uc: &Uc, at: u64| u32::from_le_bytes(uc.mem_read_as_vec(at, 4).unwrap().try_into().unwrap());
    let base = hw.regs.get(&(UFS + 0x50)).copied().unwrap_or(0);
    let running = hw.regs.get(&(UFS + 0x60)).unwrap_or(&0) & 1 != 0;
    let (Some(list), true) = (dma(base, 32), running && base & 0x3ff == 0) else {
        hw.wrong("doorbell without a request list".into());
        return hold(hw);
    };
    let d: Vec<u32> = (0..8).map(|i| word(uc, list + 4 * i)).collect();
    let (Some(req), true) = (dma(d[4], 0x600), d[4] & 0x7f == 0 && d[5] == 0) else {
        hw.wrong("request at a bad address".into());
        return hold(hw);
    };
    let finish = |uc: &mut Uc, code: u32| uc.mem_write(list + 8, &code.to_le_bytes()).unwrap();
    if d[0] >> 28 != 1 || d[2] != 0xf || d[6] != 0x0080_0080 {
        hw.wrong(format!("request header {d:x?}"));
        return finish(uc, 7);
    }
    let up = uc.mem_read_as_vec(req, 32).unwrap();
    let list_size = if d[7] == 0 { 0 } else { 16 };
    hw.report.requests.push([uc.mem_read_as_vec(list, 32).unwrap(), up.clone(), uc.mem_read_as_vec(req + 0x400, list_size).unwrap()].concat());
    let mut rsp = [0u8; 0x40];
    rsp[3] = up[3];
    match up[0] {
        0 => rsp[0] = 0x20,
        0x16 => {
            rsp[0] = 0x36;
            rsp[12] = up[12];
            rsp[13] = up[13];
            if hw.dme.get(&0x4020) != Some(&1) {
                hw.wrong("query before the connection was made".into());
                return hold(hw);
            }
            match (up[12], up[5], up[13]) {
                (6, 0x81, 1) => hw.flag_polls = 3,
                (5, 1, 1) if hw.flag_polls > 0 => {
                    hw.flag_polls -= 1;
                    rsp[0x17] = (hw.flag_polls > 0) as u8;
                    hw.ready |= hw.flag_polls == 0;
                    hw.attention |= hw.flag_polls == 0;
                }
                _ => {
                    hw.wrong(format!("query {:x?}", &up[..16]));
                    return finish(uc, 7);
                }
            }
        }
        1 => {
            if !hw.ready {
                hw.wrong("disk command before the disk was ready".into());
                return hold(hw);
            }
            rsp[0] = 0x21;
            if std::mem::take(&mut hw.attention) {
                // The first command after the start is always refused once.
                rsp[7] = 2;
                rsp[0x20..0x22].copy_from_slice(&18u16.to_be_bytes());
                rsp[0x22] = 0x70;
                rsp[0x24] = 6;
                rsp[0x2e] = 0x29;
            } else if let Err(silent) = command(uc, hw, req, &d, &up, &mut rsp) {
                return if silent { hold(hw) } else { finish(uc, 7) };
            }
        }
        k => {
            hw.wrong(format!("request kind {k:#x}"));
            return finish(uc, 7);
        }
    }
    uc.mem_write(req + 0x200, &rsp).unwrap();
    finish(uc, 0);
}

/// Err(true): no answer at all. Err(false): the controller reports an error.
fn command(uc: &mut Uc, hw: &mut Hw, req: u64, d: &[u32], up: &[u8], rsp: &mut [u8]) -> Result<(), bool> {
    let cdb = &up[16..];
    let lba = u32::from_be_bytes(cdb[2..6].try_into().unwrap());
    let expect = u32::from_be_bytes(up[12..16].try_into().unwrap()) as usize;
    let one = u16::from_be_bytes([cdb[7], cdb[8]]) == 1;
    let (what, size, way) = match cdb[0] {
        0x25 => (Scsi::Capacity, 8, 2),
        0x28 if one => (Scsi::Read(lba), BLOCK, 2),
        0x2a if one && cdb[1] == 8 => (Scsi::Write(lba), BLOCK, 1),
        0x35 if one => (Scsi::Sync(lba), 0, 0),
        _ => {
            hw.wrong(format!("disk command {cdb:x?}"));
            return Err(false);
        }
    };
    let n = hw.report.scsi.len();
    hw.report.scsi.push(what);
    let mut data = 0;
    if size > 0 {
        let e: Vec<u32> = (0..4).map(|i| u32::from_le_bytes(uc.mem_read_as_vec(req + 0x400 + 4 * i, 4).unwrap().try_into().unwrap())).collect();
        let good = d[7] == (256 << 16 | 1) && e[1] == 0 && e[3] as usize == size - 1 && expect == size;
        match dma(e[0], size) {
            Some(a) if good => data = a,
            _ => hw.wrong(format!("data list {e:x?} for {what:?}")),
        }
    }
    let flags = [0, 0x20, 0x40][way as usize];
    if d[0] >> 25 & 3 != way || up[1] != flags || (size > 0 && data == 0) || (size == 0 && d[7] != 0) {
        hw.wrong(format!("direction or data list of {what:?}"));
        return Err(false);
    }
    let fault = hw.faults.get(&n).copied();
    match fault {
        Some(Fault::Silent) => return Err(true),
        Some(Fault::Host) => return Err(false),
        Some(Fault::Error) => {
            rsp[7] = 2;
            return Ok(());
        }
        _ => {}
    }
    match what {
        Scsi::Capacity => {
            let v = [(DISK_BLOCKS - 1).to_be_bytes(), (BLOCK as u32).to_be_bytes()].concat();
            uc.mem_write(data, &v).unwrap();
        }
        Scsi::Read(b) => {
            let page = hw.disk.get(&b).copied().unwrap_or_else(|| {
                hw.report.errors.push(format!("read of block {b:#x}, which the test does not have"));
                [0; BLOCK]
            });
            uc.mem_write(data, &page).unwrap();
        }
        Scsi::Write(b) => {
            let mut page: Page = uc.mem_read_as_vec(data, BLOCK).unwrap().try_into().unwrap();
            if fault == Some(Fault::Rot) {
                page[77] ^= 4;
            }
            hw.disk.insert(b, page);
        }
        Scsi::Sync(_) => {}
    }
    Ok(())
}

impl Chip {
    pub fn new(disk: BTreeMap<u32, Page>) -> Chip {
        Chip { disk, faults: HashMap::new(), letters: VecDeque::new(), late_sends: false, lost_send: None }
    }

    /// Loads a program where the way in puts it, runs it to its end, keeps the disk.
    pub fn run(&mut self, program: &[u8]) -> Report {
        assert!(program.len() <= 0x30000 && !program.is_empty());
        let hw = Rc::new(RefCell::new(Hw { disk: std::mem::take(&mut self.disk), faults: self.faults.clone(), letters: std::mem::take(&mut self.letters), late_sends: self.late_sends, lost_send: self.lost_send, ..Default::default() }));
        // Everything of the storage controller is held in reset after the start.
        hw.borrow_mut().regs.extend([
            (0x0565_0000, 0x10303),
            (0x058d_0000, 3),
            (0x05b0_000c, 1),
            (0x0504_0000, 0x3f_8081),
            (0x0504_000c, 1),
            (0x0c36_00f4, 1),
            (0x0542_0010, 1 << 24),
            (0x02c1_0000, 1 << 6),
            // Fastboot asked for recovery mode. The other bits are not ours.
            (REASON, 0x4000_0102),
        ]);
        let mut uc = Unicorn::new(Arch::ARM, Mode::LITTLE_ENDIAN).unwrap();
        uc.ctl_set_cpu_model(ArmCpuModel::CORTEX_R5 as i32).unwrap();
        uc.mem_map(0, 0x20000, Prot::READ | Prot::EXEC).unwrap();
        uc.mem_map(0x0d48_0000, 0x10000, Prot::ALL).unwrap();
        uc.mem_map(RAM, RAM_SIZE, Prot::ALL).unwrap();
        // Memory after the start is not clean.
        uc.mem_write(RAM, &(0..RAM_SIZE).map(|i| (i * 37 % 251) as u8).collect::<Vec<_>>()).unwrap();
        uc.mem_write(LOAD, program).unwrap();

        for (base, size) in [
            (0x0240_0000u64, 0x20_0000u64),
            (0x02c0_0000, 0x2_0000),
            (0x0355_0000, 0x1000),
            (0x0382_0000, 0x1000),
            (0x0500_0000, 0x100_0000),
            (0x0c2e_0000, 0x1000),
            (0x0c36_0000, 0x1000),
            (0x0c39_2000, 0x1000),
            (0x0d00_0000, 0x1000),
        ] {
            let (r, w) = (hw.clone(), hw.clone());
            // The BootROM's memory map does not reach these; the map must be off for them.
            let off_map = base < 0x0300_0000;
            let map_on = |uc: &Uc| read_sctlr(uc) & 1 != 0;
            uc.mmio_map(
                base,
                size,
                Some(move |uc: &mut Uc, off: u64, _len: usize| {
                    let mut h = r.borrow_mut();
                    let at = (base + off) as u32;
                    if off_map && map_on(uc) {
                        h.wrong(format!("read of {at:#x} with the memory map on"));
                    }
                    h.read(at) as u64
                }),
                Some(move |uc: &mut Uc, off: u64, len: usize, v: u64| {
                    let mut h = w.borrow_mut();
                    let (at, v) = ((base + off) as u32, v as u32);
                    if len != 4 || (off_map && map_on(uc)) {
                        h.wrong(format!("write of {len} bytes to {at:#x} with the memory map on"));
                    }
                    h.activity += 1;
                    h.report.registers.push((at, v));
                    match at {
                        0x0245_0020 | 0x02c1_0000 => {
                            *h.regs.entry(at).or_default() &= !v;
                        }
                        // Writing the mark clears it. The rest is the place in the list.
                        EVENTS => {
                            let old = h.regs.get(&at).copied().unwrap_or(0);
                            if v != old || v & 8 == 0 {
                                h.wrong(format!("USB list of news: {v:#x} over {old:#x}"));
                            }
                            h.regs.insert(at, v & !8);
                        }
                        0x0245_0090 => h.uic(v),
                        0x0245_0058 => doorbell(uc, &mut h, v),
                        0x0c36_0000 if v & 1 << 4 != 0 => {
                            let why = h.regs.get(&REASON).copied().unwrap_or(0);
                            if why & !0xc000_0002 != 0x100 || why >> 30 != 0 {
                                h.wrong(format!("restart with the reason {why:#x}"));
                            }
                            h.report.restarted = Some(why & 2 != 0);
                            uc.emu_stop().unwrap();
                        }
                        _ => {
                            h.regs.insert(at, v);
                        }
                    }
                }),
            )
            .unwrap();
        }

        // The BootROM's functions: one "return", and what they do in the hook.
        for (at, what) in [(0x19450u64, 0), (0x1aa64, 1), (0x1a7ac, 2), (0x193a4, 3), (0x1ab58, 4), (0x1ab20, 5), (0x1a640, 6)] {
            uc.mem_write(at, &[0x70, 0x47]).unwrap();
            let h = hw.clone();
            uc.add_code_hook(at, at, move |uc: &mut Uc, _, _| {
                let mut h = h.borrow_mut();
                let r = |uc: &Uc, r| uc.reg_read(r).unwrap();
                h.activity += 1;
                if what == 3 {
                    h.sent_id = true;
                }
                let mut answer = 0;
                if what == 4 || what == 5 {
                    let (at, len) = (r(uc, RegisterARM::R0), r(uc, RegisterARM::R1));
                    if h.running.is_some() {
                        h.wrong("a USB transfer begins while another one runs".into());
                    }
                    let mut turns = VecDeque::new();
                    if what == 4 {
                        if !h.sent_id || len == 0 || len > 0x10000 || from_outside(at, len) {
                            h.wrong(format!("USB transfer of {len} bytes from {at:#x}"));
                        }
                        h.sends += 1;
                        if h.sends > 12 {
                            h.wrong("more USB transfers than the BootROM's queue takes".into());
                        }
                        if h.late_sends {
                            turns.extend([Turn::NoNews, Turn::Other, Turn::NoNews]);
                        }
                        turns.push_back(if h.lost_send == Some(h.sends) { Turn::Fails(3) } else { Turn::Sent });
                    } else {
                        let sends = h.sends;
                        h.report.waited.push(sends);
                        // Into the place of the job, and not into anything that is still in use.
                        if !h.sent_id || at != 0x4002_8000 || at + len > 0x4003_0000 || len % 512 == 0 {
                            h.wrong(format!("USB receive of {len} bytes to {at:#x}"));
                        }
                        match h.letters.pop_front() {
                            Some(Letter::Whole(d)) => turns.push_back(Turn::Came(d)),
                            Some(Letter::Late(d)) => turns.extend([Turn::NoNews, Turn::Other, Turn::NoNews, Turn::Came(d)]),
                            Some(Letter::Part(d)) => turns.extend([Turn::Came(d), Turn::Fails(0x37)]),
                            Some(Letter::Lost) => turns.extend([Turn::NoNews, Turn::Fails(3)]),
                            None => turns.push_back(Turn::Fails(3)),
                        }
                    }
                    // The BootROM keeps the size that it was asked for until the transfer is over.
                    uc.mem_write(SIZE, &[(len as u32).to_le_bytes(), 1u32.to_le_bytes()].concat()).unwrap();
                    h.running = Some((at, len));
                    h.turns = turns;
                    // These two wait on while there is news of other kinds.
                    answer = loop {
                        let r = h.turn(uc);
                        if r != 0 || h.running.is_none() {
                            break r;
                        }
                    };
                    let size = uc.mem_read_as_vec(SIZE, 4).unwrap();
                    uc.mem_write(r(uc, RegisterARM::R2), &size).unwrap();
                }
                if what == 6 {
                    if h.running.is_none() || r(uc, RegisterARM::R0) != 0xffff_ffff {
                        h.wrong("looks for USB news without need".into());
                    }
                    if h.regs.get(&EVENTS).is_some_and(|v| v & 8 != 0) {
                        h.wrong("waits for USB news, but the hardware may not call".into());
                    }
                    answer = h.turn(uc);
                }
                uc.reg_write(RegisterARM::R0, answer as u64).unwrap();
            })
            .unwrap();
        }

        // The memory map is on at the start, unaligned access is an error, with the processor's default permissions.
        let mut cp = sctlr();
        cp.val = 1 | 1 << 1 | 1 << 17;
        uc.reg_write_arm_coproc(&cp).unwrap();
        uc.reg_write(RegisterARM::SP, 0x0d48_4000).unwrap();
        let (mut pc, mut last) = (LOAD, (0, 0));
        for _ in 0..4000 {
            if let Err(e) = uc.emu_start(pc, 0xffff_fff0, 0, 2_000_000) {
                let at = uc.pc_read().unwrap_or(0);
                hw.borrow_mut().wrong(format!("the program crashed at {at:#x}: {e:?}"));
                break;
            }
            if hw.borrow().report.restarted.is_some() {
                break;
            }
            let thumb = uc.reg_read(RegisterARM::CPSR).unwrap() >> 5 & 1;
            pc = uc.pc_read().unwrap() & !1 | thumb;
            let now = (pc & !7, hw.borrow().activity + hw.borrow().report.clock_us as u64);
            if now == last {
                hw.borrow_mut().report.finished = true;
                break;
            }
            last = now;
        }
        drop(uc);
        let hw = Rc::try_unwrap(hw).ok().expect("the processor is gone").into_inner();
        self.disk = hw.disk;
        hw.report
    }
}

fn sctlr() -> RegisterARMCP {
    RegisterARMCP { cp: 15, is64: 0, sec: 0, crn: 1, crm: 0, opc1: 0, opc2: 0, val: 0 }
}
fn read_sctlr(uc: &Uc) -> u64 {
    let mut r = sctlr();
    uc.reg_read_arm_coproc(&mut r).unwrap();
    r.val
}
