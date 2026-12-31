//! Plays a headset on a USB cable for a virtual machine, which connects to it with QEMU's `usb-redir`:
//! fastboot, the BootROM's recovery mode (0955:7818), and Lumin's bridge. No real headset is needed.
//!
//!     fake-chip SOCKET [SECONDS [PLUG]]
//!
//! It waits at SOCKET for QEMU, appears on the port after PLUG seconds, and ends when QEMU does. It then
//! fails if the guest did something that a real headset does not take, and also after SECONDS.
//! The settings, all from the environment, are in the README.
//!
//! The descriptors of recovery mode are those that a real chip sent to Linux. This part counts what
//! the guest asks and behaves as the control ring does in an emulator of the BootROM (the same rules
//! as in the tests of `way_in.rs`), so a try with a wrong count fails where it would on the chip. The
//! real chip sometimes misses with the right count too, this one only with MISSES=. After a try it goes
//! and comes back as new. The program that comes in then really runs, see `program.rs`.
//!
//! Places in the ring: a request with data takes two, one without takes one. QEMU keeps SET_ADDRESS to
//! itself, so one is added for every reset that is followed by requests.
mod lumin;
mod program;
use std::{
    collections::VecDeque,
    io::{ErrorKind, Read, Result, Write},
    os::unix::net::{UnixListener, UnixStream},
    process::ExitCode,
    time::{Duration, Instant},
};
use usb_sim::{number, on, SERIAL};

const DEVICE: [u8; 18] = [0x12, 1, 0, 2, 0, 0, 0, 0x40, 0x55, 9, 0x18, 0x78, 0, 0, 1, 2, 0, 1];
const CONFIG: [u8; 32] = [
    9, 2, 0x20, 0, 1, 1, 0, 0xc0, 0x10, 9, 4, 0, 0, 2, 0xff, 0xff, 0xff, 0, 7, 5, 0x81, 2, 0, 2, 0, 7, 5, 1, 2, 0, 2, 0,
];
/// Fastboot: 2c55:b100, as recorded from a real headset.
const F_DEVICE: [u8; 18] = [0x12, 1, 0, 2, 0, 0, 0, 0x40, 0x55, 0x2c, 0, 0xb1, 0, 0, 1, 2, 3, 1];
const F_CONFIG: [u8; 32] = [
    9, 2, 0x20, 0, 1, 1, 0, 0xc0, 0x10, 9, 4, 0, 0, 2, 0xff, 0x42, 3, 0, 7, 5, 0x81, 2, 0, 2, 0, 7, 5, 1, 2, 0, 2, 0,
];

/// Kinds of messages of the usbredir protocol.
mod kind {
    pub const HELLO: u32 = 0;
    pub const CONNECT: u32 = 1;
    pub const DISCONNECT: u32 = 2;
    pub const RESET: u32 = 3;
    pub const INTERFACES: u32 = 4;
    pub const ENDPOINTS: u32 = 5;
    pub const SET_CONFIGURATION: u32 = 6;
    pub const GET_CONFIGURATION: u32 = 7;
    pub const CONFIGURATION: u32 = 8;
    pub const SET_ALTERNATE: u32 = 9;
    pub const GET_ALTERNATE: u32 = 10;
    pub const ALTERNATE: u32 = 11;
    pub const CANCEL: u32 = 21;
    pub const REFUSED: u32 = 22;
    pub const CONTROL: u32 = 100;
    pub const BULK: u32 = 101;
}
/// How a transfer ended.
const CANCELLED: u8 = 1;
const STALL: u8 = 4;

/// The way in stops 120 KiB before 4 GiB for its questions.
const MOST: u64 = (1 << 32) - (1 << 20);
/// So many bytes come before the program: once around the memory, and on to 0x40020000.
const BEFORE: u64 = (1 << 32) + 0x5b0;
/// So long after the 4 GiB without a word means that the try is over. Longer than any wait in `way_in.rs`.
const QUIET: Duration = Duration::from_secs(9);
/// What has begun to arrive is there after this.
const PROMPT: Duration = Duration::from_secs(10);

