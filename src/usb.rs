//! The headset on the USB cable before Lumin runs: fastboot, recovery mode, one session.
use crate::{driver::{self, Entry}, job, way_in::{self, Chip}, Res};
use rusb::{Device, DeviceHandle, Direction, GlobalContext, TransferType};
use std::{thread::sleep, time::{Duration, Instant}};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Fastboot,
    Recovery,
    Lumin,
}

/// Why this computer cannot use a headset that it sees.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// Linux: the USB rule is missing.
    Permission,
    /// Windows: no driver is attached.
    Driver,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub mode: Mode,
    /// What it calls itself. Empty if this computer cannot tell.
    pub name: String,
    /// In fastboot and while Lumin runs. Recovery mode has none.
    pub serial: String,
    pub trouble: Option<Trouble>,
}

pub const IDS: [(u16, u16, Mode); 4] =
    [(0x2c55, 0xb100, Mode::Fastboot), (0x0955, 0x7818, Mode::Recovery), (0x2c55, 0xa100, Mode::Lumin), (0x2c55, 0xa101, Mode::Lumin)];

fn devices() -> Res<Vec<(Mode, Device<GlobalContext>)>> {
    let all = rusb::devices().map_err(|e| format!("cannot look at the USB ports: {e}"))?;
    Ok(all
        .iter()
        .filter_map(|d| {
            let x = d.device_descriptor().ok()?;
            let m = IDS.iter().find(|i| (i.0, i.1) == (x.vendor_id(), x.product_id()))?.2;
            Some((m, d))
        })
        .collect())
}

/// Name, serial number, and what is in the way.
type Details = (String, String, Option<Trouble>);

/// Looks without sending anything to the headset: the system read the names when it was plugged in.
#[cfg(target_os = "linux")]
fn details(_: Mode, d: &Device<GlobalContext>, _: &mut Option<Named>, _: bool) -> Details {
    let node = format!("/dev/bus/usb/{:03}/{:03}", d.bus_number(), d.address());
    let open = std::fs::OpenOptions::new().read(true).write(true).open(node);
    let trouble = open.is_err_and(|e| e.kind() == std::io::ErrorKind::PermissionDenied).then_some(Trouble::Permission);
    let ports: Vec<String> = d.port_numbers().unwrap_or_default().iter().map(u8::to_string).collect();
    let read = |what: &str| {
        let file = format!("/sys/bus/usb/devices/{}-{}/{what}", d.bus_number(), ports.join("."));
        std::fs::read_to_string(file).unwrap_or_default().trim().to_string()
    };
    (read("product"), read("serial"), trouble)
}

#[cfg(not(target_os = "linux"))]
fn details(m: Mode, d: &Device<GlobalContext>, known: &mut Option<Named>, used: bool) -> Details {
    let nothing = |t| (String::new(), String::new(), t);
    // The way in counts what the chip was asked. So a chip that waits for the next round is not
    // even opened; that the driver works is known by then.
    if m == Mode::Recovery && used {
        return nothing(None);
    }
    match d.open() {
        Ok(_) if m == Mode::Recovery => nothing(None),
        Ok(h) => {
            // While Lumin runs it is asked now and then: after a swap another one may have the
            // same place. In fastboot always, because the changes go by this number.
            let fresh = |k: &&Named| m == Mode::Lumin && k.0 == place(d) && k.3.elapsed() < Duration::from_secs(5);
            if let Some((_, name, serial, _)) = known.as_ref().filter(fresh) {
                return (name.clone(), serial.clone(), None);
            }
            let Ok(x) = d.device_descriptor() else { return nothing(None) };
            let clean = |t: rusb::Result<String>| t.unwrap_or_default().trim().to_string();
            let (name, serial) = (clean(h.read_product_string_ascii(&x)), clean(h.read_serial_number_string_ascii(&x)));
            if m == Mode::Lumin && !serial.is_empty() {
                *known = Some((place(d), name.clone(), serial.clone(), Instant::now()));
            }
            (name, serial, None)
        }
        Err(rusb::Error::NotSupported | rusb::Error::NotFound) => nothing(Some(Trouble::Driver)),
        Err(rusb::Error::Access) => nothing(if cfg!(windows) { None } else { Some(Trouble::Permission) }),
        Err(_) => nothing(None),
    }
}

