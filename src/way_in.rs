//! The way in: makes the chip's recovery mode run a program of ours.
//!
//! The chip's built-in USB code (BootROM) takes a length without checking it, counts it in
//! 64 bits and uses the lower 32 as an address. Whoever sends enough data goes once around the
//! whole address space and lands on the BootROM's own USB tables. The method is EliseZeroTwo's
//! "rcmhax"; the order of the steps, the addresses and the counts below are hers and were
//! learned from tx2hax. The code is ours. It needs exact counts and little delay, and about
//! one try in three misses. A miss happens before any program is on the chip.
use crate::Res;
use std::time::Instant;

/// The headset in recovery mode, as this code sees it. Times are in milliseconds.
pub trait Chip {
    /// Sends all of it, or fails.
    fn send(&mut self, data: &[u8], ms: u64) -> Res<()>;
    fn receive(&mut self, buf: &mut [u8], ms: u64) -> Res<usize>;
    fn ask(&mut self, kind: u8, request: u8, value: u16, index: u16, len: usize, ms: u64) -> Res<()>;
    fn tell(&mut self, kind: u8, request: u8, value: u16, index: u16, ms: u64) -> Res<()>;
}

/// Where the BootROM puts what we send.
const START: u32 = 0x4001_fa50;
const EP0_RING: u32 = 0x4000_2200;
const OUT_RING: u32 = 0x4000_2300;
const IN_RING: u32 = 0x4000_2400;
/// Runs down into the program.
const SLIDE: u32 = 0x4000_2600;
pub const PROGRAM: u32 = 0x4002_0000;
pub const PROGRAM_MAX: usize = 0x3_0000;
/// The BootROM's call dispatcher.
const DISPATCHER: u32 = 0x0d48_1c40;

/// How many questions it takes until the ring is at the right place. The system's USB stack
/// has asked some of its own before, hence the difference. It also differs between computers,
/// so a miss tells what the next try has to ask, see [`better`].
const QUESTIONS: usize = if cfg!(target_os = "macos") { 19 } else if cfg!(windows) { 24 } else { 21 };

/// The same as a count of places in the ring. A question takes two, a request without data one,
/// so a computer can also be half a question off.
pub const PLACES: usize = 2 * QUESTIONS;
/// After so many it is the same place in the same state: twice around.
const TWICE_AROUND: usize = 30;
/// A count from here on is not taken from the file where Windows keeps it.
pub const TOO_MANY: usize = 80;

pub fn in_questions(places: usize) -> String {
    format!("{}{}", places / 2, if places % 2 == 1 { " and a half" } else { "" })
}

const LONG: u64 = 4000;
const SHORT: u64 = 750;

/// For tests with a headset only: how long to wait for the request that ends the control endpoint.
/// While we wait the chip may report an error, and then the try is a miss (about 4 of 10 are, with
/// the right count, on Linux). If that error comes at a random moment, a shorter wait helps; if
/// it comes at once, nothing changes. Nobody has tried it on a headset, so the usual time stays.
fn patience(asked: Option<&str>) -> u64 {
    asked.and_then(|t| t.trim().parse().ok()).filter(|ms| (40..=SHORT).contains(ms)).unwrap_or(SHORT)
}

struct Stream<'a> {
    chip: &'a mut dyn Chip,
    sent: u64,
    /// All that has to be sent until the program starts.
    total: u64,
    progress: &'a mut dyn FnMut(f32),
}

/// USB hardware sees the memory at another address than the processor.
fn seen_by_usb(at: u32) -> u32 {
    at.wrapping_sub(0x1000_0000)
}