/// A string descriptor.
fn text(s: &str) -> Vec<u8> {
    let mut v = vec![(2 + 2 * s.len()) as u8, 3];
    v.extend(s.bytes().flat_map(|b| [b, 0]));
    v
}

/// The answer to a standard question, or `None` for a refusal.
fn answer(fastboot: bool, kind: u8, request: u8, value: u16) -> Option<Vec<u8>> {
    if fastboot && kind == 0x80 && request == 6 {
        match (value >> 8, value & 0xff) {
            (1, _) => return Some(F_DEVICE.to_vec()),
            (2, 0) => return Some(F_CONFIG.to_vec()),
            (3, 1) => return Some(text("Magic Leap, Inc.")),
            (3, 2) => return Some(text("Fastboot")),
            (3, 3) => return Some(text(SERIAL)),
            _ => {}
        }
    }
    match (kind, request, value >> 8, value & 0xff) {
        (0x80, 6, 1, _) => Some(DEVICE.to_vec()),
        (0x80, 6, 2, 0) => Some(CONFIG.to_vec()),
        (0x80, 6, 3, 1) => Some(text("NVIDIA Corp.")),
        (0x80, 6, 3, 2) => Some(text("APX")),
        // Any other text: the ROM sends four bytes for 0xEE too, so most likely its list of languages.
        (0x80, 6, 3, _) => Some(vec![4, 3, 9, 4]),
        // The ROM sends ten bytes; which ones is a guess from the device's own description.
        (0x80, 6, 6, _) => Some(vec![10, 6, 0, 2, 0, 0, 0, 0x40, 1, 0]),
        (0x80..=0x82, 0, ..) => Some(vec![0, 0]),
        _ => None,
    }
}

/// How many bytes a bulk message is about, or a question for data asks for.
fn wanted(m: &[u8]) -> usize {
    u16::from_le_bytes([m[2], m[3]]) as usize | (u16::from_le_bytes([m[8], m[9]]) as usize) << 16
}
/// The answer to a question for data: its head, with the new length and state, then the data.
fn reply(head: &[u8], state: u8, data: &[u8]) -> Vec<u8> {
    let mut m = head[..10].to_vec();
    m[1] = state;
    m[2..4].copy_from_slice(&(data.len() as u16).to_le_bytes());
    m[8..10].copy_from_slice(&((data.len() >> 16) as u16).to_le_bytes());
    m.extend(data);
    m
}

/// The control ring, by the same rules as in the tests of `way_in.rs`.
struct Ring {
    slots: [Option<bool>; 15],
    next: usize,
    cycle: bool,
    zeroed: usize,
    jump: bool,
    gone: bool,
    dead: bool,
    overwritten: bool,
    ended: bool,
    after_end: usize,
    /// This try misses although its count is right.
    miss: bool,
}

impl Ring {
    fn new(miss: bool) -> Ring {
        Ring { slots: [Some(false); 15], next: 0, cycle: true, zeroed: 0, jump: false, gone: false, dead: false, overwritten: false, ended: false, after_end: 0, miss }
    }
    /// Uses one place. `false`: the chip does not answer.
    fn entry(&mut self) -> bool {
        if !self.ended && !self.dead && self.next < 15 {
            self.slots[self.next] = Some(self.cycle);
            self.next += 1;
            if self.next < 15 {
                self.ended = self.slots[self.next].is_none() && !self.cycle;
            } else {
                self.gone = self.jump;
            }
            return true;
        }
        if !self.ended && !self.dead && !self.jump {
            (self.next, self.cycle) = (0, !self.cycle);
            return self.entry();
        }
        self.overwritten |= !self.ended && self.gone;
        // An ordinary miss: the endpoint's death also ends the message.
        self.ended |= self.miss && self.gone;
        self.dead = true;
        false
    }
    /// Is this packet taken?
    fn packet(&mut self, len: usize, started: bool) -> bool {
        if self.ended || self.after_end > 0 {
            self.after_end += 1;
            return self.after_end <= 1;
        }
        if started && len == 16 {
            match self.zeroed {
                n @ 0..15 => self.slots[n] = None,
                15 => self.jump = true,
                _ => {}
            }
            self.zeroed += 1;
        }
        true
    }
}