/// How far a session is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Asked the headset to go into recovery mode.
    Entering,
    /// The way in, 0 to 1. Takes about 100 seconds.
    Opening(f32),
    /// Our program runs; so many bytes came back.
    Running(usize),
}

pub enum Outcome {
    /// Our program never started, so nothing was read or written.
    Miss(String),
    /// It started. What it said, maybe incomplete.
    Ran(Vec<u8>),
    /// The program that waited did not take all of the job, so nothing of it was done.
    Closed(String),
}

pub trait Headset {
    fn seen(&mut self) -> Res<Vec<Seen>>;
    /// From fastboot into recovery mode, runs one program, returns its answer.
    /// `again`: it already waits there, see `back`. If the last job said so, the program itself
    /// waits, and only gets the new job.
    fn session(&mut self, program: &[u8], again: bool, progress: &mut dyn FnMut(Progress)) -> Res<Outcome>;
    /// How many places the way in of the last session took, for the journal. `None`: it needed none.
    fn asked(&self) -> Option<usize> {
        None
    }
    /// The next session begins at a running headset that trusts this computer: it is asked over its
    /// own USB service to restart into recovery mode, and nobody has to hold the buttons.
    fn leave_lumin(&mut self);
    /// Right after a job that ended with `End::Wait` or `End::Recovery`: can the next session
    /// begin? After a restart into recovery mode this waits for it.
    /// `false`: it did not come, so the next session needs a hand on the buttons as always.
    fn back(&mut self) -> Res<bool>;
}

#[derive(Default)]
pub struct Usb {
    /// Where the last program spoke to us, and the number of its chip.
    last: Option<(Place, [u8; 16])>,
    /// A running headset that was asked for its name already.
    known: Option<Named>,
    /// Our program waits at the other end for one more job. The connection stays open for it:
    /// opening it again would reset it.
    open: Option<Port>,
    /// The next session starts at a running headset, see `leave_lumin`.
    from_lumin: bool,
    /// How far the way in has to move on here, if a miss showed that it is not the usual count.
    /// From a running headset it can be another one than with the buttons, so each has its own.
    places: [Option<usize>; 2],
    /// How many the last way in took, if it opened.
    asked: Option<usize>,
    /// Since when Windows shows the headset without a driver.
    bare: Option<Instant>,
}

struct Port {
    /// The chip's own number. Never shown or kept: it belongs to one headset.
    number: [u8; 16],
    handle: DeviceHandle<GlobalContext>,
    input: u8,
    output: u8,
}

const fn ms(n: u64) -> Duration {
    Duration::from_millis(n)
}
fn text(e: rusb::Error) -> String {
    e.to_string()
}

/// Windows can call a transfer done that nobody took until its time was over: tx2hax saw it with
/// questions, and Windows 11 in a virtual machine does it with everything. What the chip takes, it
/// takes in a moment, so the time tells.
fn in_time<T>(begin: Instant, t: u64, r: rusb::Result<T>) -> rusb::Result<T> {
    if cfg!(windows) && r.is_ok() && begin.elapsed() >= ms(t - t / 20) { Err(rusb::Error::Timeout) } else { r }
}

impl Chip for Port {
    fn send(&mut self, d: &[u8], t: u64) -> Res<()> {
        let begin = Instant::now();
        match in_time(begin, t, self.handle.write_bulk(self.output, d, ms(t))) {
            Ok(n) if n == d.len() => Ok(()),
            Ok(n) => Err(format!("only {n} of {} bytes were taken", d.len())),
            Err(e) => Err(text(e)),
        }
    }
    fn receive(&mut self, buf: &mut [u8], t: u64) -> Res<usize> {
        let begin = Instant::now();
        in_time(begin, t, self.handle.read_bulk(self.input, buf, ms(t))).map_err(text)
    }
    fn ask(&mut self, kind: u8, request: u8, value: u16, index: u16, len: usize, t: u64) -> Res<()> {
        let begin = Instant::now();
        in_time(begin, t, self.handle.read_control(kind, request, value, index, &mut vec![0; len], ms(t))).map(drop).map_err(text)
    }
    fn tell(&mut self, kind: u8, request: u8, value: u16, index: u16, t: u64) -> Res<()> {
        let begin = Instant::now();
        in_time(begin, t, self.handle.write_control(kind, request, value, index, &[], ms(t))).map(drop).map_err(text)
    }
}

