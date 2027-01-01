//! The headset with Lumin running: its USB bridge, by the rules seen on real ones.
//!
//! Descriptors: as a real headset showed them to Linux with two interfaces. With one interface, as
//! before the first computer signs on after a start: put together from the same parts.
//!
//! It takes only the services that the app has. Any other name is written down as a fault: one of them
//! burns a fuse on a real headset. The settings are in the README.
use phydre_unlock::{lumin::prepare, mldb::link::SHA1_PREFIX};
use rsa::{BigUint, Pkcs1v15Sign, RsaPublicKey};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    time::{Duration, Instant},
};
use usb_sim::{number, on, synth::RELEASE, SERIAL};

const GAME: &str = "com.magicleap.dcapairing";
const DEVICE: [u8; 18] = [0x12, 1, 0x10, 2, 0, 0, 0, 0x40, 0x55, 0x2c, 0, 0xa1, 4, 4, 1, 2, 3, 1];
const BOS: [u8; 22] = [5, 15, 22, 0, 2, 7, 16, 2, 6, 0, 0, 0, 10, 16, 3, 0, 15, 0, 1, 1, 0xf4, 1];
/// With this request Windows asks for Microsoft's own descriptors. Any number would do.
const MS_VENDOR: u8 = 0x20;

fn part(number: u8, kind: u8, text: u8) -> [u8; 23] {
    let e = number + 1;
    [9, 4, number, 0, 2, 0xff, kind, 1, text, 7, 5, e, 2, 0, 2, 0, 7, 5, 0x80 | e, 2, 0, 2, 0]
}

/// Microsoft OS 1.0, the string 0xEE: "ask me with MS_VENDOR".
fn ms_string() -> Vec<u8> {
    let mut v = super::text("MSFT100");
    v.extend([MS_VENDOR, 0]);
    v[0] = v.len() as u8;
    v
}

/// Its "extended compat ID": Windows shall take WinUSB for each interface.
fn ms_compat(interfaces: u8) -> Vec<u8> {
    let mut v = (16 + 24 * interfaces as u32).to_le_bytes().to_vec();
    v.extend([0, 1, 4, 0, interfaces, 0, 0, 0, 0, 0, 0, 0]);
    for i in 0..interfaces {
        v.extend([i, 1]);
        v.extend(b"WINUSB\0\0");
        v.extend([0; 14]);
    }
    v
}

type Command = [u8; 4];

#[derive(Default)]
struct Stream {
    theirs: u32,
    /// What it still has to say, and that it then hangs up.
    say: VecDeque<Vec<u8>>,
    close: bool,
    /// Said, and not yet acknowledged.
    due: bool,
    sync: bool,
    input: Vec<u8>,
    file: Option<(String, Vec<u8>)>,
}

/// One interface.
#[derive(Default)]
struct Side {
    guardian: bool,
    head: Option<Vec<u8>>,
    out: VecDeque<Vec<u8>>,
    signed_on: bool,
    streams: BTreeMap<u32, Stream>,
}

/// How it behaves. All of it from the environment, see the README.
#[derive(Default)]
struct Manner {
    agree: u64,
    away: u64,
    battery: u64,
    nap: Option<u64>,
    pipe_once: Option<u64>,
    nonsense: bool,
    cling: bool,
    winusb: bool,
    unanswered: bool,
    crash: Option<String>,
    release: String,
}

impl Manner {
    fn from_env() -> Manner {
        Manner {
            agree: number("AGREE").unwrap_or(4),
            away: number("AWAY").unwrap_or(3),
            battery: number("BATTERY").unwrap_or(76),
            nap: number("NAP"),
            pipe_once: number("PIPE_ONCE"),
            nonsense: on("NONSENSE"),
            cling: on("CLING"),
            winusb: on("WINUSB"),
            unanswered: on("UNANSWERED_INSTALL"),
            crash: std::env::var("CRASH_APP").ok(),
            release: std::env::var("RELEASE").unwrap_or(RELEASE.into()),
        }
    }
}