/// How the chip behaves besides Lumin, from the environment.
struct Manner {
    /// In fastboot at first and after each miss, and it knows only the way from there to recovery mode.
    fastboot: bool,
    /// So many places are used up before anybody asks.
    extra: u64,
    /// After a normal start it is in fastboot again after that time, as if somebody held the buttons.
    back: Option<Duration>,
    /// After a normal start Lumin runs after that time.
    lumin: Option<Duration>,
}

struct Chip {
    manner: Manner,
    fastboot: bool,
    /// Lumin runs: neither recovery mode nor fastboot.
    running: bool,
    lumin: lumin::Lumin,
    /// It leaves the bus then, for recovery mode or a normal start.
    leave: Option<Instant>,
    /// So many tries still miss for no reason.
    misses: u64,
    ring: Ring,
    /// A request came after the 4 GiB, so the packets now go into the ring.
    started: bool,
    quiet: bool,
    ran: bool,
    line: UnixStream,
    start: Instant,
    places: u32,
    /// After a reset the next request shows that the guest gave a new address.
    address_due: bool,
    number_sent: bool,
    bytes: u64,
    /// Not answered: number, kind, the start of the message.
    waiting: Vec<(u64, u32, Vec<u8>)>,
    delay: Duration,
    plug_at: Option<Instant>,
    /// All that came from the program's place on.
    program: Vec<u8>,
    life: Option<program::Life>,
    /// The program runs, not the ROM.
    alive: bool,
    /// What it still has to say, and what happens then.
    out: VecDeque<Vec<u8>>,
    restart: Option<bool>,
    letter: Vec<u8>,
}