/// Asks a fresh chip for its two names, four questions in all. The answers do not matter, their
/// number does: the chip counts them, also before the reset, and tx2hax, whose counts way_in.rs
/// uses, asks them too.
fn names(d: &Device<GlobalContext>, handle: &DeviceHandle<GlobalContext>) -> Res<()> {
    let about = d.device_descriptor().map_err(text)?;
    handle.read_product_string_ascii(&about).map_err(text)?;
    handle.read_manufacturer_string_ascii(&about).map_err(text)?;
    Ok(())
}

/// Opens the chip in recovery mode and reads its number, which it sends once.
/// `fresh`: the chip's own code answers, not a program of ours, and nobody asked it its names yet.
fn recovery(fresh: &mut bool) -> Res<Port> {
    let all: Vec<_> = devices()?.into_iter().filter(|d| d.0 == Mode::Recovery).collect();
    let [(_, d)] = &all[..] else { return Err(format!("{} chips in recovery mode", all.len())) };
    let config = d.active_config_descriptor().map_err(text)?;
    let handle = d.open().map_err(text)?;
    // The counts in way_in.rs belong to this very beginning.
    if *fresh {
        names(d, &handle)?;
        *fresh = false;
    }
    handle.reset().map_err(text)?;
    handle.set_active_configuration(config.number()).map_err(text)?;
    for i in config.interfaces().flat_map(|i| i.descriptors().collect::<Vec<_>>()) {
        let end = |way| i.endpoint_descriptors().find(|e| e.transfer_type() == TransferType::Bulk && e.direction() == way).map(|e| e.address());
        if let ((0xff, 0xff), Some(input), Some(output)) = ((i.class_code(), i.sub_class_code()), end(Direction::In), end(Direction::Out)) {
            handle.claim_interface(i.interface_number()).map_err(text)?;
            handle.set_alternate_setting(i.interface_number(), i.setting_number()).map_err(text)?;
            let mut p = Port { number: [0; 16], handle, input, output };
            let mut number = [0; 16];
            return match p.receive(&mut number, 4000)? {
                16 => Ok(Port { number, ..p }),
                n => Err(format!("the chip's number has {n} bytes")),
            };
        }
    }
    Err("the chip shows no recovery interface".into())
}

/// `hopeless`: whether to stop before the time is over.
fn recovery_within(mut fresh: bool, limit: Duration, hopeless: &mut dyn FnMut() -> bool) -> Res<Port> {
    let start = Instant::now();
    loop {
        match recovery(&mut fresh) {
            Err(_) if start.elapsed() < limit && !hopeless() => sleep(ms(250)),
            r => return r,
        }
    }
}

/// Why a try could not work, and says nothing about the way in. Not counted as a miss.
pub const NO_DRIVER: &str = "Windows has no driver for the recovery mode yet";
/// The same: it still runs, so nothing was tried.
pub const LUMIN_STAYS: &str = "The running headset did not go into recovery mode";

/// Windows needs a moment for every new device, also when all is well.
pub const PATIENCE: Duration = ms(3000);

/// On the cable and without a driver. libusb does not even list it.
pub fn bare(entries: &[Entry]) -> Option<&Entry> {
    entries.iter().find(|e| e.here && !e.ready())
}

/// Adds what only Windows sees. `long`: it has been without a driver for a while.
/// The headset must be in fastboot to go on, so there is the time to ask for the driver that
/// recovery mode will need: otherwise the first try, two buttons and all, is lost to it.
fn add_trouble(seen: &mut Vec<Seen>, entries: &[Entry], helping: bool, long: bool) {
    if let Some(e) = bare(entries).filter(|e| long && !seen.iter().any(|s| s.mode == e.mode)) {
        seen.push(Seen { mode: e.mode, name: String::new(), serial: String::new(), trouble: Some(Trouble::Driver) });
    }
    if !helping && !entries.iter().any(|e| e.mode == Mode::Recovery && e.ready()) {
        seen.iter_mut().filter(|s| s.mode == Mode::Fastboot && s.trouble.is_none()).for_each(|s| s.trouble = Some(Trouble::Driver));
    }
}