pub struct Lumin {
    manner: Manner,
    /// The bridge proper is there beside the program that asks for trust.
    two: bool,
    sides: Vec<Side>,
    trusted: Vec<RsaPublicKey>,
    /// Somebody thinks about this key: until then, on this side.
    asked: Option<(Instant, usize, RsaPublicKey)>,
    /// It leaves the bus then, and comes back after so long.
    pub leave: Option<(Instant, Duration)>,
    /// Package name, and whether it is a "Debug" one.
    apps: BTreeMap<String, bool>,
    running: BTreeSet<String>,
    staged: BTreeMap<String, Vec<u8>>,
    /// Lines that the log has besides the usual ones.
    noted: Vec<String>,
    /// What the root shell said last. Empty: it was never asked.
    answer: Vec<u8>,
    restarting: bool,
    /// It comes back as the chip in recovery mode.
    pub to_recovery: bool,
    /// The stream that asked for the restart.
    last: (u32, u32),
    services: u64,
    /// The next read at this endpoint gets a stall instead of an answer.
    stall: Option<u8>,
    pub faults: u32,
}

/// Android's form of a public key.
fn key(d: &[u8]) -> Option<RsaPublicKey> {
    let text = std::str::from_utf8(d).ok()?.split(' ').next()?;
    let val = |c: u8| match c { b'A'..=b'Z' => c - 65, b'a'..=b'z' => c - 71, b'0'..=b'9' => c + 4, b'+' => 62, _ => 63 } as u32;
    let raw: Vec<u8> = text.trim_end_matches('=').as_bytes().chunks(4).flat_map(|c| {
        let n = c.iter().fold(0, |n, x| n << 6 | val(*x)) << (6 * (4 - c.len()));
        n.to_be_bytes()[1..c.len()].to_vec()
    }).collect();
    (raw.len() == 524).then(|| RsaPublicKey::new(BigUint::from_bytes_le(&raw[8..264]), BigUint::from(65537u32)).ok())?
}

fn framed(text: &str, exit: u8) -> Vec<Vec<u8>> {
    let mut all: Vec<Vec<u8>> = text.as_bytes().chunks(4000).map(|t| [&[1][..], &(t.len() as u32).to_le_bytes(), t].concat()).collect();
    all.push(vec![3, 1, 0, 0, 0, exit]);
    all
}

/// An answer on a file stream.
fn failed(why: &str) -> Vec<u8> {
    [b"FAIL", &(why.len() as u32).to_le_bytes()[..], why.as_bytes()].concat()
}

impl Side {
    fn send(&mut self, cmd: &Command, a: u32, b: u32, data: &[u8]) {
        let c = u32::from_le_bytes(*cmd);
        let s: u32 = data.iter().map(|x| *x as u32).sum();
        self.out.push_back([c, a, b, data.len() as u32, s, !c].iter().flat_map(|w| w.to_le_bytes()).collect());
        if !data.is_empty() {
            self.out.push_back(data.to_vec());
        }
    }
    /// One piece at a time, as the real one.
    fn go_on(&mut self, ours: u32) {
        let Some(s) = self.streams.get_mut(&ours).filter(|s| !s.due) else { return };
        let theirs = s.theirs;
        if let Some(d) = s.say.pop_front() {
            s.due = true;
            self.send(b"WRTE", ours, theirs, &d);
        } else if s.close {
            self.streams.remove(&ours);
            self.send(b"CLSE", ours, theirs, b"");
        }
    }
}