impl Chip {
    fn from_env(line: UnixStream, delay: Duration) -> Chip {
        let seconds = |name: &str| number(name).map(Duration::from_secs);
        Chip {
            manner: Manner { fastboot: on("FASTBOOT"), extra: number("EXTRA").unwrap_or(0), back: seconds("BACK"), lumin: seconds("LUMIN") },
            fastboot: false, running: false, lumin: lumin::Lumin::from_env(), leave: None, misses: number("MISSES").unwrap_or(0), ring: Ring::new(false),
            started: false, quiet: false, ran: false, line, start: Instant::now(), places: 0, address_due: true, number_sent: false, bytes: 0, waiting: vec![],
            delay, plug_at: None, program: vec![], life: program::Life::from_env(), alive: false, out: VecDeque::new(), restart: None, letter: vec![],
        }
    }
    fn say(&mut self, places: u32, what: String) {
        self.places += places;
        if self.quiet && places > 0 {
            return;
        }
        println!("{:9.3} s  +{places} = {:3}  {what}", self.start.elapsed().as_secs_f64(), self.places);
    }
    fn send(&mut self, kind: u32, id: u64, body: &[u8]) -> Result<()> {
        let mut m = vec![];
        m.extend(kind.to_le_bytes());
        m.extend((body.len() as u32).to_le_bytes());
        // The first message of each side still has a short number.
        m.extend(&id.to_le_bytes()[..if kind == kind::HELLO { 4 } else { 8 }]);
        m.extend(body);
        self.line.write_all(&m)
    }
    fn hello(&mut self) -> Result<()> {
        let mut m = b"phydre usb-sim".to_vec();
        m.resize(64, 0);
        // connect_device_version, ep_info_max_packet_size, 64bits_ids, 32bits_bulk_length.
        m.extend((1u32 << 1 | 1 << 4 | 1 << 5 | 1 << 6).to_le_bytes());
        self.send(kind::HELLO, 0, &m)
    }
    fn plug_in(&mut self) -> Result<()> {
        self.say(0, if self.running { "Lumin plugged in" } else { "plugged in" }.into());
        let faces = match (self.running, self.fastboot) {
            (true, _) => self.lumin.faces(),
            (_, true) => vec![[0, 0xff, 0x42, 3]],
            _ => vec![[0, 0xff, 0xff, 0xff]],
        };
        // Endpoints 0 to 15 out, then in: type (255 none, 0 control, 2 bulk), interval, interface, size.
        let mut types = [255u8; 32];
        let mut interfaces = [0u8; 32];
        let mut sizes = [0u16; 32];
        for way in [0, 16] {
            (types[way], sizes[way]) = (0, 64);
            for i in 0..faces.len() {
                (types[way + 1 + i], interfaces[way + 1 + i], sizes[way + 1 + i]) = (2, i as u8, 512);
            }
        }
        let mut m = [&types[..], &[0; 32], &interfaces].concat();
        m.extend(sizes.iter().flat_map(|s| s.to_le_bytes()));
        self.send(kind::ENDPOINTS, 0, &m)?;
        let mut m = (faces.len() as u32).to_le_bytes().to_vec();
        for i in 0..4 {
            m.extend((0..32).map(|n| faces.get(n).map_or(0, |f| f[i])));
        }
        self.send(kind::INTERFACES, 0, &m)?;
        // High speed, class from the interface, then the names and the version.
        let (id, version) = match (self.running, self.fastboot) {
            (true, _) => ([0x55, 0x2c, 0, 0xa1], [4, 4]),
            (_, true) => ([0x55, 0x2c, 0, 0xb1], [0, 0]),
            _ => ([0x55, 9, 0x18, 0x78], [0, 0]),
        };
        self.send(kind::CONNECT, 0, &[&[2, 0, 0, 0][..], &id, &version].concat())
    }
    /// Unplugged; after a while it is there anew.
    fn again(&mut self, fastboot: bool, after: Duration) {
        self.ring = Ring::new(self.misses > 0);
        (self.places, self.bytes, self.fastboot, self.leave) = (0, 0, fastboot, None);
        (self.started, self.ran, self.number_sent, self.address_due, self.quiet) = (false, false, false, true, false);
        self.waiting.clear();
        self.program.clear();
        self.out.clear();
        self.letter.clear();
        (self.alive, self.restart, self.running) = (false, None, false);
        self.plug_at = Some(Instant::now() + after);
        (0..self.manner.extra).for_each(|_| _ = self.ring.entry());
    }
    /// Lumin is there after a while.
    fn run_lumin(&mut self, after: Duration) {
        self.again(false, after);
        // Nothing counts places there.
        (self.alive, self.running) = (true, true);
    }
    /// Gives what the computer already waits for.
    fn talk(&mut self) -> Result<()> {
        let mut i = 0;
        while i < self.waiting.len() {
            let (id, kind, m) = self.waiting[i].clone();
            if kind == kind::BULK && self.hear(id, &m)? {
                self.waiting.remove(i);
            } else {
                i += 1;
            }
        }
        Ok(())
    }
    /// One question for data to Lumin. `false`: nothing to say yet.
    fn hear(&mut self, id: u64, m: &[u8]) -> Result<bool> {
        if self.lumin.stalls(m[0]) {
            self.send(kind::BULK, id, &reply(m, STALL, &[]))?;
            return Ok(true);
        }
        let Some(d) = self.lumin.next(m[0], wanted(m)) else { return Ok(false) };
        self.send(kind::BULK, id, &reply(m, 0, &d))?;
        Ok(true)
    }
    /// It takes the connection down and signs on again, as the real one does.
    fn start_program(&mut self) -> Result<()> {
        let program = std::mem::take(&mut self.program);
        let Some(mut life) = self.life.take() else { return Ok(()) };
        self.quiet = false;
        self.say(0, format!("the program runs, {} bytes", program.len()));
        self.send(kind::DISCONNECT, 0, &[])?;
        let said = life.run(&program, None);
        self.life = Some(life);
        self.again(false, Duration::from_millis(500));
        self.alive = true;
        (self.out, self.restart) = (said.transfers.into(), said.restarted);
        Ok(())
    }
    fn second_job(&mut self) {
        let letter = std::mem::take(&mut self.letter);
        self.say(0, format!("a second job, {} bytes", letter.len()));
        let said = self.life.as_mut().expect("it runs").run(&[], Some(letter));
        (self.out, self.restart) = (said.transfers.into(), said.restarted);
    }
    /// Answers the computer's question for data. A short packet ends the answer.
    fn speak(&mut self, id: u64, m: &[u8]) -> Result<()> {
        let (want, mut d) = (wanted(m), vec![]);
        while let Some(t) = self.out.front_mut() {
            let n = t.len().min(want - d.len());
            d.extend(t.drain(..n));
            if !t.is_empty() {
                break;
            }
            self.out.pop_front();
            if d.len() == want || d.len() % 512 != 0 {
                break;
            }
        }
        self.say(0, format!("the program says {} bytes", d.len()));
        if self.out.is_empty() && self.restart.is_some() {
            self.leave = Some(Instant::now() + Duration::from_millis(300));
        }
        self.send(kind::BULK, id, &reply(m, 0, &d))
    }
    fn addressed(&mut self) {
        if std::mem::take(&mut self.address_due) {
            self.ring.entry();
            self.say(1, "SET_ADDRESS (added, QEMU does not pass it on)".into());
        }
    }
    fn control(&mut self, id: u64, b: &[u8]) -> Result<()> {
        let (request, kind) = (b[1], b[2]);
        let word = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
        let (value, index, len) = (word(4), word(6), word(8));
        // The first look at a new device, 64 bytes at address 0, comes before the address.
        if !(self.address_due && request == 6 && value == 0x100 && len == 64) {
            self.addressed();
        }
        let input = kind & 0x80 != 0;
        let mut data = match (input, self.running) {
            (false, _) => Some(vec![]),
            (_, true) => self.lumin.answer(kind, request, value, index),
            _ => answer(self.fastboot, kind, request, value),
        };
        if let Some(d) = &mut data {
            d.truncate(len as usize);
        }
        // As far as seen the ROM uses no place in its ring for what it refuses.
        let places = if data.is_none() { 0 } else if input && len > 0 { 2 } else { 1 };
        let how = match &data {
            None => "refused".into(),
            Some(d) if input => format!("{} bytes", d.len()),
            Some(_) => "done".into(),
        };
        self.say(places, format!("{kind:02x} {request:02x} value {value:04x} index {index:04x} length {len}: {how}"));
        let answered = self.alive || (0..places).fold(true, |ok, _| ok && self.ring.entry());
        if self.bytes >= MOST {
            self.started = true;
            self.quiet = true;
        }
        if !answered {
            if self.ring.overwritten && kind == 0x80 && !self.ran {
                self.ran = true;
                self.say(0, "=== RIGHT COUNT: the program would run now".into());
            }
            self.say(0, format!("{kind:02x} {request:02x} not answered"));
            self.waiting.push((id, kind::CONTROL, b[..10].to_vec()));
            if self.ran {
                self.start_program()?;
            }
            return Ok(());
        }
        let (state, data) = data.map_or((STALL, vec![]), |d| (0, d));
        let mut m = b[..10].to_vec();
        m[3] = state;
        let sent = if input { data.len() as u16 } else { len };
        m[8..10].copy_from_slice(&sent.to_le_bytes());
        m.extend(&data);
        self.send(kind::CONTROL, id, &m)
    }
    fn bulk(&mut self, id: u64, b: &[u8]) -> Result<()> {
        // Endpoint, status, length, stream, upper half of the length.
        let (end, head, body) = (b[0], &b[..10], &b[10..]);
        let input = end & 0x80 != 0;
        let mut taken = head.to_vec();
        taken[1] = 0;
        if self.running {
            if !input {
                self.send(kind::BULK, id, &taken)?;
                self.lumin.take(end, body);
                return self.talk();
            }
            // One that asks twice gets its answers in turn.
            if self.waiting.iter().any(|w| w.1 == kind::BULK && w.2[0] == end) || !self.hear(id, head)? {
                self.waiting.push((id, kind::BULK, taken));
            }
            return Ok(());
        }
        if self.fastboot {
            return self.fastboot_bulk(id, input, taken, body);
        }
        if self.alive && !input {
            self.letter.extend(body);
            self.send(kind::BULK, id, &taken)?;
            if body.len() % 512 != 0 {
                self.second_job();
                // The computer may have asked for the answer already.
                while let Some(i) = self.waiting.iter().position(|w| w.1 == kind::BULK).filter(|_| !self.out.is_empty()) {
                    let (id, _, m) = self.waiting.remove(i);
                    self.speak(id, &m)?;
                }
            }
            return Ok(());
        }
        if self.alive && self.number_sent && !self.out.is_empty() {
            return self.speak(id, head);
        }
        if input {
            if std::mem::replace(&mut self.number_sent, true) {
                self.waiting.push((id, kind::BULK, taken));
                return Ok(());
            }
            self.say(0, "the chip's number (16 bytes, zeros here)".into());
            return self.send(kind::BULK, id, &reply(head, 0, &[0; 16]));
        }
        if self.bytes == 0 {
            self.say(0, "first bytes sent to the chip".into());
        }
        let was = self.bytes;
        self.bytes += body.len() as u64;
        if self.bytes > BEFORE {
            self.program.extend(&body[(BEFORE.max(was) - was) as usize..]);
        }
        if was < MOST && self.bytes >= MOST {
            self.say(0, "nearly 4 GiB received".into());
        }
        if self.started && body.len() <= 512 {
            self.say(0, format!("packet of {} bytes", body.len()));
        }
        if !self.ring.packet(body.len(), self.started) {
            self.say(0, format!("packet of {} bytes not taken", body.len()));
            self.waiting.push((id, kind::BULK, taken));
            return Ok(());
        }
        self.send(kind::BULK, id, &taken)
    }
    fn fastboot_bulk(&mut self, id: u64, input: bool, taken: Vec<u8>, body: &[u8]) -> Result<()> {
        if !input {
            let what = String::from_utf8_lossy(body).into_owned();
            self.say(0, format!("fastboot: {what}"));
            // Only this one gets an answer.
            self.number_sent = what != "reboot-forced-recovery";
            return self.send(kind::BULK, id, &taken);
        }
        if std::mem::replace(&mut self.number_sent, true) {
            self.waiting.push((id, kind::BULK, taken));
            return Ok(());
        }
        self.leave = Some(Instant::now() + Duration::from_millis(300));
        self.send(kind::BULK, id, &reply(&taken, 0, b"OKAY"))
    }
    fn cancel(&mut self, id: u64) -> Result<()> {
        let Some(i) = self.waiting.iter().position(|w| w.0 == id) else { return Ok(()) };
        let (_, kind, mut m) = self.waiting.remove(i);
        if kind == kind::CONTROL {
            m[3] = CANCELLED;
            m[8..10].fill(0);
            return self.send(kind, id, &m);
        }
        self.send(kind, id, &reply(&m, CANCELLED, &[]))
    }
    /// So many places for a question that QEMU sends in a form of its own, and its answer.
    fn known(&mut self, places: u32, what: String, kind: u32, id: u64, body: &[u8]) -> Result<()> {
        (0..places).for_each(|_| _ = self.ring.entry());
        self.say(places, what);
        self.send(kind, id, body)
    }
    fn message(&mut self, kind: u32, id: u64, b: &[u8]) -> Result<()> {
        match kind {
            kind::HELLO => {
                println!("QEMU: {}", String::from_utf8_lossy(&b[..64]).trim_end_matches('\0'));
                let after = self.delay.saturating_sub(self.start.elapsed());
                // LUMIN=1 without FASTBOOT=1: it runs from the start.
                if self.manner.lumin.is_some() && !self.manner.fastboot {
                    self.run_lumin(after);
                } else {
                    self.again(self.manner.fastboot, after);
                }
                Ok(())
            }
            kind::RESET => {
                self.say(0, "--- reset of the port".into());
                self.address_due = true;
                Ok(())
            }
            kind::SET_CONFIGURATION => {
                self.addressed();
                self.known(1, format!("SET_CONFIGURATION {}", b[0]), kind::CONFIGURATION, id, &[0, b[0]])
            }
            kind::GET_CONFIGURATION => self.known(2, "GET_CONFIGURATION".into(), kind::CONFIGURATION, id, &[0, 1]),
            kind::SET_ALTERNATE => self.known(1, format!("SET_INTERFACE {} setting {}", b[0], b[1]), kind::ALTERNATE, id, &[0, b[0], b[1]]),
            kind::GET_ALTERNATE => self.known(2, "GET_INTERFACE".into(), kind::ALTERNATE, id, &[0, b[0], 0]),
            kind::CANCEL => self.cancel(id),
            kind::REFUSED => {
                println!("QEMU refused the device");
                Ok(())
            }
            kind::CONTROL => self.control(id, b),
            kind::BULK => self.bulk(id, b),
            _ => {
                println!("message {kind} with {} bytes ignored", b.len());
                Ok(())
            }
        }
    }
    /// It leaves fastboot or the program, for recovery mode or a normal start.
    fn go(&mut self) -> Result<()> {
        let dark = self.restart == Some(false);
        self.say(0, if dark { "a normal start\n" } else { "to recovery mode\n" }.into());
        self.send(kind::DISCONNECT, 0, &[])?;
        match (dark, self.manner.lumin, self.manner.back) {
            (false, ..) => self.again(false, Duration::from_millis(1200)),
            (_, Some(after), _) => {
                self.lumin.start();
                self.run_lumin(after);
            }
            (_, _, Some(back)) => self.again(true, back),
            _ => {
                // Nothing more on USB.
                self.again(true, Duration::ZERO);
                self.plug_at = None;
            }
        }
        Ok(())
    }
    fn lumin_leaves(&mut self, away: Duration) -> Result<()> {
        if let Some(d) = self.lumin.last_words() {
            for (id, kind, m) in std::mem::take(&mut self.waiting) {
                if kind == kind::BULK {
                    self.say(0, format!("nonsense for a read that waits, {} bytes", d.len()));
                    self.send(kind::BULK, id, &reply(&m, 0, &d))?;
                }
            }
        }
        self.say(0, "Lumin leaves the bus\n".into());
        self.send(kind::DISCONNECT, 0, &[])?;
        if std::mem::take(&mut self.lumin.to_recovery) {
            // Whatever starts it later, it is a start.
            self.lumin.start();
            self.again(false, away);
        } else {
            self.lumin.come_back();
            self.run_lumin(away);
        }
        Ok(())
    }
    /// The try has not worked, and nobody says anything any more.
    fn over(&mut self) -> Result<()> {
        self.quiet = false;
        let how = if self.ran { "RIGHT" } else if self.ring.miss && self.ring.gone { "an ordinary MISS" } else { "MISSED" };
        self.say(0, format!("try is over, {how}. Unplugged\n"));
        self.send(kind::DISCONNECT, 0, &[])?;
        self.misses -= self.ring.miss as u64;
        self.again(self.manner.fastboot, Duration::from_secs(3));
        Ok(())
    }
}