/// Does a try on Windows begin as usual? Counted on Windows 11 26H2 with an imitation of the chip:
/// usually it uses 28 places before our own questions.
#[derive(Clone, Copy, Default, Debug)]
struct Greeting {
    /// Windows never met such a chip, at any port. It then asks once more, whether the chip brings
    /// settings of its own: two places.
    first: bool,
    /// The chip was seen without a driver.
    bare: bool,
    /// When the chip was not in Windows' list for the last time, and whether it was there since.
    /// While Windows installs a driver, asking for the list can take until that is done.
    absent: Option<Instant>,
    there: bool,
    /// From then until we could open it. The list names the driver seconds before that has
    /// started, so it does not tell the end.
    took: Duration,
}

/// If the driver comes later than this, Windows has put the port to sleep and greets the chip a
/// second time: five places more. Seen after 12.7 s and later, not after 10 s and less.
const ASLEEP: Duration = ms(11_500);

impl Greeting {
    fn look(&mut self, entries: &[Entry]) {
        for e in entries.iter().filter(|e| e.mode == Mode::Recovery && e.here) {
            self.there = true;
            self.bare |= !e.ready();
        }
        if !self.there {
            self.absent = Some(Instant::now());
        }
    }
    fn opened(&mut self) {
        self.took = self.absent.map_or(Duration::ZERO, |s| s.elapsed());
    }
    fn late(self) -> bool {
        self.took >= ASLEEP
    }
    /// The count for this try.
    fn places(self, usual: usize) -> usize {
        let more = if self.first { 2 } else { 0 } + if self.late() { 5 } else { 0 };
        if usual > more + 1 { usual - more } else { usual + 30 - more }
    }
}

/// On Windows the count belongs to the computer and its driver, and the command line starts anew
/// for every job. So what a miss taught is kept. On Linux it is the usual one, but for a stray.
/// `cable`: the headset came from Lumin, not by the buttons. On the first real Windows such a try
/// missed as if the count were another one, and what it taught then spoiled the tries by the buttons.
fn places_file(cable: bool) -> Option<std::path::PathBuf> {
    cfg!(windows).then(|| crate::files::config().join(if cable { "way-in-cable" } else { "way-in" }))
}
fn kept_places(cable: bool) -> Option<usize> {
    parse_places(&std::fs::read_to_string(places_file(cable)?).ok()?)
}
/// What this way learned itself, else what the buttons learned, else the usual count.
fn places_for(cable: bool, learned: [Option<usize>; 2], kept: impl Fn(bool) -> Option<usize>) -> usize {
    let one = |c: bool| learned[c as usize].or_else(|| kept(c));
    one(cable).or_else(|| one(false)).unwrap_or(way_in::PLACES)
}
fn parse_places(text: &str) -> Option<usize> {
    text.trim().parse().ok().filter(|n| (2..way_in::TOO_MANY).contains(n))
}
/// If it cannot be kept, the next program costs one try more.
fn keep_places(cable: bool, n: usize) {
    if let Some(p) = places_file(cable) {
        let _ = crate::files::replace(&p, &format!("{n}\n"));
    }
}

/// A headset is in fastboot or in recovery mode, whoever sent it there.
pub fn waits() -> bool {
    // Without a driver only Windows' own list has it.
    devices().is_ok_and(|all| all.iter().any(|d| d.0 != Mode::Lumin))
        || driver::entries().is_some_and(|all| all.iter().any(|e| e.here && e.mode != Mode::Lumin))
}

/// Fastboot's one command that we use. The headset then restarts into recovery mode.
fn enter_recovery() -> Res<()> {
    let all: Vec<_> = devices()?.into_iter().filter(|d| d.0 == Mode::Fastboot).collect();
    let [(_, d)] = &all[..] else { return Err("the headset left fastboot".into()) };
    let handle = d.open().map_err(text)?;
    handle.claim_interface(0).map_err(text)?;
    handle.write_bulk(1, b"reboot-forced-recovery", ms(8000)).map_err(|e| format!("fastboot does not listen ({e})"))?;
    loop {
        let mut b = [0; 64];
        let n = handle.read_bulk(0x81, &mut b, ms(8000)).map_err(|e| format!("fastboot does not answer ({e})"))?;
        match &b[..n.min(4)] {
            b"OKAY" => return Ok(()),
            b"FAIL" => return Err(format!("fastboot refused: {}", String::from_utf8_lossy(&b[4..n]))),
            _ => {}
        }
    }
}