impl Stream<'_> {
    fn at(&self) -> u32 {
        START.wrapping_add(self.sent as u32)
    }
    fn send(&mut self, data: &[u8]) -> Res<()> {
        self.chip.send(data, LONG)?;
        self.sent += data.len() as u64;
        (self.progress)(self.sent as f32 / self.total as f32);
        Ok(())
    }
    fn zeros_until(&mut self, target: u32) -> Res<()> {
        static ZEROS: [u8; 2 << 20] = [0; 2 << 20];
        let mut left = target.wrapping_sub(self.at()) as usize;
        while left > 0 {
            let n = left.min(ZEROS.len());
            self.send(&ZEROS[..n])?;
            left -= n;
        }
        Ok(())
    }
    /// An entry that sends the USB hardware to another table.
    fn jump(&mut self, to: u32) -> Res<()> {
        let to = seen_by_usb(to).to_le_bytes();
        self.send(&[&to[..], &[0; 8], &0x1803u32.to_le_bytes()].concat())
    }
    /// A small question, only to move the control endpoint's ring on by one place.
    fn question(&mut self) -> Res<()> {
        self.chip.ask(0x81, 0, 0, 0, 1, SHORT)
    }
    /// A question that makes the BootROM call its dispatcher.
    fn call(&mut self) -> Res<()> {
        self.chip.ask(0x80, 6, 0x0101, 0, 0x12, SHORT)
    }
}

/// State of the three endpoints, in the form the USB hardware keeps it.
fn endpoints() -> [u8; 0x200] {
    let mut t = [0; 0x200];
    for (at, kind, ring) in [(0x100, 0x40_0026u32, EP0_RING), (0x180, 0x200_0016, OUT_RING), (0x1c0, 0x200_0036, IN_RING)] {
        for (i, v) in [(0, 1), (4, kind), (8, seen_by_usb(ring) | 1), (16, 8), (24, 0xc_0000)] {
            t[at + i..at + i + 4].copy_from_slice(&v.to_le_bytes());
        }
    }
    t
}

/// The way in did not open.
#[derive(Debug)]
pub struct Miss {
    /// At which of ten marks.
    pub mark: usize,
    pub why: String,
    /// How many places the next try has to move on, if this one was wrong.
    pub places: Option<usize>,
}

/// What a try shows about the count of its questions.
#[derive(Clone, Copy, Default)]
struct Signs {
    /// Which of the 15 questions between the zeros had no answer.
    question: Option<usize>,
    /// Which request killed the control endpoint, 0 for the call before them.
    died: Option<usize>,
    /// All requests were sent, whether or not one of them was seen to fail.
    requests: bool,
    /// It took an empty packet after the requests.
    listens: bool,
}

/// The right count, from the signs of a try with a wrong one.
///
/// Where the numbers come from: the BootROM's own USB code, run in an emulator with a model of
/// the USB hardware for every offset of the count (docs/STATUS.md). It agrees with
/// two things seen on a real chip: with the right count request 13 kills the endpoint, and with
/// four questions too few the fifth of the others fails. One to three too many pass all questions,
/// then the endpoint reports an error too early, and the BootROM takes only one more packet.
///
/// A miss at request 12 or later changes nothing. On the first real Windows misses ended at 13 with
/// 28 questions and at 14 with 27 and a half, and both counts got in (30 December 2026). The emulator
/// does not show that. 0.8.1 took 14 for one place too few; nothing supports that any more.
fn better(asked: usize, signs: Signs, windows: bool) -> Option<usize> {
    let less = |n: usize| if asked > n + 1 { asked - n } else { asked + TWICE_AROUND - n };
    let more = |n: usize| if asked + n < TOO_MANY { asked + n } else { asked + n - TWICE_AROUND };
    match signs {
        Signs { question: Some(1), .. } => None,
        Signs { question: Some(2), .. } => Some(more(3)),
        // Half a question more is possible too. Then the next miss tells.
        Signs { question: Some(n @ 3..=8), .. } => Some(more(2 * (n - 1))),
        Signs { question: Some(n), .. } => Some(less(23 - n.min(15))),
        Signs { died: Some(0), listens: true, .. } => Some(more(2)),
        Signs { died: Some(n @ 0..=11), .. } => Some(less((13 - n).div_ceil(2))),
        // tx2hax saw no request fail on Windows. Then only trying helps, whole questions first.
        Signs { died: None, requests: true, .. } if windows => {
            let order = [0, 2, 4, 6, 1, 3, 5, 7].map(|n| PLACES - n);
            Some(order.iter().position(|n| *n == asked).map_or(PLACES, |i| order[(i + 1) % order.len()]))
        }
        _ => None,
    }
}