impl Lumin {
    /// PARTS=2: another computer has signed on already.
    pub fn from_env() -> Lumin {
        Lumin::new(Manner::from_env(), number("PARTS") == Some(2))
    }
    fn new(manner: Manner, two: bool) -> Lumin {
        let mut l = Lumin {
            manner, two, sides: vec![], trusted: vec![], asked: None, leave: None,
            apps: [GAME, "com.magicleap.gallery"].map(|a| (a.to_string(), false)).into(),
            running: BTreeSet::new(), staged: BTreeMap::new(), noted: vec![], answer: vec![], restarting: false, to_recovery: false,
            last: (0, 0), services: 0, stall: None, faults: 0,
        };
        l.appear(two);
        l
    }
    /// It shows itself on the bus: after a start, or with the change that the first sign-on brings.
    fn appear(&mut self, two: bool) {
        (self.two, self.asked, self.leave, self.restarting, self.stall) = (two, None, None, false, None);
        self.sides = if two { vec![Side::default(), Side { guardian: true, ..Default::default() }] } else { vec![Side { guardian: true, ..Default::default() }] };
    }
    /// A start of Lumin. No app runs any more.
    pub fn start(&mut self) {
        self.running.clear();
        self.appear(false);
    }
    pub fn come_back(&mut self) {
        if self.restarting { self.start() } else { self.appear(true) }
    }
    fn fault(&mut self, what: &str) {
        self.faults += 1;
        println!("LUMIN: FAULT {what}");
    }
    /// What a waiting read gets when it leaves. With NONSENSE=1 not an error but 24 bytes that nobody
    /// meant: zeros after the yes to a pairing, and the last OKAY once more after "reboot:". That fits
    /// what the program reported on a real Windows 11; the bytes themselves were not recorded.
    pub fn last_words(&self) -> Option<Vec<u8>> {
        let (a, b) = self.last;
        let ok = u32::from_le_bytes(*b"OKAY");
        let again: Vec<u8> = [ok, a, b, 0, 0, !ok].iter().flat_map(|w| w.to_le_bytes()).collect();
        self.manner.nonsense.then(|| if self.restarting { again } else { vec![0; 24] })
    }
    /// Number, class, subclass and protocol of each interface.
    pub fn faces(&self) -> Vec<[u8; 4]> {
        self.sides.iter().enumerate().map(|(i, s)| [i as u8, 0xff, 0x44 + s.guardian as u8, 1]).collect()
    }
    pub fn answer(&self, kind: u8, request: u8, value: u16, index: u16) -> Option<Vec<u8>> {
        match (kind, request) {
            (0x80, 0) => return Some(vec![1, 0]),
            (0x81 | 0x82, 0) => return Some(vec![0, 0]),
            (0xc0, MS_VENDOR) if self.manner.winusb && index == 4 => return Some(ms_compat(self.sides.len() as u8)),
            (0x80, 6) => {}
            _ => return None,
        }
        match (value >> 8, value & 0xff) {
            (1, _) => Some(DEVICE.to_vec()),
            (2, 0) => {
                let mut c = vec![9, 2, 0, 0, self.sides.len() as u8, 1, 4, 0x80, 0xfa];
                for (i, s) in self.sides.iter().enumerate() {
                    c.extend(part(i as u8, 0x44 + s.guardian as u8, 5 + s.guardian as u8));
                }
                c[2] = c.len() as u8;
                Some(c)
            }
            (3, 0) => Some(vec![4, 3, 9, 4]),
            (3, 1) => Some(super::text("Magic Leap")),
            (3, 2) => Some(super::text("Magic Leap One Creator Edition")),
            (3, 3) => Some(super::text(SERIAL)),
            (3, 4) => Some(super::text("adb")),
            (3, 5) => Some(super::text("Magic Leap, Inc. MLDB")),
            (3, 6) => Some(super::text("Magic Leap, Inc. Guardian")),
            (3, 0xee) if self.manner.winusb => Some(ms_string()),
            (6, _) => Some(vec![10, 6, 0x10, 2, 0, 0, 0, 0x40, 1, 0]),
            (15, _) => Some(BOS.to_vec()),
            _ => None,
        }
    }
    /// Whether this read ends with a stall. Only once.
    pub fn stalls(&mut self, end: u8) -> bool {
        let yes = self.stall.take_if(|e| *e == end).is_some();
        if yes {
            println!("LUMIN: a stall instead of an answer");
        }
        yes
    }
    /// The next transfer for an endpoint.
    pub fn next(&mut self, end: u8, want: usize) -> Option<Vec<u8>> {
        let out = &mut self.sides.get_mut(((end & 0x7f) as usize).checked_sub(1)?)?.out;
        let d = out.front_mut()?;
        let n = d.len().min(want);
        let now: Vec<u8> = d.drain(..n).collect();
        if d.is_empty() {
            out.pop_front();
        }
        Some(now)
    }
    /// Time goes on. `true`: something may have changed.
    pub fn tick(&mut self) -> bool {
        let Some((_, i, k)) = self.asked.take_if(|a| a.0 <= Instant::now()) else { return false };
        println!("LUMIN: the person agrees");
        self.trusted.push(k);
        self.welcome(i);
        // Its yes is lost only when it leaves the bus right after it.
        if self.manner.nonsense && self.leave.is_some() {
            self.sides[i].out.clear();
        }
        true
    }
    fn welcome(&mut self, i: usize) {
        self.sides[i].signed_on = true;
        self.sides[i].send(b"CNXN", 0x0100_0000, 4096, b"device::ro.product.name=phaedra_full;\0");
        if !self.two && self.leave.is_none() {
            println!("LUMIN: the first sign-on since the start; the bridge comes up");
            self.leave = Some((Instant::now() + Duration::from_millis(700), Duration::from_secs(self.manner.away)));
        }
    }
    pub fn take(&mut self, end: u8, data: &[u8]) {
        let i = (end as usize).wrapping_sub(1);
        let Some(side) = self.sides.get_mut(i) else { return };
        let (h, d) = match side.head.take() {
            None if data.len() == 24 && data[12..16] != [0; 4] => return side.head = Some(data.to_vec()),
            None => (data.to_vec(), vec![]),
            Some(h) => (h, data.to_vec()),
        };
        if h.len() != 24 {
            return self.fault(&format!("a header of {} bytes", h.len()));
        }
        let w = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
        if w(3) as usize != d.len() || w(4) != d.iter().map(|x| *x as u32).sum::<u32>() {
            // The real one says nothing either.
            return self.fault("length or sum is wrong, dropped");
        }
        self.packet(i, &h[..4], w(1), w(2), d);
    }
    fn packet(&mut self, i: usize, cmd: &[u8], a: u32, b: u32, d: Vec<u8>) {
        let token = [7u8; 20];
        let side = &mut self.sides[i];
        match cmd {
            b"CNXN" => {
                side.streams.clear();
                side.signed_on = false;
                side.send(b"AUTH", 1, 0, &token);
            }
            b"AUTH" if a == 2 => {
                let how = || Pkcs1v15Sign { hash_len: Some(20), prefix: SHA1_PREFIX.into() };
                if self.trusted.iter().any(|k| k.verify(how(), &token, &d).is_ok()) {
                    self.welcome(i);
                } else {
                    println!("LUMIN: a key it does not know, interface {i}");
                    side.send(b"AUTH", 1, 0, &token);
                }
            }
            b"AUTH" if a == 3 && !side.guardian => println!("LUMIN: Received message with unexpected arg0=3"),
            b"AUTH" if a == 3 => match key(&d) {
                Some(k) if self.manner.agree > 0 => {
                    println!("LUMIN: shows the question");
                    self.asked = Some((Instant::now() + Duration::from_secs(self.manner.agree), i, k));
                }
                Some(_) => println!("LUMIN: shows the question, nobody answers"),
                None => self.fault("not a public key"),
            },
            _ if !side.signed_on => println!("LUMIN: not signed on, dropped"),
            b"OPEN" => {
                let name = String::from_utf8_lossy(&d[..d.len().saturating_sub(1)]).into_owned();
                self.open(i, a, &name);
            }
            b"OKAY" => {
                if let Some(s) = side.streams.get_mut(&b) {
                    s.due = false;
                }
                side.go_on(b);
            }
            b"CLSE" => _ = side.streams.remove(&b),
            b"WRTE" if side.streams.contains_key(&b) => {
                side.send(b"OKAY", b, a, b"");
                side.streams.get_mut(&b).unwrap().input.extend(d);
                self.sync(i, b);
                self.sides[i].go_on(b);
            }
            _ => println!("LUMIN: packet {} for nobody", String::from_utf8_lossy(cmd)),
        }
    }
    fn open(&mut self, i: usize, theirs: u32, name: &str) {
        println!("LUMIN: service {name}");
        self.services += 1;
        if self.manner.nap == Some(self.services) {
            println!("LUMIN: falls asleep");
            self.leave = Some((Instant::now() + Duration::from_millis(20), Duration::from_secs(25)));
        }
        // Trouble on the cable instead of the first answer.
        if self.manner.pipe_once == Some(self.services) {
            self.stall = Some(0x81 + i as u8);
        }
        let mut s = Stream { theirs, close: true, ..Default::default() };
        let Some(say) = self.serve(name, &mut s) else {
            self.fault("a service that the app must never ask for");
            return self.sides[i].send(b"CLSE", 0, theirs, b"");
        };
        s.say = say.into();
        let side = &mut self.sides[i];
        // Our own numbers are never those of the computer.
        let ours = 1000 + theirs;
        side.streams.insert(ours, s);
        side.send(b"OKAY", ours, theirs, b"");
        side.go_on(ours);
    }
    /// What a service says at once. `None`: there must be no such question.
    fn serve(&mut self, name: &str, s: &mut Stream) -> Option<Vec<Vec<u8>>> {
        let (service, rest) = name.split_once(':').unwrap_or((name, ""));
        let rest = rest.trim();
        let app = rest.trim_start_matches("-f ");
        let there = self.apps.contains_key(app);
        Some(match service {
            "getprop" if rest == "ro.build.fingerprint" => vec![format!("{}\n", self.manner.release).into_bytes()],
            "packagesv2" => framed(&self.apps.iter().map(|(a, debug)| format!("{a}  Debug {debug}\n")).collect::<String>(), 0),
            "psv2" if rest.is_empty() => framed(&self.list(), 0),
            "batteryv2" => framed(&format!("charge: {}%\n", self.manner.battery), 0),
            "logv2" if rest == "-d" => framed(&self.log(), 0),
            "launchv2" if there => {
                // The headset says "Success" also for an app that ends a moment later.
                if self.manner.crash.as_deref() == Some(app) {
                    println!("LUMIN: {app} ends at once");
                } else {
                    self.running.insert(app.into());
                }
                framed("Success\n", 0)
            }
            "terminatev2" if there => {
                self.running.remove(app);
                framed("Success\n", 0)
            }
            "uninstallv2" if self.apps.remove(rest).is_some() => {
                self.running.remove(rest);
                framed("Success\n", 0)
            }
            "launchv2" | "terminatev2" | "uninstallv2" => framed("Failure: no such package\n", 1),
            "installv2" => self.install(rest),
            "reboot" if rest.is_empty() => {
                println!("LUMIN: restarts");
                self.restarting = true;
                (self.last, s.close) = ((1000 + s.theirs, s.theirs), !self.manner.nonsense);
                self.leave = Some((Instant::now() + Duration::from_millis(500), Duration::from_secs(12)));
                vec![]
            }
            "reboot" if rest == "forced-recovery" => {
                println!("LUMIN: asked for recovery mode");
                // With CLING=1 it says yes and stays. The times were seen once on a real headset.
                if !self.manner.cling {
                    self.to_recovery = true;
                    self.leave = Some((Instant::now() + Duration::from_secs(6), Duration::from_millis(7500)));
                }
                vec![]
            }
            "sync" => {
                (s.sync, s.close) = (true, false);
                vec![]
            }
            _ => return None,
        })
    }
    fn list(&self) -> String {
        let one = |(i, a): (usize, &String)| format!("{}  {a}\n", 4000 + i);
        format!("PID  Package\n{}", self.running.iter().enumerate().map(one).collect::<String>())
    }
    /// Long enough to need many packets.
    fn log(&self) -> String {
        let usual = (0..3000).map(|n| format!("01-01 00:00:00.000  1000  1000 I imitation: line {n}\n"));
        usual.chain(self.noted.iter().cloned()).collect()
    }
    fn install(&mut self, rest: &str) -> Vec<Vec<u8>> {
        let update = rest.contains("-u ");
        let file = rest.rsplit('/').next().unwrap_or_default();
        let Some(d) = self.staged.remove(file) else { return framed("Failure: no such file\n", 1) };
        match prepare(d) {
            // Signed by the app before it came: otherwise the real one refuses.
            Ok(r) if r.signed_here => framed("Failure: not signed\n", 1),
            Ok(r) if self.apps.contains_key(&r.package) != update => framed("Failure: update flag does not fit\n", 1),
            Ok(r) => {
                println!("LUMIN: installed {} {}, update {update}", r.package, r.version);
                if self.manner.unanswered {
                    // Each line has a time of its own, as on a real one: the program looks for a new one.
                    let n = self.noted.len() + 1;
                    self.noted.push(format!(
                        "01-01 {:02}:{:02}:00.000   910   910 E PackageManagerService: PackageManagerService: No user input received for install certificate dialog\n",
                        n / 60, n % 60
                    ));
                }
                let text = format!("Successfully installed {}\n", r.package);
                self.apps.insert(r.package, true);
                framed(&text, 0)
            }
            Err(e) => framed(&format!("Failure: {e}\n"), 1),
        }
    }
    /// What came on a file stream, as far as it is complete.
    fn sync(&mut self, i: usize, ours: u32) {
        loop {
            let s = self.sides[i].streams.get_mut(&ours).unwrap();
            if !s.sync || s.input.len() < 8 {
                return;
            }
            let kind: Command = s.input[..4].try_into().unwrap();
            let size = u32::from_le_bytes(s.input[4..8].try_into().unwrap()) as usize;
            // For DONE it is a time.
            let size = if &kind == b"DONE" { 0 } else { size };
            if s.input.len() < 8 + size {
                return;
            }
            let body: Vec<u8> = s.input.drain(..8 + size).skip(8).collect();
            let said = match &kind {
                b"SEND" => {
                    let t = String::from_utf8_lossy(&body).into_owned();
                    s.file = Some((t.split(',').next().unwrap_or_default().into(), vec![]));
                    continue;
                }
                b"DATA" => {
                    if let Some(f) = &mut s.file {
                        f.1.extend(body);
                    }
                    continue;
                }
                b"DONE" => {
                    let (name, data) = s.file.take().unwrap_or_default();
                    self.stage(name, data);
                    b"OKAY\0\0\0\0".to_vec()
                }
                b"RECV" => {
                    let path = String::from_utf8_lossy(&body).into_owned();
                    match self.read(path.strip_prefix("/documents/C1/").unwrap_or("?")) {
                        Ok(d) => [d.chunks(65536).flat_map(|c| [b"DATA", &(c.len() as u32).to_le_bytes()[..], c].concat()).collect(), b"DONE\0\0\0\0".to_vec()].concat(),
                        Err(e) => failed(e),
                    }
                }
                other => return self.fault(&format!("file command {}", String::from_utf8_lossy(other))),
            };
            let s = self.sides[i].streams.get_mut(&ours).unwrap();
            s.say.extend(said.chunks(4096).map(<[u8]>::to_vec));
        }
    }
    fn stage(&mut self, name: String, data: Vec<u8>) {
        println!("LUMIN: file {name}, {} bytes", data.len());
        if name == "ra1c" {
            self.root(&String::from_utf8_lossy(&data));
        } else if name.ends_with(".mpk") {
            self.staged.insert(name, data);
        }
    }
    fn read(&self, name: &str) -> Result<Vec<u8>, &'static str> {
        match name {
            _ if self.answer.is_empty() => Err("No such file or directory"),
            "rS" => Ok(b"rS\n".to_vec()),
            "ra1o" => Ok(self.answer.clone()),
            _ => Err("No such file or directory"),
        }
    }
    /// The app's file: a mark, what makes rS, its helper for the way back, "echo ID", then the command.
    /// There is no shell behind it: it knows the answer to "id" and nothing else.
    fn root(&mut self, file: &str) {
        let parts: Vec<&str> = file.splitn(5, '\n').collect();
        let (["#ra1b", _, _, id, command], true) = (&parts[..], parts.len() == 5) else { return self.fault("not a root command of ours") };
        let Some(id) = id.strip_prefix("echo ") else { return self.fault("a root command without its number") };
        let text = if command.trim() == "id" { "uid=0(root) gid=0(root)\nrc=0\n" } else { "sh: the imitation has no shell\nrc=127\n" };
        self.answer = format!("{id}\n{text}").into_bytes();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phydre_unlock::lumin::{first_app, names, FIRST};

    fn said(l: &mut Lumin, service: &str) -> String {
        let parts = l.serve(service, &mut Stream::default()).expect("a service of the app");
        parts.iter().filter(|p| p[0] == 1).map(|p| String::from_utf8_lossy(&p[5..]).into_owned()).collect()
    }
    fn with(manner: Manner) -> Lumin {
        let mut l = Lumin::new(manner, true);
        l.apps.insert(FIRST.into(), true);
        l
    }

    #[test]
    fn lists_the_apps_that_run() {
        let mut l = with(Manner::default());
        assert_eq!(said(&mut l, "psv2:"), "PID  Package\n");
        for end in ["terminatev2: -f com.local.desktimer", "uninstallv2: com.local.desktimer"] {
            assert_eq!(said(&mut l, "launchv2: -f com.local.desktimer"), "Success\n");
            assert_eq!(said(&mut l, "psv2:"), "PID  Package\n4000  com.local.desktimer\n");
            said(&mut l, end);
            assert_eq!(said(&mut l, "psv2:"), "PID  Package\n");
        }
        assert!(said(&mut l, "launchv2: -f com.local.desktimer").starts_with("Failure"), "it is not there any more");
        assert!(!names(&said(&mut l, "packagesv2:")).iter().any(|a| a == FIRST));
    }

    #[test]
    fn only_a_restart_ends_the_apps() {
        let mut l = with(Manner::default());
        said(&mut l, "launchv2: -f com.local.desktimer");
        l.come_back();
        assert_eq!(l.running.len(), 1, "the bridge came up beside it");
        said(&mut l, "reboot:");
        l.come_back();
        assert!(l.running.is_empty() && l.faces().len() == 1);
    }

    #[test]
    fn an_app_can_end_at_once() {
        let mut l = with(Manner { crash: Some(FIRST.into()), ..Default::default() });
        assert_eq!(said(&mut l, "launchv2: -f com.local.desktimer"), "Success\n");
        assert_eq!(said(&mut l, "psv2:"), "PID  Package\n");
    }

    #[test]
    fn notes_an_unanswered_question() {
        const WORDS: &str = "No user input received for install certificate dialog";
        // The app's own key must not land in the home of whoever runs the tests.
        let home = std::env::temp_dir().join(format!("usb-sim-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        std::env::set_var("PHYDRE_CONFIG", &home);
        std::env::set_var("HOME", &home);
        let app = prepare(first_app().unwrap()).unwrap().data;
        for unanswered in [false, true] {
            let mut l = with(Manner { unanswered, ..Default::default() });
            let mut seen = BTreeSet::new();
            for _ in 0..2 {
                l.stage("a.mpk".into(), app.clone());
                assert!(said(&mut l, "installv2: -c -u /data/local/tmp/a.mpk").starts_with("Success"));
                seen.extend(said(&mut l, "logv2:-d").lines().rfind(|l| l.contains(WORDS)).map(str::to_string));
            }
            assert_eq!(seen.len(), if unanswered { 2 } else { 0 }, "a new line each time");
        }
        std::fs::remove_dir_all(home).unwrap();
    }

    #[test]
    fn names_winusb_only_when_told_to() {
        let plain = Lumin::new(Manner::default(), true);
        assert_eq!((plain.answer(0x80, 6, 0x3ee, 0), plain.answer(0xc0, MS_VENDOR, 0, 4)), (None, None));
        for two in [false, true] {
            let l = Lumin::new(Manner { winusb: true, ..Default::default() }, two);
            let s = l.answer(0x80, 6, 0x3ee, 0).unwrap();
            assert_eq!((s.len(), s[0], s[1], &s[2..6], s[16]), (18, 18, 3, &b"M\0S\0"[..], MS_VENDOR));
            let c = l.answer(0xc0, s[16], 0, 4).unwrap();
            assert_eq!((c.len(), c[0] as usize, c[8] as usize), (16 + 24 * l.sides.len(), c.len(), l.sides.len()));
            assert!(c[16..].chunks(24).enumerate().all(|(i, f)| f[0] == i as u8 && &f[2..10] == b"WINUSB\0\0"));
        }
    }

    #[test]
    fn stalls_once_at_the_chosen_service() {
        let mut l = with(Manner { pipe_once: Some(2), ..Default::default() });
        l.open(0, 1, "batteryv2:");
        assert!(!l.stalls(0x81));
        l.open(0, 2, "batteryv2:");
        assert!(!l.stalls(0x82) && l.stalls(0x81) && !l.stalls(0x81));
        assert_eq!(l.faults, 0);
    }

    #[test]
    fn an_unknown_service_is_a_fault() {
        let mut l = with(Manner::default());
        for (n, name) in ["oem:x", "reboot:other", "psv2:x", "shell:id"].iter().enumerate() {
            l.open(0, n as u32 + 1, name);
        }
        assert_eq!(l.faults, 4);
    }
}