/// Percent of battery below which we do not send a headset away: it should not run flat in the middle.
const LEAST: u8 = 20;

/// With the buttons nobody can know; here the headset says it. An answer that we cannot read is no reason to stop.
fn too_low(battery: &str) -> Option<u8> {
    crate::about::percent(battery).filter(|b| *b < LEAST)
}

/// The same from Lumin, for a headset that trusts this computer. It left USB after about 6 seconds
/// and was in recovery mode after 14 (one headset, once).
fn leave_lumin(look: &mut dyn FnMut()) -> Res<()> {
    let stays = |why: String| format!("{LUMIN_STAYS} ({why})");
    let runs = || devices().map(|all| all.iter().filter(|d| d.0 == Mode::Lumin).count());
    if runs()? != 1 {
        return Err(stays("it is not the only one that runs on the cable".into()));
    }
    // The connection ends here, or it would hold the device while it goes.
    let link = crate::mldb::first_accepted(&crate::mldb::known_keys(), &mut 0, crate::mldb::usb::connect).map_err(|e| stays(e.to_string()))?;
    let mut device = crate::mldb::Device::new(link);
    if let Some(b) = device.battery().ok().and_then(|t| too_low(&t)) {
        return Err(stays(format!("its battery is at {b}%, please charge it to 50% first")));
    }
    device.recovery().map_err(|e| stays(e.to_string()))?;
    drop(device);
    let begin = Instant::now();
    // While a device comes and goes, one look may fail.
    while runs().unwrap_or(1) > 0 {
        if begin.elapsed() > ms(60_000) {
            return Err(stays("it still runs after a minute".into()));
        }
        look();
        sleep(ms(100));
    }
    Ok(())
}

fn ends(answer: &[u8], word: &str) -> bool {
    // "ML1 DONE 01234567" and the end of the line.
    let line = &answer[answer.len().saturating_sub(19)..];
    line.starts_with(word.as_bytes()) && line.ends_with(b"\r\n")
}

fn done(answer: &[u8]) -> bool {
    ends(answer, "ML1 DONE ")
}

/// The program's last line has come.
pub fn complete(answer: &[u8]) -> bool {
    done(answer) || ends(answer, "ML1 STOP ")
}

/// Everything until the program's last line, or until it falls silent.
fn listen(chip: &mut Port, progress: &mut dyn FnMut(Progress)) -> Vec<u8> {
    let mut answer = vec![];
    let mut buf = vec![0; 0x10000];
    while !complete(&answer) {
        match chip.receive(&mut buf, 60_000) {
            Ok(n) => answer.extend(&buf[..n]),
            Err(_) => break,
        }
        progress(Progress::Running(answer.len()));
    }
    answer
}

const LETTER_TIME: Duration = ms(10_000);

/// What became of a job that was sent to the waiting program. It does nothing before it has all.
#[derive(Debug, PartialEq)]
enum Taken {
    Whole,
    No(String),
    /// It may have all of it, so it may have changed something.
    Unknown,
}

fn taken(r: rusb::Result<usize>, all: usize, after: Duration) -> Taken {
    match r {
        // See `in_time`. Here it matters which of the two it was, and nobody can tell.
        Ok(n) if n == all && cfg!(windows) && after + ms(500) >= LETTER_TIME => Taken::Unknown,
        Ok(n) if n == all => Taken::Whole,
        Ok(n) => Taken::No(format!("it took {n} of {all} bytes")),
        // Windows also calls other troubles a timeout, and those come early.
        Err(rusb::Error::Timeout) if after + ms(500) >= LETTER_TIME => Taken::No("it took nothing".into()),
        Err(_) => Taken::Unknown,
    }
}

impl Headset for Usb {
    fn seen(&mut self) -> Res<Vec<Seen>> {
        let (all, used) = (devices()?, self.last.is_some());
        if !all.iter().any(|(m, d)| *m == Mode::Lumin && self.known.as_ref().is_some_and(|k| k.0 == place(d))) {
            self.known = None;
        }
        let mut seen: Vec<_> = all
            .iter()
            .map(|(mode, d)| {
                let (name, serial, trouble) = details(*mode, d, &mut self.known, used);
                Seen { mode: *mode, name, serial, trouble }
            })
            .collect();
        if let Some(entries) = driver::entries() {
            let long = self.long_bare(&entries);
            add_trouble(&mut seen, &entries, driver::helping(), long);
        }
        Ok(seen)
    }