fn late(e: &std::io::Error) -> bool {
    matches!(e.kind(), ErrorKind::WouldBlock | ErrorKind::TimedOut)
}

/// Only ends with an error: the guest is gone, or the time is over.
fn serve(chip: &mut Chip, limit: Option<Duration>) -> Result<()> {
    let left = |chip: &Chip| limit.map(|s| s.saturating_sub(chip.start.elapsed()).max(Duration::from_millis(1)));
    let too_late = |chip: &Chip| limit.is_some_and(|s| chip.start.elapsed() >= s);
    loop {
        if too_late(chip) {
            return Err(ErrorKind::TimedOut.into());
        }
        if let Some(t) = chip.plug_at.take() {
            // QEMU says nothing before there is a device.
            std::thread::sleep(t.saturating_duration_since(Instant::now()));
            chip.plug_in()?;
        }
        if let Some(t) = chip.leave {
            std::thread::sleep(t.saturating_duration_since(Instant::now()));
            chip.go()?;
            continue;
        }
        if chip.running {
            if chip.lumin.tick() {
                chip.talk()?;
            }
            if let Some((_, away)) = chip.lumin.leave.filter(|l| l.0 <= Instant::now()) {
                chip.lumin_leaves(away)?;
                continue;
            }
            // A look at the clock now and then, without losing the beginning of a message.
            chip.line.set_read_timeout(Some(Duration::from_millis(100)))?;
            if matches!(rustix::net::recv(&chip.line, &mut [0], rustix::net::RecvFlags::PEEK), Err(e) if e == rustix::io::Errno::AGAIN) {
                continue;
            }
        }
        let tried = chip.bytes >= MOST;
        chip.line.set_read_timeout(if chip.running { Some(PROMPT) } else if tried { Some(QUIET) } else { left(chip) })?;
        let mut h = [0; 16];
        match chip.line.read_exact(&mut h[..12]) {
            Err(e) if tried && late(&e) && !too_late(chip) => {
                chip.over()?;
                continue;
            }
            r => r?,
        }
        if h[..4] != [0; 4] {
            chip.line.read_exact(&mut h[12..])?;
        }
        let n = |i: usize| u32::from_le_bytes(h[i..i + 4].try_into().unwrap());
        let mut b = vec![0; n(4) as usize];
        chip.line.read_exact(&mut b)?;
        chip.message(n(0), u64::from_le_bytes(h[8..].try_into().unwrap()), &b)?;
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let path = args.next().expect("fake-chip SOCKET [SECONDS [PLUG]]");
    let mut seconds = || args.next().map(|s| Duration::from_secs(s.parse().expect("seconds")));
    let (limit, delay) = (seconds(), seconds().unwrap_or_default());
    let socket = UnixListener::bind(&path).unwrap_or_else(|e| panic!("{path}: {e}"));
    let (line, _) = socket.accept().expect("a connection");
    let mut chip = Chip::from_env(line, delay);
    let why = chip.hello().and_then(|_| serve(&mut chip, limit)).unwrap_err();
    // QEMU has ended, which is the end of every good session.
    let gone = matches!(why.kind(), ErrorKind::UnexpectedEof | ErrorKind::BrokenPipe | ErrorKind::ConnectionReset);
    let (faults, errors) = (chip.lumin.faults, chip.life.as_ref().map_or(0, |l| l.errors));
    if let Some(l) = &chip.life {
        println!("END: {}", l.state());
    }
    println!("END: {} ({why}), {faults} wrong questions to Lumin, {errors} wrong steps of the program", if gone { "QEMU has ended" } else { "stopped" });
    if gone && faults == 0 && errors == 0 { ExitCode::SUCCESS } else { ExitCode::FAILURE }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_names_its_length_in_two_halves() {
        let head = [0x81, 9, 0, 0, 0, 0, 0, 0, 1, 0];
        assert_eq!(wanted(&head), 0x10000);
        let r = reply(&head, STALL, &[7; 0x10203]);
        assert_eq!((r[0], r[1], wanted(&r), r.len()), (0x81, STALL, 0x10203, 0x1020d));
    }

    #[test]
    fn only_fastboot_and_lumin_have_a_serial_number() {
        assert_eq!(answer(true, 0x80, 6, 0x303), Some(text(SERIAL)));
        assert_eq!(answer(false, 0x80, 6, 0x303), Some(vec![4, 3, 9, 4]));
        assert_eq!(answer(false, 0xc0, 0x20, 0), None);
    }
}