/// `places`: usually [`PLACES`], or what an earlier miss said.
pub fn open(chip: &mut dyn Chip, program: &[u8], places: usize, progress: &mut dyn FnMut(f32)) -> Result<(), Miss> {
    let (mut mark, mut signs, mut seen) = (0, Signs::default(), vec![format!("asked {}", in_questions(places))]);
    steps(chip, program, places, progress, &mut mark, &mut signs, &mut seen).map_err(|why| Miss {
        mark,
        why: format!("{why} ({})", seen.join(", ")),
        // Later the count was right, whatever else went wrong.
        places: better(places, signs, cfg!(windows)).filter(|_| (2..=4).contains(&mark)),
    })
}

fn steps(chip: &mut dyn Chip, program: &[u8], places: usize, progress: &mut dyn FnMut(f32), mark: &mut usize, signs: &mut Signs, seen: &mut Vec<String>) -> Res<()> {
    if program.is_empty() || program.len() > PROGRAM_MAX {
        return Err("the program has an impossible size".into());
    }
    let total = (1u64 << 32) + PROGRAM.wrapping_sub(START) as u64 + program.len() as u64;
    let mut s = Stream { chip, sent: 0, total, progress };
    let mut reached = |n: usize| *mark = n;

    let begin = Instant::now();
    s.send(&0x500u32.to_le_bytes())?;
    reached(1);
    s.zeros_until(EP0_RING)?;
    seen.push(format!("sent in {} s", begin.elapsed().as_secs()));
    reached(2);

    // The control endpoint's ring: move to its start, then replace each used entry.
    if places % 2 == 1 {
        s.chip.tell(0x02, 1, 0, 1, SHORT).map_err(|e| format!("the half question: {e}"))?;
    }
    for n in 1..=places / 2 {
        s.question().map_err(|e| format!("question {n}: {e}"))?;
    }
    for n in 1..=15 {
        s.send(&[0; 0x10])?;
        s.question().map_err(|e| {
            signs.question = Some(n);
            format!("question {} and {n}: {e}", places / 2)
        })?;
    }
    reached(3);
    s.jump(DISPATCHER)?;
    reached(4);
    // From here on the answers to questions overwrite the dispatcher, until it breaks.
    // The first one without an answer has to be the last: each further one is a further chance for
    // an error. 0.5.5 only looked for errors, and Windows may report none, so it probably sent two
    // more there. It missed six times of six.
    let tries = if cfg!(windows) { 15 } else { 31 };
    let wait = patience(std::env::var("PHYDRE_TEST_WAIT_MS").ok().as_deref());
    for n in 0..=tries {
        let begin = Instant::now();
        let (r, limit) = if n == 0 { (s.call(), SHORT) } else { (s.chip.tell(0x02, 1, 0, 1, wait), wait) };
        // An answer takes about a millisecond. tx2hax saw no error on Windows, but the time tells too.
        if r.is_err() || begin.elapsed().as_millis() as u64 >= limit / 2 {
            seen.push(format!("request {n} {} after {} ms", r.err().unwrap_or("came back".into()), begin.elapsed().as_millis()));
            signs.died = Some(n);
            break;
        }
    }
    signs.requests = true;
    if signs.died.is_none() {
        if !cfg!(windows) {
            return Err("the control endpoint is still alive".into());
        }
        seen.push(format!("all {tries} requests came back"));
    }

    // The same for the endpoint that receives. Most misses happen here.
    for n in 0..14 {
        let begin = Instant::now();
        if let Err(first) = s.chip.send(&[], LONG) {
            seen.push(format!("empty packet {n} {first} after {} ms", begin.elapsed().as_millis()));
            s.chip.send(&[], LONG).map_err(|e| format!("empty packet {n}, twice: {e}"))?;
        }
        // With seven places too many the jump before was the last packet that it took, so not even the
        // first of these arrives. A later one can also be lost to the usual miss.
        signs.listens = true;
    }
    if signs.died == Some(0) {
        // The rest could be sent, but the dispatcher may be whole, so the program may not start.
        return Err("the control endpoint died one step too early".into());
    }
    for n in 0..15 {
        s.send(&[0; 0x10]).map_err(|e| format!("receiving entry {n}: {e}"))?;
    }
    reached(5);
    s.jump(OUT_RING)?;
    reached(6);

    // All three endpoints get fresh tables, so that the transfer can go on.
    s.send(&endpoints())?;
    reached(7);
    debug_assert_eq!(s.at(), SLIDE);
    // 256 times "do nothing", then a branch to the program.
    let slide: Vec<u8> = [0x00, 0xBF].repeat(0x100).into_iter().chain([0x1D, 0xF0, 0xFE, 0xEB]).collect();
    s.send(&slide)?;
    reached(8);
    s.zeros_until(PROGRAM)?;
    reached(9);
    s.send(program)?;
    reached(10);
    // The next call of the dispatcher goes into the slide, so no answer can come.
    match s.call() {
        Err(_) => Ok(()),
        Ok(()) => {
            reached(9);
            Err("the chip still answers as before".into())
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Writes down what is sent. Zeros are counted, not kept.
    #[derive(Default)]
    pub struct Record {
        pub log: Vec<String>,
        calls: u32,
        /// Fails at this step of the log.
        pub fail_at: Option<usize>,
        dead_after: u32,
    }
    impl Record {
        fn add(&mut self, t: String) -> Res<()> {
            self.log.push(t);
            if self.fail_at == Some(self.log.len() - 1) { Err("broken".into()) } else { Ok(()) }
        }
    }
    impl Chip for Record {
        fn send(&mut self, d: &[u8], ms: u64) -> Res<()> {
            // The big ones are the constant table of zeros.
            let what = if d.len() > 0x2_0000 || !d.is_empty() && d.iter().all(|b| *b == 0) { format!("{} zeros", d.len()) } else { crate::hex::to(d) };
            self.add(format!("out 1 {what} {ms}"))
        }
        fn receive(&mut self, _: &mut [u8], _: u64) -> Res<usize> {
            unreachable!()
        }
        fn ask(&mut self, kind: u8, r: u8, v: u16, i: u16, len: usize, ms: u64) -> Res<()> {
            self.add(format!("ask {kind:02x} {r} {v:04x} {i} {len} {ms}"))?;
            self.calls += (kind == 0x80) as u32;
            if self.calls == 2 { Err("gone".into()) } else { Ok(()) }
        }
        fn tell(&mut self, kind: u8, r: u8, v: u16, i: u16, ms: u64) -> Res<()> {
            self.add(format!("tell {kind:02x} {r} {v:04x} {i} {ms}"))?;
            self.dead_after += 1;
            if self.dead_after == 4 { Err("stopped".into()) } else { Ok(()) }
        }
    }

    /// The same steps as tx2hax takes, by a sum over the list. How it was compared: docs/STATUS.md.
    #[test]
    fn takes_the_known_steps() {
        let mut r = Record::default();
        let mut last = 0.0;
        open(&mut r, &[0xAA; 0x1234], PLACES, &mut |p| last = p).unwrap();
        assert!((last - 1.0).abs() < 1e-6);
        let text = r.log.join("\n") + "\n";
        if let Some(p) = std::env::var_os("ML1_STEPS") {
            std::fs::write(p, &text).unwrap();
        }
        #[cfg(target_os = "linux")]
        assert_eq!(crate::sha(text.as_bytes()), STEPS);
    }
    #[cfg(target_os = "linux")]
    const STEPS: &str = "9998e627f764b50197859e104dae6c454e29d29e50a02fb24f0d00225e71c829";

    #[test]
    fn a_miss_is_reported_with_its_mark() {
        let mut r = Record::default();
        open(&mut r, &[1; 64], PLACES, &mut |_| ()).unwrap();
        // All the big ones behave alike.
        for i in (0..r.log.len() - 1).filter(|i| *i < 5 || *i > 2030) {
            let mut f = Record { fail_at: Some(i), ..Default::default() };
            match open(&mut f, &[1; 64], PLACES, &mut |_| ()) {
                Err(m) => assert!(m.mark < 10, "step {i}"),
                // One lost empty transfer is repeated; a dead control endpoint is wanted.
                Ok(()) => assert!(r.log[i].starts_with("out 1  ") || r.log[i].starts_with("tell"), "step {i} {}", r.log[i]),
            }
        }
    }

    /// The control endpoint's ring in the BootROM, as the emulator showed it. An entry is
    /// valid if its cycle bit is that of the present round. The zeros have a 0 there: in every
    /// second round they look valid, and the hardware reports an error for them. The BootROM
    /// takes that as the end of the message, so it only gets the one packet it is ready for.
    struct Ring {
        /// `None`: zeros.
        slots: [Option<bool>; 15],
        next: usize,
        cycle: bool,
        zeroed: usize,
        started: bool,
        /// The last entry sends the hardware to nowhere.
        jump: bool,
        /// The BootROM's code has gone there too, and its next entry overwrites the dispatcher.
        gone: bool,
        dead: bool,
        overwritten: bool,
        ended: bool,
        after_end: usize,
        /// The usual miss: the chip reports an error by itself after the first empty packet.
        unlucky: bool,
        good: Record,
    }
    impl Ring {
        /// `before`: places that this computer has used already.
        fn new(before: usize) -> Ring {
            let mut r = Ring {
                slots: [Some(false); 15],
                next: 0,
                cycle: true,
                zeroed: 0,
                started: false,
                jump: false,
                gone: false,
                dead: false,
                overwritten: false,
                ended: false,
                after_end: 0,
                unlucky: false,
                good: Record::default(),
            };
            (0..before).for_each(|_| r.entry().unwrap());
            r
        }
        fn entry(&mut self) -> Res<()> {
            if !self.ended && !self.dead && self.next < 15 {
                self.slots[self.next] = Some(self.cycle);
                self.next += 1;
                if self.next < 15 {
                    self.ended = self.slots[self.next].is_none() && !self.cycle;
                } else {
                    // The code reads the last entry now, the hardware only when it needs it.
                    self.gone = self.jump;
                }
                return Ok(());
            }
            if !self.ended && !self.dead && !self.jump {
                (self.next, self.cycle) = (0, !self.cycle);
                return self.entry();
            }
            self.overwritten |= !self.ended && self.gone;
            self.dead = true;
            Err("Operation timed out".into())
        }
    }
    impl Chip for Ring {
        fn send(&mut self, d: &[u8], _: u64) -> Res<()> {
            if self.ended || self.after_end > 0 {
                self.after_end += 1;
                return if self.after_end > 1 { Err("Operation timed out".into()) } else { Ok(()) };
            }
            if self.unlucky && d.is_empty() {
                self.after_end = 1;
            }
            if self.started && d.len() == 0x10 {
                match self.zeroed {
                    n @ 0..15 => self.slots[n] = None,
                    15 => self.jump = true,
                    _ => {}
                }
                self.zeroed += 1;
            }
            Ok(())
        }
        fn receive(&mut self, _: &mut [u8], _: u64) -> Res<usize> {
            unreachable!()
        }
        fn ask(&mut self, kind: u8, r: u8, v: u16, i: u16, len: usize, ms: u64) -> Res<()> {
            self.started = true;
            if kind == 0x80 && self.overwritten {
                self.good.add("ran".into())?;
            }
            self.good.ask(0x81, r, v, i, len, ms)?;
            self.entry()?;
            self.entry()
        }
        fn tell(&mut self, _: u8, _: u8, _: u16, _: u16, _: u64) -> Res<()> {
            self.entry()
        }
    }

    /// 34 places before: Linux, where 21 questions are right and request 13 is the last.
    fn try_it(before: usize, places: usize) -> (Result<(), Miss>, bool) {
        let mut r = Ring::new(before);
        let end = open(&mut r, &[1; 64], places, &mut |_| ());
        (end, r.good.log.iter().any(|l| l == "ran"))
    }

    #[test]
    fn a_wrong_count_looks_as_in_the_emulator() {
        let sign = |before| {
            let (end, ran) = try_it(before, 42);
            assert_eq!(end.is_ok(), ran, "{before}");
            end.map_err(|m| (m.mark, m.why))
        };
        // The two that were seen on a real chip.
        assert!(sign(34).is_ok());
        let (mark, why) = sign(26).unwrap_err();
        assert!(mark == 2 && why.starts_with("question 21 and 5: "), "{why}");
        // What the emulator with the BootROM's code says for the others.
        for (before, question) in [(19, 8), (20, 8), (22, 7), (24, 6), (28, 4), (30, 3), (31, 2), (42, 15), (43, 14), (44, 13), (45, 12), (46, 11), (47, 10), (48, 9), (49, 8)] {
            let (mark, why) = sign(before).unwrap_err();
            assert!(mark == 2 && why.starts_with(&format!("question 21 and {question}: ")), "{before}: {why}");
        }
        for before in [32, 33] {
            let (mark, why) = sign(before).unwrap_err();
            assert!(mark == 4 && why.starts_with("the control endpoint died one step too early"), "{before}: {why}");
        }
        for (before, request) in [(35, 11), (36, 9), (37, 7), (38, 5), (39, 3), (40, 1), (41, 0)] {
            let (mark, why) = sign(before).unwrap_err();
            assert!(mark == 4 && why.starts_with("empty packet ") && why.contains(&format!("request {request} Operation")), "{before}: {why}");
        }
    }

    /// Try 14 on a user's Linux computer (31 December 2026): 20 questions, request 0 and empty packet 1
    /// failed. 0.8.3 went on with 16 and a half, seven places less, and lost four tries.
    #[test]
    fn a_count_too_small_is_seen_in_an_unlucky_try_too() {
        for (before, next) in [(34, 42), (35, 42), (43, 33)] {
            let mut r = Ring { unlucky: true, ..Ring::new(before) };
            let m = open(&mut r, &[1; 64], 40, &mut |_| ()).unwrap_err();
            assert!(m.mark == 4 && m.why.contains("request 0 "), "{}", m.why);
            assert_eq!(m.why.starts_with("empty packet 1, twice"), next == 42, "{}", m.why);
            assert_eq!(m.places, Some(next), "{before}");
        }
    }

    #[test]
    fn a_wrong_count_corrects_itself() {
        for asked in [28, 41, PLACES, PLACES + 13] {
            let mut lost = [0; 5];
            for before in 0..60 {
                let mut places = asked;
                let mut tries = 0;
                while let Err(m) = try_it(before, places).0 {
                    places = m.places.unwrap_or_else(|| panic!("{before}, {places}: {}", m.why));
                    assert!((2..80).contains(&places));
                    tries += 1;
                }
                lost[tries] += 1;
            }
            // Of 60 beginnings: how many lost no try, one, two, three.
            assert!(lost[0] == 2 && lost[1] >= 40 && lost[4] == 0, "{asked}: {lost:?}");
        }
    }

    #[test]
    fn another_miss_says_nothing_about_the_count() {
        let mut r = Record { fail_at: Some(1), ..Default::default() };
        assert_eq!(open(&mut r, &[1; 64], PLACES, &mut |_| ()).unwrap_err().places, None);
        // The usual miss: all was right until the endpoint died.
        for windows in [false, true] {
            let next = |died| better(55, Signs { died: Some(died), requests: true, ..Default::default() }, windows);
            assert_eq!([11, 12, 13, 14, 15, 16].map(next), [Some(54), None, None, None, None, None]);
        }
        // From every count that can be kept comes one that can be kept.
        for asked in 2..TOO_MANY {
            for n in 0..=15 {
                for signs in [Signs { question: Some(n.max(1)), ..Default::default() }, Signs { died: Some(n), requests: true, ..Default::default() }, Signs { died: Some(n), requests: true, listens: true, ..Default::default() }] {
                    assert!(better(asked, signs, true).is_none_or(|b| (2..TOO_MANY).contains(&b)), "{asked} {n}");
                }
            }
        }
        // Windows shows no failed request.
        let blind = Signs { requests: true, ..Default::default() };
        assert_eq!(better(PLACES, blind, false), None);
        let mut n = PLACES;
        let all: Vec<_> = (0..9).map(|_| { n = better(n, blind, true).unwrap(); PLACES - n }).collect();
        assert_eq!(all, [2, 4, 6, 1, 3, 5, 7, 0, 2]);
        assert_eq!(better(PLACES + 5, blind, true), Some(PLACES));
        assert_eq!((in_questions(48), in_questions(45)), ("24".into(), "22 and a half".into()));
    }

    #[test]
    fn only_a_sensible_wait_is_taken() {
        assert_eq!([None, Some(""), Some("no"), Some("0"), Some("39"), Some("751")].map(patience), [SHORT; 6]);
        assert_eq!([Some("40"), Some("50 "), Some("750")].map(patience), [40, 50, 750]);
    }
}