    fn asked(&self) -> Option<usize> {
        self.asked
    }

    fn leave_lumin(&mut self) {
        self.from_lumin = true;
    }

    fn session(&mut self, program: &[u8], again: bool, progress: &mut dyn FnMut(Progress)) -> Res<Outcome> {
        self.asked = None;
        if let Some(mut chip) = self.open.take().filter(|_| again) {
            progress(Progress::Running(0));
            // Nobody sent the job for an hour, or somebody switched the headset off and on.
            // One look may fail, so there are three.
            let all = (0..3).find_map(|_| devices().map_err(|_| sleep(ms(200))).ok()).unwrap_or_default();
            if !all.iter().any(|(m, d)| *m == Mode::Recovery && self.last.is_some_and(|l| l.0 == place(d))) {
                return Ok(Outcome::Closed("it does not wait any more".into()));
            }
            let letter = job::letter(program);
            let begin = Instant::now();
            let r = chip.handle.write_bulk(chip.output, &letter, LETTER_TIME);
            return Ok(match taken(r, letter.len(), begin.elapsed()) {
                Taken::Whole => Outcome::Ran(listen(&mut chip, progress)),
                Taken::No(why) => Outcome::Closed(why),
                Taken::Unknown => Outcome::Ran(vec![]),
            });
        }
        if let Err(e) = self.run(program, again, progress) {
            return Ok(Outcome::Miss(e));
        }
        // From here on the program may have run, whatever else happens.
        progress(Progress::Running(0));
        let Ok(mut chip) = recovery_within(false, ms(60_000), &mut || false) else { return Ok(Outcome::Ran(vec![])) };
        self.last = Some((place(&chip.handle.device()), chip.number));
        let answer = listen(&mut chip, progress);
        if job::waits(program) && done(&answer) {
            self.open = Some(chip);
        }
        Ok(Outcome::Ran(answer))
    }

    fn back(&mut self) -> Res<bool> {
        if self.open.is_some() {
            return Ok(true);
        }
        let Some((old, _)) = self.last else { return Ok(false) };
        let (begin, mut gone) = (Instant::now(), false);
        while begin.elapsed() < Duration::from_secs(25) {
            // While a device comes and goes, one look may fail.
            let Ok(all) = devices() else {
                sleep(ms(50));
                continue;
            };
            if all.iter().any(|d| d.0 != Mode::Recovery) {
                return Ok(false);
            }
            match all.first() {
                // Some computers give the same number again, so its absence counts too.
                Some((_, d)) if gone || place(d) != old => {
                    sleep(ms(2000));
                    return Ok(true);
                }
                Some(_) => {}
                None => gone = true,
            }
            sleep(ms(50));
        }
        Ok(false)
    }

}

/// Bus and number on it. A device that signs on again gets another number.
type Place = (u8, u8);
/// Place, name, serial number, and when it said so.
type Named = (Place, String, String, Instant);
fn place(d: &Device<GlobalContext>) -> Place {
    (d.bus_number(), d.address())
}

impl Usb {
    fn long_bare(&mut self, entries: &[Entry]) -> bool {
        if bare(entries).is_none() {
            self.bare = None;
            return false;
        }
        self.bare.get_or_insert_with(Instant::now).elapsed() >= PATIENCE
    }

    /// From fastboot into recovery mode, unless it waits there already, and lets one program run.
    fn run(&mut self, program: &[u8], again: bool, progress: &mut dyn FnMut(Progress)) -> Res<Place> {
        progress(Progress::Entering);
        // Nobody needs it any more, and it would be in the way.
        self.open = None;
        let before = self.last.take().filter(|_| again);
        let mut greeting = Greeting::default();
        let look = |g: &mut Greeting| driver::entries().inspect(|all| g.look(all));
        let cable = !again && std::mem::take(&mut self.from_lumin);
        if !again {
            greeting.first = !driver::met();
            if cable {
                leave_lumin(&mut || drop(look(&mut greeting)))?;
            } else {
                enter_recovery()?;
            }
            look(&mut greeting);
            let begin = Instant::now();
            while begin.elapsed() < ms(3000) {
                look(&mut greeting);
                sleep(ms(100));
            }
        }
        self.bare = None;
        let mut without = |helped: bool| {
            look(&mut greeting).is_some_and(|all| self.long_bare(&all) && !(helped && driver::helping()))
        };
        // The helper may still bring the driver, so then the whole time is used.
        let mut chip = recovery_within(true, ms(30_000), &mut || without(true))
            .map_err(|e| if without(false) { NO_DRIVER.into() } else { format!("recovery mode did not come up ({e})") })?;
        greeting.opened();
        // In recovery mode a headset shows no serial number, only this.
        if again && before.is_none_or(|b| b.1 != chip.number) {
            return Err("this is not the headset from before".into());
        }
        let place = place(&chip.handle.device());
        let mut last = -1.0;
        let places = greeting.places(places_for(cable, self.places, kept_places));
        crate::words::way_in_began();
        way_in::open(&mut chip, program, places, &mut |p| {
            if p - last >= 0.005 || p >= 1.0 {
                last = p;
                progress(Progress::Opening(p));
            }
        })
        .map_err(|m| {
            let mut more = String::new();
            if greeting.first || greeting.bare || greeting.late() {
                // It teaches nothing about the next try, which begins as usual.
                more = format!(". Windows {} during this try and took {} s for it", if greeting.first { "met the chip for the first time" } else { "got the driver" }, greeting.took.as_secs());
            } else if let Some(n) = m.places {
                self.places[cable as usize] = Some(n);
                keep_places(cable, n);
                more = format!(". The next try {}asks {}", if cable { "over the cable " } else { "" }, way_in::in_questions(n));
            }
            format!("mark {} of 10: {}{more}", m.mark, m.why)
        })?;
        self.asked = Some(places);
        Ok(place)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_nearly_empty_headset_is_not_sent_away() {
        assert_eq!(["charge: 19%\n", "charge: 20%\n", "charge: 100%", "no idea", ""].map(too_low), [Some(19), None, None, None, None]);
    }

    #[test]
    fn an_unusual_greeting_asks_less() {
        let entry = |mode, here, driver: &str| Entry { id: (0, 0), mode, here, problem: 28, driver: driver.into(), named: true };
        let seen = |all: &[Entry]| {
            let mut g = Greeting::default();
            g.look(all);
            assert!(g.there != g.absent.is_some());
            (g.bare, g.there)
        };
        assert_eq!(seen(&[]), (false, false));
        assert_eq!(seen(&[entry(Mode::Recovery, false, "")]), (false, false), "only remembered");
        assert_eq!(seen(&[entry(Mode::Fastboot, true, "")]), (false, false));
        assert_eq!(seen(&[entry(Mode::Recovery, true, "WINUSB")]), (false, true));
        assert_eq!(seen(&[entry(Mode::Recovery, true, "")]), (true, true));
        // As counted: places before + places asked = 76, or 30 more or less.
        for (before, first, bare, took) in [(28, false, false, 3), (28, false, true, 5), (30, true, true, 10), (33, false, true, 13), (35, true, true, 27)] {
            let g = Greeting { first, bare, took: ms(took * 1000), ..Default::default() };
            assert_eq!(before + g.places(48), 76);
            for usual in 2..80 {
                assert!((2..80).contains(&g.places(usual)) && (usual + 30 - g.places(usual)) % 30 == before - 28);
            }
        }
    }

    #[test]
    fn only_windows_is_not_believed_after_the_full_time() {
        let long_ago = Instant::now() - ms(1000);
        assert_eq!(in_time(long_ago, 1000, Ok(1)), if cfg!(windows) { Err(rusb::Error::Timeout) } else { Ok(1) });
        assert_eq!(in_time(long_ago, 4000, Ok(1)), Ok(1));
        assert_eq!(in_time(long_ago, 1000, Err::<u8, _>(rusb::Error::Pipe)), Err(rusb::Error::Pipe));
    }

    #[test]
    fn a_miss_over_the_cable_does_not_spoil_the_buttons() {
        let none = |_| None;
        assert_eq!([false, true].map(|c| places_for(c, [None; 2], none)), [way_in::PLACES; 2]);
        // As on the first real Windows: 56 was right with the buttons, then a try over the cable said 49.
        let buttons = |c: bool| (!c).then_some(56);
        assert_eq!([false, true].map(|c| places_for(c, [None; 2], buttons)), [56, 56]);
        assert_eq!([false, true].map(|c| places_for(c, [None, Some(49)], buttons)), [56, 49]);
        assert_eq!([false, true].map(|c| places_for(c, [None; 2], |c| Some(if c { 49 } else { 56 }))), [56, 49]);
        // What was learned just now is newer than the file.
        assert_eq!([false, true].map(|c| places_for(c, [Some(55), None], buttons)), [55, 55]);
    }

    #[test]
    fn a_kept_count_is_only_used_if_it_makes_sense() {
        assert_eq!(parse_places("44\n"), Some(44));
        for bad in ["", "x", "0", "1", "80", "-3", "44 45"] {
            assert_eq!(parse_places(bad), None, "{bad}");
        }
    }

    #[test]
    fn a_missing_driver_is_seen_and_asked_for_in_time() {
        let entry = |mode, here, driver: &str, named| Entry { id: (0, 0), mode, here, problem: 0, driver: driver.into(), named };
        let fastboot = || vec![Seen { mode: Mode::Fastboot, name: "x".into(), serial: "y".into(), trouble: None }];
        let look = |mut seen: Vec<Seen>, entries: &[Entry], helping, long| {
            add_trouble(&mut seen, entries, helping, long);
            seen.iter().map(|s| (s.mode, s.trouble)).collect::<Vec<_>>()
        };
        let (known, new) = (entry(Mode::Recovery, false, "WinUSB", true), entry(Mode::Recovery, true, "", false));
        let boot = entry(Mode::Fastboot, true, "WINUSB", true);
        let no = Some(Trouble::Driver);

        // The first real Windows: fastboot had its driver, recovery mode was never seen.
        assert_eq!(look(fastboot(), &[boot.clone()], false, false), [(Mode::Fastboot, no)]);
        assert_eq!(look(fastboot(), &[boot.clone()], true, false), [(Mode::Fastboot, None)], "the helper waits for it");
        assert_eq!(look(fastboot(), &[boot.clone(), known.clone()], false, false), [(Mode::Fastboot, None)], "from an earlier day");
        // After its first tries: libusb lists nothing.
        assert_eq!(look(vec![], &[new.clone()], false, true), [(Mode::Recovery, no)]);
        assert_eq!(look(vec![], &[new.clone()], true, true), [(Mode::Recovery, no)], "the helper has no success");
        assert_eq!(look(vec![], &[new.clone()], false, false), [], "Windows is still at it");
        // Another port than on that earlier day.
        assert_eq!(look(vec![], &[known.clone(), new], false, true), [(Mode::Recovery, no)]);
        assert_eq!(look(vec![], &[known, boot], false, true), [], "not on the cable, or a moment too early");
        // The helper was broken off between the driver and the name.
        assert!(!entry(Mode::Recovery, true, "WinUSB", false).ready() && entry(Mode::Recovery, true, "libusbK", false).ready());
        // A running headset needs nothing of this.
        let lumin = vec![Seen { mode: Mode::Lumin, name: String::new(), serial: String::new(), trouble: None }];
        assert_eq!(look(lumin, &[], false, false), [(Mode::Lumin, None)]);
    }

    #[test]
    fn only_a_job_that_was_surely_not_taken_counts_as_not_done() {
        use rusb::Error::*;
        let late = LETTER_TIME;
        assert_eq!(taken(Ok(100), 100, ms(5)), Taken::Whole);
        assert_eq!(taken(Ok(100), 100, late), if cfg!(windows) { Taken::Unknown } else { Taken::Whole });
        for n in [0, 64, 99] {
            assert!(matches!(taken(Ok(n), 100, late), Taken::No(_)));
        }
        assert!(matches!(taken(Err(Timeout), 100, late), Taken::No(_)));
        for e in [Timeout, Pipe, NoDevice, Io, Overflow, Interrupted, Other] {
            assert_eq!(taken(Err(e), 100, ms(900)), Taken::Unknown, "{e}");
        }
        for e in [Pipe, NoDevice, Io] {
            assert_eq!(taken(Err(e), 100, late), Taken::Unknown, "{e}");
        }
    }
}
