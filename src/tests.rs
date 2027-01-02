//! The whole way against an imitation headset, and against saved images of real ones.
use crate::{
    capture::{Slot, NOTES},
    engine::{Engine, Goal, Step, Ui, DO_NOT_START, PROGRAM, START_BY_HAND, STOPPED, STORAGE},
    job::End,
    plan::{Plan, State},
    sha, sha_raw,
    table::{self, Table},
    usb::{Headset, Mode, Outcome, Progress, Seen},
    Page, Res, BS,
};
use std::{cell::RefCell, collections::BTreeMap, fs, io::{Seek, SeekFrom, Write}, path::PathBuf};

mod collect;

/// Storage of an imitation headset: blocks by their absolute number.
type Disk = BTreeMap<u32, Page>;

mod boot_notes;

fn noise(seed: u32) -> Page {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    std::array::from_fn(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    })
}

/// The real table's places with invented content.
pub fn invented() -> (Table, Disk) {
    let mut t = Table::load();
    let mut d = Disk::new();
    for slot in [Slot::A, Slot::B] {
        for b in t.read_list() {
            d.insert(slot.first() + b, noise(b));
        }
        let mut id = noise(if slot == Slot::A { 1 } else { 2 });
        id[..4].copy_from_slice(&[1, 0xB0, 1, 0xB0]);
        let text = "1 /dev/a /dev/a 4096 4096 2064436 2064436 sha256 00 aee087a5be3b982978c923f566a94613496b417f2af592639bc80d141e34dfe7";
        id[264..268].copy_from_slice(&(text.len() as u32).to_le_bytes());
        id[268..268 + text.len()].copy_from_slice(text.as_bytes());
        d.insert(slot.first() + table::IDENTITY, id);
        let mut prop = [b'\n'; BS];
        let text = b"ro.product.model=Magic Leap One Creator Edition\nro.build.fingerprint=ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys\n";
        prop[100..100 + text.len()].copy_from_slice(text);
        d.insert(slot.first() + table::BUILD_PROP[0], prop);
    }
    for p in &mut t.0 {
        let mut page = d[&(Slot::A.first() + p.block)];
        p.old_sha = sha(&page);
        for u in &mut p.units {
            u.old = page[u.at..u.at + 16].try_into().unwrap();
            // Keep the first changed byte in its place, the check bytes depend on it.
            u.new = u.old;
        }
        let first = (0..BS).find(|&j| table::parity_of(p.block, j) == (p.parity_block, p.parity_at)).unwrap();
        for u in &mut p.units {
            let at = if first / 16 * 16 == u.at { first % 16 } else { 3 };
            u.new[at] ^= 0x55;
            page[u.at..u.at + 16].copy_from_slice(&u.new);
        }
        p.new_sha = sha(&page);
        // As in the real table: known for all but the pairing help.
        let bytes = &d[&(Slot::A.first() + p.parity_block)][p.parity_at..p.parity_at + 2];
        p.usual = (p.name != "LS-1").then(|| bytes.try_into().unwrap());
    }
    d.insert(NOTES, notes(&d, Slot::A, 2));
    (t, d)
}

fn notes(d: &Disk, slot: Slot, mode: u32) -> Page {
    let mut v = 0x0156_4C54u32.to_le_bytes().to_vec();
    let state = |m: u32| [0x83C0_AE9Du32, 1, m].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let mut sig = sha_raw(&d[&(slot.first() + table::IDENTITY)][8..264]).to_vec();
    if sig[0].is_ascii_whitespace() {
        sig[0] = b'x'; // cannot happen with the fixed seeds
    }
    for (tag, val) in [("verity_lastsig_system", sig), ("verity_state_system", state(mode)), ("verity_state_vendor", state(2))] {
        v.extend(format!("{tag} {}\n", val.len()).bytes());
        v.extend(val);
    }
    v.resize(BS, 0);
    v.try_into().unwrap()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trouble {
    Miss,
    /// Somebody starts the headset normally before this session.
    Started,
    /// The same, but it does not show up on USB.
    Unseen,
    /// The answer is lost on the way, the program ran.
    Lost,
    /// The program that waits does not take the job. For a new connection this is a miss.
    Closed,
    /// A block arrives damaged, the rest of the answer is good.
    Damaged,
    /// It ran, but the headset does not come back into recovery mode by itself.
    Stays,
    /// Windows has no driver for recovery mode.
    Bare,
    /// It runs, and does not go into recovery mode when it is asked over USB.
    Clings,
    /// Stops after so many changed blocks, as when the storage chip falls silent.
    Torn(usize),
}

/// As on a real one, so it must arrive in the log as it is.
pub const MISS: &str = "mark 4 of 10: empty packet 1, twice: Operation timed out (asked 28, sent in 97 s, request 13 Operation timed out after 750 ms)";

pub struct Fake {
    pub disk: Disk,
    pub trouble: Vec<(usize, Trouble)>,
    pub sessions: usize,
    /// Sessions that changed something.
    pub changes: usize,
    pub looks: usize,
    /// Sessions that needed a hand on the buttons.
    pub buttons: usize,
    /// How often the way in was taken, with or without success. Each takes 100 seconds.
    pub ways: usize,
    /// Our last program brought it back into recovery mode. It leaves that after so many looks.
    pub waits: usize,
    pub end: Option<End>,
    /// It was asked to go into recovery mode from Lumin.
    pub from_lumin: bool,
}

impl Fake {
    pub fn new(disk: Disk) -> Fake {
        Fake { disk, trouble: vec![], sessions: 0, changes: 0, looks: 0, buttons: 0, ways: 0, waits: 0, end: None, from_lumin: false }
    }
}

impl Headset for &RefCell<Fake> {
    fn seen(&mut self) -> Res<Vec<Seen>> {
        self.borrow_mut().seen()
    }
    fn session(&mut self, file: &[u8], again: bool, p: &mut dyn FnMut(Progress)) -> Res<Outcome> {
        self.borrow_mut().session(file, again, p)
    }
    fn back(&mut self) -> Res<bool> {
        self.borrow_mut().back()
    }
    fn leave_lumin(&mut self) {
        self.borrow_mut().leave_lumin()
    }
}

impl Headset for Fake {
    fn seen(&mut self) -> Res<Vec<Seen>> {
        let f = self;
        f.looks += 1;
        let n = f.sessions;
        let started = f.trouble.iter().position(|t| *t == (n, Trouble::Started)).map(|i| f.trouble.remove(i)).is_some();
        if let Some(i) = f.trouble.iter().position(|t| *t == (n, Trouble::Unseen)) {
            f.trouble.remove(i);
            f.waits = 0;
        }
        let mode = match (started, f.waits) {
            (true, _) => {
                f.waits = 0;
                Mode::Lumin
            }
            (_, 0) => Mode::Fastboot,
            _ => {
                f.waits -= 1;
                Mode::Recovery
            }
        };
        Ok(vec![Seen { mode, name: String::new(), serial: "G0000M000000".into(), trouble: None }])
    }

    /// Does what the program on the chip does, in short. The real program: chip-sim/.
    fn session(&mut self, file: &[u8], again: bool, _: &mut dyn FnMut(Progress)) -> Res<Outcome> {
        let f = self;
        let n = f.sessions;
        assert_eq!(again, std::mem::take(&mut f.waits) > 0, "without a hand on the buttons only while it waits");
        let from_lumin = std::mem::take(&mut f.from_lumin);
        if from_lumin && f.trouble.iter().any(|t| *t == (n, Trouble::Clings)) {
            (f.sessions, f.end) = (f.sessions + 1, None);
            return Ok(Outcome::Miss(format!("{} (test)", crate::usb::LUMIN_STAYS)));
        }
        f.buttons += (!again && !from_lumin) as usize;
        let waited = again && f.end.take() == Some(End::Wait);
        f.end = None;
        f.ways += !waited as usize;
        f.sessions += 1;
        let trouble = f.trouble.iter().find(|t| t.0 == n).map(|t| t.1);
        if waited && matches!(trouble, Some(Trouble::Closed | Trouble::Miss)) {
            return Ok(Outcome::Closed("it took nothing".into()));
        }
        if matches!(trouble, Some(Trouble::Closed | Trouble::Miss)) {
            return Ok(Outcome::Miss(MISS.into()));
        }
        if trouble == Some(Trouble::Bare) {
            return Ok(Outcome::Miss(crate::usb::NO_DRIVER.into()));
        }
        assert_eq!(&file[..PROGRAM.len()], PROGRAM);
        let j = &file[0x8000..];
        let w = |at: usize| u32::from_le_bytes(j[at..at + 4].try_into().unwrap());
        assert_eq!((&j[..4], w(8) as usize, w(12)), (&b"ML1J"[..], j.len(), crate::job::crc32(&j[16..])));
        let mut at = 32;
        let reads: Vec<u32> = (0..w(16) as usize).map(|i| w(at + 4 * i)).collect();
        at += 4 * reads.len();
        let mut same = true;
        for _ in 0..w(20) {
            same &= sha_raw(&f.disk[&w(at)]) == j[at + 4..at + 36];
            at += 36;
        }
        let mut new = vec![];
        for _ in 0..w(24) {
            let (block, pieces) = (w(at), w(at + 4) as usize);
            let mut p = f.disk[&block];
            let now = sha_raw(&p);
            if now != j[at + 40..at + 72] {
                same &= now == j[at + 8..at + 40];
                for i in 0..pieces {
                    let q = at + 72 + 20 * i;
                    for k in 0..16 {
                        p[w(q) as usize + k] ^= j[q + 4 + k];
                    }
                }
                assert!(!same || sha_raw(&p) == j[at + 40..at + 72]);
                new.push((block, p));
            }
            at += 72 + 20 * pieces;
        }
        assert_eq!(at, j.len());
        let end = [End::Stop, End::Recovery, End::Lumin, End::Wait][w(28) as usize];
        assert!(end != End::Stop && (end == End::Lumin || w(24) == 0));
        let mut out = b"ML1 START 00000001\r\nML1 READY 01dcb7ff\r\n".to_vec();
        if !same {
            out.extend(b"ML1 FAIL UNEXPECTED 00000000\r\nML1 STOP 00000000\r\n");
            return Ok(Outcome::Ran(out));
        }
        f.changes += !new.is_empty() as usize;
        for (i, (block, page)) in new.into_iter().enumerate() {
            if trouble == Some(Trouble::Torn(i)) {
                out.extend(b"ML1 FAIL WRITE 00000000 silent\r\nML1 STOP 00000000\r\n");
                return Ok(Outcome::Ran(out));
            }
            f.disk.insert(block, page);
        }
        for b in reads {
            let p = f.disk[&b];
            out.extend(crate::capture::frame(b, &p));
        }
        if trouble == Some(Trouble::Damaged) {
            let last = out.len() - 9;
            out[last] ^= 1;
        }
        out.extend(format!("ML1 DONE {:08x}\r\n", w(12)).bytes());
        f.end = Some(end);
        // `back` counts one look, `ready` another one.
        f.waits = if matches!(end, End::Recovery | End::Wait) && trouble != Some(Trouble::Stays) { 3 } else { 0 };
        Ok(Outcome::Ran(if trouble == Some(Trouble::Lost) { vec![] } else { out }))
    }

    fn leave_lumin(&mut self) {
        self.from_lumin = true;
    }

    fn back(&mut self) -> Res<bool> {
        assert!(matches!(self.end, Some(End::Recovery | End::Wait)));
        Ok(self.waits > 0)
    }

}

/// Agrees to everything, unless told otherwise.
#[derive(Default)]
struct Person {
    declines: bool,
    asked: usize,
    steps: Vec<Step>,
    leaves: bool,
    /// Prefers the way without the buttons.
    from_here: bool,
}
impl Ui for Person {
    fn from_here(&mut self, serial: &str) -> bool {
        assert_eq!(serial, "G0000M000000");
        self.from_here
    }
    fn step(&mut self, s: Step) {
        self.steps.push(s);
    }
    fn agree(&mut self, p: &Plan) -> bool {
        assert!(p.text().contains("release ml/phaedra_full"));
        self.asked += 1;
        !self.declines
    }
    fn stopped(&mut self) -> bool {
        self.leaves
    }
    fn pause(&mut self) {}
}

struct Bench {
    table: Table,
    fake: RefCell<Fake>,
    home: PathBuf,
}

/// What the window and the command line ask for.
fn everything_on() -> Vec<&'static str> {
    let Goal::On(g) = crate::worker::unlock_goal(true, true) else { panic!() };
    g
}

fn everything() -> Goal {
    Goal::On(everything_on())
}

impl Bench {
    fn new(name: &str, table: Table, disk: Disk) -> Bench {
        let home = std::env::temp_dir().join(format!("phydre-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        Bench { table, fake: RefCell::new(Fake::new(disk)), home }
    }
    fn with<R>(&self, person: &mut Person, f: impl FnOnce(&mut Engine) -> R) -> R {
        let mut h = &self.fake;
        f(&mut Engine::new(&mut h, person, &self.table, self.home.clone()))
    }
    fn bring(&self, g: &Goal) -> Res<bool> {
        self.with(&mut Person::default(), |e| e.bring(g))
    }
    fn state(&self, group: &str) -> State {
        self.with(&mut Person::default(), |e| {
            let v = e.look().unwrap();
            let s: Vec<State> = e.states(&v).unwrap().into_iter().filter(|x| x.1 == group).map(|x| x.3).collect();
            assert!(s.iter().all(|x| *x == s[0]));
            s[0]
        })
    }
    fn disk(&self) -> Disk {
        self.fake.borrow().disk.clone()
    }
}
impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.home);
    }
}

fn differs(a: &Disk, b: &Disk) -> Vec<u32> {
    a.iter().filter(|(k, v)| &b[k] != *v).map(|(k, _)| *k).collect()
}

/// 11 patches, 11 blocks with their check bytes, the start-up notes.
const ALL: usize = 23;

#[test]
fn unlock_takes_two_sessions_and_can_be_undone() {
    let (t, d) = invented();
    let b = Bench::new("round", t, d.clone());
    let mut p = Person::default();
    assert!(b.with(&mut p, |e| e.bring(&everything())).unwrap());
    assert_eq!((b.fake.borrow().sessions, b.fake.borrow().changes, p.asked), (2, 1, 1));
    assert_eq!((b.fake.borrow().buttons, b.fake.borrow().end), (1, Some(End::Lumin)), "the buttons once, and it starts by itself");
    assert_eq!(b.fake.borrow().ways, 1, "both jobs over one connection");
    assert_eq!(differs(&d, &b.disk()).len(), ALL);
    assert_eq!((b.state("root"), b.state("pairing")), (State::Patched, State::Stock));
    assert!(!b.bring(&everything()).unwrap(), "a second run has nothing to do");
    assert!(b.bring(&Goal::Off(vec!["root"])).unwrap());
    assert_eq!((b.state("root"), b.state("base")), (State::Stock, State::Patched));
    assert!(b.bring(&Goal::AsShipped).unwrap());
    assert!(differs(&d, &b.disk()).is_empty());
    // The untouched blocks were saved before the first change.
    let first = fs::read(b.home.join("G0000M000000/001-read.bin")).unwrap();
    assert!(first.windows(BS).any(|w| w == d[&NOTES]));
}

/// Another tool left a change that this program does not know. Once the usual undo has run, the headset
/// must be allowed to start with it, and an undo that forbade it can be put right afterwards.
#[test]
fn an_undo_never_leaves_an_endless_restart_behind() {
    let mode = |b: &Bench| crate::capture::verity(&b.disk()[&NOTES]).unwrap().mode;
    let (t, d) = invented();
    let b = Bench::new("undone", t, d.clone());
    b.bring(&everything()).unwrap();
    assert!(b.bring(&Goal::Undone).unwrap());
    assert_eq!((differs(&d, &b.disk()), mode(&b)), (vec![NOTES], 1), "all of ours is gone, and changes stay allowed");
    assert!(!b.bring(&Goal::Undone).unwrap(), "nothing left to do");
    // The strict one on such a headset: from now on it restarts for ever.
    assert!(b.bring(&Goal::AsShipped).unwrap());
    assert_eq!(mode(&b), 2);
    // Taking back single groups never touches that byte.
    assert!(!b.bring(&Goal::Off(vec!["pairing"])).unwrap());
    // Both ways out write exactly that byte first.
    assert!(b.bring(&Goal::Undone).unwrap());
    assert_eq!((differs(&d, &b.disk()), mode(&b)), (vec![NOTES], 1));
    b.bring(&Goal::AsShipped).unwrap();
    assert!(b.bring(&everything()).unwrap());
    assert_eq!(mode(&b), 1);
}

/// The notes name the system that started last by its signature. If both have the same one, nothing
/// may be written, whatever the goal.
#[test]
fn two_equal_systems_are_not_guessed() {
    let (t, mut d) = invented();
    let same = d[&(Slot::A.first() + table::IDENTITY)];
    d.insert(Slot::B.first() + table::IDENTITY, same);
    let b = Bench::new("both", t, d.clone());
    for goal in [everything(), Goal::Undone, Goal::AsShipped, Goal::On(vec!["pairing"])] {
        assert!(b.bring(&goal).unwrap_err().contains("cannot tell which one starts"), "{goal:?}");
        b.fake.borrow_mut().waits = 0;
    }
    assert!(b.with(&mut Person::default(), |e| e.look().is_err()));
    assert!(b.disk() == d && b.fake.borrow().changes == 0);
}

/// The other system alone is fine: only that one is changed.
#[test]
fn a_headset_that_starts_from_b_is_changed_there() {
    let (t, mut d) = invented();
    d.insert(NOTES, notes(&d, Slot::B, 2));
    let b = Bench::new("slot-b", t, d.clone());
    b.bring(&everything()).unwrap();
    let changed = differs(&d, &b.disk());
    assert_eq!(changed.len(), ALL);
    assert!(changed.iter().all(|x| *x == NOTES || *x >= Slot::B.first()), "{changed:?}");
    b.bring(&Goal::AsShipped).unwrap();
    assert!(differs(&d, &b.disk()).is_empty());
}

/// Up to 0.6.1 the root shell needed three changes more. Nobody gets them any more, a headset that has
/// them needs no change, and the undo knows them.
#[test]
fn an_unlock_of_an_older_version_is_complete_and_can_be_undone() {
    let (t, d) = invented();
    let b = Bench::new("older-unlock", t, d.clone());
    assert!(!everything_on().contains(&"old"));
    b.bring(&Goal::On(vec!["base", "setup", "native", "export", "old", "root"])).unwrap();
    assert_eq!(differs(&d, &b.disk()).len(), ALL + 6);
    assert_eq!((b.state("old"), b.state("root")), (State::Patched, State::Patched));
    assert!(!b.bring(&everything()).unwrap(), "nothing to do");
    assert!(b.bring(&Goal::AsShipped).unwrap());
    assert!(differs(&d, &b.disk()).is_empty());
    b.bring(&everything()).unwrap();
    assert_eq!((b.state("old"), b.state("root")), (State::Stock, State::Patched));
    assert_eq!(differs(&d, &b.disk()).len(), ALL);
}

#[test]
fn pairing_help_comes_and_goes() {
    let (t, d) = invented();
    let b = Bench::new("pairing", t, d);
    b.bring(&everything()).unwrap();
    let before = b.disk();
    b.bring(&Goal::On(vec!["pairing"])).unwrap();
    assert_eq!(differs(&before, &b.disk()).len(), 2);
    b.bring(&Goal::Off(vec!["pairing"])).unwrap();
    assert!(differs(&before, &b.disk()).is_empty());
}

#[test]
fn every_trouble_at_every_step_ends_well() {
    let kinds = [Trouble::Miss, Trouble::Started, Trouble::Unseen, Trouble::Lost, Trouble::Closed, Trouble::Damaged, Trouble::Stays].into_iter().chain((0..ALL).map(Trouble::Torn));
    for trouble in kinds {
        for at in 0..3 {
            let (t, d) = invented();
            let b = Bench::new(&format!("{trouble:?}{at}"), t, d.clone());
            b.fake.borrow_mut().trouble = vec![(at, trouble)];
            let mut p = Person::default();
            b.with(&mut p, |e| e.bring(&everything())).unwrap_or_else(|e| panic!("{trouble:?} at {at}: {e}"));
            assert_eq!(differs(&d, &b.disk()).len(), ALL, "{trouble:?} at {at}");
            b.bring(&Goal::AsShipped).unwrap();
            assert!(differs(&d, &b.disk()).is_empty());
        }
    }
}

/// Wherever a change breaks off: a changed system block needs the byte that allows it, and the
/// kernel module must never call code that is not there.
#[test]
fn broken_off_anywhere_the_headset_can_start() {
    for goal in [everything(), Goal::AsShipped] {
        for stop in 0..ALL {
            let (t, d) = invented();
            let b = Bench::new(&format!("off{stop}{}", goal == Goal::AsShipped), t, d.clone());
            if goal == Goal::AsShipped {
                b.bring(&everything()).unwrap();
            }
            let n = b.fake.borrow().sessions;
            // Then the cable is out: no later session tells anything.
            b.fake.borrow_mut().trouble = vec![(n + 1, Trouble::Torn(stop)), (n + 2, Trouble::Lost), (n + 3, Trouble::Lost), (n + 4, Trouble::Lost)];
            b.bring(&goal).unwrap_err();
            let now = b.disk();
            let changed = differs(&d, &now);
            assert!(changed.is_empty() || changed.contains(&NOTES), "{goal:?} {stop}");
            // A block works only when its check bytes are changed too.
            let works = |p: &table::Patch| [p.block, p.parity_block].iter().all(|x| changed.contains(&(Slot::A.first() + x)));
            // The kernel module calls the changed code only through ROOT-2.
            let [code, call, places] = ["ROOT-1", "ROOT-2", "ROOT-3"].map(|n| works(b.table.get(n)));
            assert!(!call || code && places, "{goal:?} stopped after {stop}");
            b.fake.borrow_mut().trouble.clear();
            b.bring(&goal).unwrap();
        }
    }
}

#[test]
fn the_buttons_are_needed_again_only_after_trouble() {
    for (trouble, buttons) in [(vec![(0, Trouble::Miss)], 2), (vec![(1, Trouble::Closed)], 2), (vec![(1, Trouble::Closed), (2, Trouble::Miss)], 3), (vec![(0, Trouble::Stays)], 2), (vec![(1, Trouble::Started)], 2), (vec![(0, Trouble::Lost)], 2), (vec![(0, Trouble::Damaged)], 2)] {
        let (t, d) = invented();
        let b = Bench::new("buttons", t, d);
        b.fake.borrow_mut().trouble = trouble.clone();
        let mut p = Person::default();
        b.with(&mut p, |e| e.bring(&everything())).unwrap();
        assert_eq!((b.fake.borrow().buttons, b.fake.borrow().ways, p.asked), (buttons, buttons, 1), "{trouble:?}");
    }
    // Only a look: nobody has judged yet what was read, so it must not start by itself.
    let (t, d) = invented();
    let b = Bench::new("buttons", t, d);
    b.with(&mut Person::default(), |e| e.look().map(drop)).unwrap();
    assert_eq!(b.fake.borrow().end, Some(End::Recovery));
}

#[test]
fn a_start_between_read_and_change_forces_a_new_read() {
    for how in [Trouble::Started, Trouble::Unseen] {
        let (t, d) = invented();
        let b = Bench::new(&format!("fresh{how:?}"), t, d);
        b.fake.borrow_mut().trouble = vec![(1, how)];
        let mut p = Person::default();
        b.with(&mut p, |e| e.bring(&everything())).unwrap();
        // The same plan again: no second question.
        assert_eq!((b.fake.borrow().sessions, p.asked), (3, 1), "{how:?}");
        assert_eq!(b.fake.borrow().buttons, 2);
    }
}

/// Notes that changed since the read stop a change that would not touch them.
#[test]
fn every_change_compares_the_notes() {
    let (t, d) = invented();
    let b = Bench::new("notes", t, d);
    b.bring(&everything()).unwrap();
    b.with(&mut Person::default(), |e| {
        e.look().unwrap();
    });
    // It does not come back after the read, and somebody starts it before the change.
    let n = b.fake.borrow().sessions;
    b.fake.borrow_mut().trouble = vec![(n, Trouble::Stays)];
    struct Starts<'a>(&'a Bench);
    impl Ui for Starts<'_> {
        fn step(&mut self, _: Step) {}
        fn agree(&mut self, p: &Plan) -> bool {
            let first = p.job().unwrap().matches.len();
            assert_eq!(first, 2);
            self.0.fake.borrow_mut().disk.get_mut(&NOTES).unwrap()[BS - 1] ^= 1;
            true
        }
        fn stopped(&mut self) -> bool {
            false
        }
        fn pause(&mut self) {}
    }
    let mut h = &b.fake;
    let before = b.fake.borrow().changes;
    Engine::new(&mut h, &mut Starts(&b), &b.table, b.home.clone()).bring(&Goal::Off(vec!["root"])).unwrap();
    assert_eq!((b.fake.borrow().sessions, b.fake.borrow().changes), (n + 4, before + 1), "read, refused, read, changed");
}

/// Leaves as soon as something is not certain.
#[derive(Default)]
struct Hasty(bool);
impl Ui for Hasty {
    fn step(&mut self, s: Step) {
        self.0 |= matches!(s, Step::Note(_));
    }
    fn agree(&mut self, _: &Plan) -> bool {
        true
    }
    fn stopped(&mut self) -> bool {
        self.0
    }
    fn pause(&mut self) {}
}

#[test]
fn nobody_is_told_to_start_a_half_changed_headset() {
    let (t, d) = invented();
    let b = Bench::new("half", t, d);
    b.fake.borrow_mut().trouble = vec![(1, Trouble::Torn(9))];
    let mut h = &b.fake;
    let mut ui = Hasty::default();
    // Stop right after it. The window's test looks at what is shown meanwhile.
    let e = Engine::new(&mut h, &mut ui, &b.table, b.home.clone()).bring(&everything()).unwrap_err();
    assert!(e.starts_with(STOPPED) && e.ends_with(DO_NOT_START), "{e}");
    // Later, in another run. Even before anybody knows which headset it is.
    let e = b.with(&mut Person { leaves: true, ..Default::default() }, |e| e.look().map(drop)).unwrap_err();
    assert!(e.contains(DO_NOT_START) && e.ends_with("serial number G0000M000000"), "{e}");
    b.with(&mut Person::default(), |e| {
        let v = e.look().unwrap();
        assert!(e.states(&v).unwrap().iter().any(|s| s.3 == State::Half));
        assert_eq!(e.advice().unwrap(), DO_NOT_START);
    });
    assert_ne!(b.fake.borrow().end, Some(End::Lumin));
    // A damaged block on top of it: no plan, and the same warning.
    let at = Slot::A.first() + 31095;
    b.fake.borrow_mut().disk.get_mut(&at).unwrap()[0] ^= 1;
    for r in [b.bring(&everything()).map(drop), b.with(&mut Person::default(), |e| e.look().map(drop))] {
        assert!(r.unwrap_err().ends_with(DO_NOT_START));
    }
    b.fake.borrow_mut().disk.get_mut(&at).unwrap()[0] ^= 1;
    // The same without any record of it: changed from another computer. Every way must judge what
    // it reads, also when the answer is no.
    let half = b.disk();
    let n = b.fake.borrow().sessions;
    for way in 0..2 {
        fs::remove_dir_all(&b.home).unwrap();
        let sessions = b.fake.borrow().sessions;
        let e = match way {
            0 => b.with(&mut Person { declines: true, ..Default::default() }, |e| e.bring(&everything())).unwrap_err(),
            _ => {
                b.fake.borrow_mut().trouble = (sessions + 1..sessions + 13).map(|i| (i, Trouble::Miss)).collect();
                b.bring(&everything()).unwrap_err()
            }
        };
        assert!(e.ends_with(DO_NOT_START), "{way}: {e}");
        assert!(b.disk() == half && b.fake.borrow().end != Some(End::Lumin));
    }
    assert!(b.fake.borrow().sessions > n);
    b.fake.borrow_mut().trouble.clear();
    // Any change finishes what is half done, because the headset starts after it.
    b.bring(&Goal::Off(vec!["pairing"])).unwrap();
    b.with(&mut Person::default(), |e| {
        let v = e.look().unwrap();
        assert!(e.states(&v).unwrap().iter().all(|s| s.3 != State::Half));
        assert_eq!(e.advice().unwrap(), START_BY_HAND);
    });
}

#[test]
fn a_miss_or_a_no_is_not_a_half_change() {
    let (t, d) = invented();
    let b = Bench::new("whole", t, d);
    let e = b.with(&mut Person { declines: true, ..Default::default() }, |e| e.bring(&everything())).unwrap_err();
    assert_eq!(e, format!("{STOPPED}. {START_BY_HAND}"));
    let n = b.fake.borrow().sessions;
    b.fake.borrow_mut().trouble = (n + 1..n + 13).map(|i| (i, Trouble::Miss)).collect();
    let e = b.bring(&everything()).unwrap_err();
    assert!(e.contains("twelve misses") && e.ends_with(START_BY_HAND), "{e}");
}

#[test]
fn a_missing_driver_is_no_miss() {
    let (t, d) = invented();
    let b = Bench::new("bare", t, d);
    // More often than misses are allowed, then one short of too many.
    b.fake.borrow_mut().trouble = (0..15).map(|i| (i, Trouble::Bare)).chain((15..26).map(|i| (i, Trouble::Miss))).collect();
    let mut p = Person::default();
    assert!(b.with(&mut p, |e| e.look().map(drop)).is_ok());
    assert_eq!(b.fake.borrow().sessions, 27);
}

#[test]
fn a_headset_that_restarts_for_ever_is_healed() {
    for goal in [everything(), Goal::AsShipped] {
        let (t, d) = invented();
        let b = Bench::new(&format!("loop{}", goal == Goal::AsShipped), t, d.clone());
        b.bring(&everything()).unwrap();
        let good = b.disk();
        b.fake.borrow_mut().disk.insert(NOTES, d[&NOTES]);
        assert!(b.bring(&goal).unwrap());
        assert!(differs(if goal == Goal::AsShipped { &d } else { &good }, &b.disk()).is_empty());
    }
}

#[test]
fn system_b() {
    let (t, mut d) = invented();
    d.insert(NOTES, notes(&d, Slot::B, 2));
    let b = Bench::new("b", t, d.clone());
    b.bring(&everything()).unwrap();
    let changed = differs(&d, &b.disk());
    assert_eq!(changed.len(), ALL);
    assert!(changed.iter().all(|&x| x >= Slot::B.first()));
}

#[test]
fn stops_without_changing() {
    let refuse = |name: &str, change: &dyn Fn(&mut Disk), mut p: Person, text: &str| {
        let (t, mut d) = invented();
        change(&mut d);
        let b = Bench::new(name, t, d.clone());
        let e = b.with(&mut p, |e| e.bring(&everything())).unwrap_err();
        assert!(e.contains(text), "{name}: {e}");
        assert_eq!(b.fake.borrow().changes, 0, "{name}");
        assert!(differs(&d, &b.disk()).is_empty());
    };
    let a = Slot::A.first();
    let p = Person::default;
    refuse("declined", &|_| (), Person { declines: true, ..p() }, "canceled by user");
    refuse("left", &|_| (), Person { leaves: true, ..p() }, "canceled by user");
    refuse("foreign", &|d| d.get_mut(&(a + 31095)).unwrap()[0] ^= 1, p(), "neither the shipped nor the patched");
    refuse("release", &|d| { d.insert(a + table::BUILD_PROP[0], [0; BS]); }, p(), "release name");
    refuse("never started", &|d| { d.insert(NOTES, [0; BS]); }, p(), "Start the headset once");
    refuse("storage error", &|d| { let n = notes(d, Slot::A, 0); d.insert(NOTES, n); }, p(), "storage error");
    refuse("layout", &|d| d.get_mut(&(a + table::IDENTITY)).unwrap()[300] ^= 1, p(), "layout");
    refuse("no system", &|d| d.get_mut(&NOTES).unwrap()[40] ^= 1, p(), "neither system partition");
    refuse("second header", &|d| d.get_mut(&(a + 2_097_145)).unwrap()[..4].copy_from_slice(&0xFECF_ECFEu32.to_le_bytes()), p(), "header");
}

#[test]
fn the_real_table() {
    let t = Table::load();
    assert_eq!(t.0.len(), 15);
    // What the program on the chip takes, and what fits into its answers.
    assert!(t.0.len() * 2 < 48 && t.read_list().len() * 2 < 96);
    assert!(!t.read_list().contains(&table::FEC_HEADER));
    let text = include_str!("../data/patches-0.98.35.txt");
    // The check bytes and the limits are checked again, whatever the file says.
    for (from, to) in [("parity 2092728 0x0c0", "parity 2092728 0x0c2"), ("block 154063", "block 2080693"), ("unit 0x860", "unit 0x861")] {
        assert!(text.contains(from) && Table::parse(&text.replace(from, to)).is_err(), "{to}");
    }
}

/// Images of real headsets stay private, so this runs only where they are:
/// ML1_EVIDENCE=<folder> cargo test --release -- --nocapture
#[test]
fn gives_what_the_headset_holds() {
    let Some(dir) = std::env::var_os("ML1_EVIDENCE").map(PathBuf::from) else {
        if std::env::var_os("ML1_REQUIRE").is_some() {
            panic!("ML1_REQUIRE is set, but ML1_EVIDENCE is not set");
        }
        return eprintln!("skipped: ML1_EVIDENCE is not set");
    };
    let image = |name: &str| {
        let f = fs::File::open(dir.join(name)).unwrap();
        move |b: u32| {
            let mut p = [0; BS];
            ml1_mpk::zip::Source::read(&f, b as u64 * BS as u64, &mut p).unwrap();
            p
        }
    };
    for name in ["stock.img", "donor.img"] {
        let (stock, t) = (image(name), Table::load());
        let mut d = Disk::new();
        for s in [Slot::A, Slot::B] {
            for b in t.read_list() {
                d.insert(s.first() + b, if s == Slot::A { stock(b) } else { [0; BS] });
            }
        }
        // The donor's own notes were not saved; it gets the ones it would have.
        let own = fs::read(dir.join("mda-stock.bin")).unwrap()[..BS].try_into().unwrap();
        d.insert(NOTES, if name == "stock.img" { own } else { notes(&d, Slot::A, 2) });
        let b = Bench::new(name, t, d.clone());
        b.bring(&everything()).unwrap();
        if name == "stock.img" {
            let (today, now) = (image("today.img"), b.disk());
            for p in b.table.0.iter().filter(|p| !["OOBE-1", "LS-1"].contains(&p.name.as_str())) {
                for x in [p.block, p.parity_block] {
                    // That headset still has the older unlock.
                    let want = if p.group == "old" { d[&(Slot::A.first() + x)] } else { today(x) };
                    assert!(now[&(Slot::A.first() + x)] == want, "{} block {x}", p.name);
                }
                eprintln!("{}: as expected", p.name);
            }
        }
        b.bring(&Goal::AsShipped).unwrap();
        assert!(differs(&d, &b.disk()).is_empty());
    }
}

/// The undo of one real headset, from what this program saved while it unlocked it. Private too:
/// ML1_RECORDS=<copy of its folder> cargo test undo_of_a_recorded -- --nocapture
/// The first read must be the headset as shipped, the last read and change the present state.
#[test]
fn undo_of_a_recorded_headset() {
    let Some(dir) = std::env::var_os("ML1_RECORDS").map(PathBuf::from) else {
        return eprintln!("skipped: ML1_RECORDS is not set");
    };
    let t = Table::load();
    let mut want = vec![NOTES];
    want.extend([Slot::A, Slot::B].iter().flat_map(|s| t.read_list().into_iter().map(|b| s.first() + b)));
    let mut names: Vec<_> = fs::read_dir(&dir).unwrap().flatten().map(|e| e.path()).collect();
    names.sort();
    let of = |what: &str| names.iter().filter(|p| p.to_string_lossy().ends_with(what)).collect::<Vec<_>>();
    let read = |p: &PathBuf| crate::capture::blocks(&fs::read(p).unwrap(), &want).unwrap();
    let (reads, changes) = (of("-read.bin"), of("-change.bin"));
    let shipped = read(reads[0]);
    let mut now = read(reads[reads.len() - 1]);
    // A change sends back the blocks that it wrote.
    let last = fs::read(changes[changes.len() - 1]).unwrap();
    for i in (0..last.len().saturating_sub(16 + BS)).filter(|i| last[*i..].starts_with(b"UFEB")) {
        now.insert(u32::from_le_bytes(last[i + 4..i + 8].try_into().unwrap()), last[i + 16..i + 16 + BS].try_into().unwrap());
    }
    let changed = differs(&shipped, &now);
    eprintln!("{} blocks differ from the headset as shipped", changed.len());
    assert!(changed.len() >= ALL - 1);
    for records in [true, false] {
        let b = Bench::new(&format!("recorded{records}"), Table::load(), now.clone());
        let home = b.home.join("G0000M000000");
        fs::create_dir_all(&home).unwrap();
        if records {
            for p in &names {
                fs::copy(p, home.join(p.file_name().unwrap())).unwrap();
            }
        }
        assert!(b.bring(&Goal::AsShipped).unwrap());
        let left = differs(&shipped, &b.disk());
        eprintln!("undo, {} this computer's records: {} blocks differ {left:?}", if records { "with" } else { "without" }, left.len());
        assert!(left.is_empty());
        assert!(b.bring(&everything()).unwrap());
        let other = differs(&now, &b.disk());
        eprintln!("unlocked again: {} blocks differ from today {other:?}", other.len());
        // An unlock up to 0.6.1 also changed the game's start picture. That alone is as shipped now.
        let old: Vec<u32> = [Slot::A, Slot::B].iter().flat_map(|s| {
            b.table.0.iter().filter(|p| p.group == "old").flat_map(|p| [p.block, p.parity_block]).map(|x| s.first() + x).collect::<Vec<_>>()
        }).collect();
        assert!(other.iter().all(|x| old.contains(x) && b.disk()[x] == shipped[x]));
        assert!([0, 6].contains(&other.len()));
    }
}

#[test]
fn from_a_running_headset_without_the_buttons() {
    let start = |name: &str, trouble: Vec<(usize, Trouble)>| {
        let (t, d) = invented();
        let b = Bench::new(name, t, d);
        b.fake.borrow_mut().trouble = trouble;
        b
    };
    // Asked for: not once a hand on the buttons, and all is changed.
    let b = start("from-here", vec![(0, Trouble::Started)]);
    let mut p = Person { from_here: true, ..Default::default() };
    assert!(b.with(&mut p, |e| e.bring(&everything())).unwrap());
    assert_eq!((b.fake.borrow().buttons, p.asked), (0, 1));
    // Back in the same way.
    let n = b.fake.borrow().sessions;
    b.fake.borrow_mut().trouble = vec![(n, Trouble::Started)];
    assert!(b.with(&mut p, |e| e.bring(&Goal::AsShipped)).unwrap());
    assert_eq!(b.fake.borrow().buttons, 0);
    // Not asked for: as always.
    let b = start("from-buttons", vec![(0, Trouble::Started)]);
    assert!(b.bring(&everything()).unwrap());
    assert!(b.fake.borrow().buttons > 0 && !b.fake.borrow().from_lumin);
    // It does not go: no miss is counted, the buttons do it.
    let b = start("clings", vec![(0, Trouble::Started), (0, Trouble::Clings)]);
    let mut p = Person { from_here: true, ..Default::default() };
    assert!(b.with(&mut p, |e| e.bring(&everything())).unwrap());
    assert_eq!(b.fake.borrow().buttons, 1);
    assert!(!p.steps.iter().any(|s| matches!(s, Step::Missed(..))));
    assert!(p.steps.iter().any(|s| matches!(s, Step::Note(t) if t.contains("does not count as a missed attempt"))));
    // It goes, but the way in misses: that one counts, and then it is dark, so the buttons.
    let b = start("from-here-miss", vec![(0, Trouble::Started), (0, Trouble::Miss)]);
    let mut p = Person { from_here: true, ..Default::default() };
    assert!(b.with(&mut p, |e| e.bring(&everything())).unwrap());
    assert_eq!(b.fake.borrow().buttons, 1);
    assert_eq!(p.steps.iter().filter(|s| matches!(s, Step::Missed(1, _))).count(), 1);

    // Stopping right after a clinging headset must not say it is waiting with a dark display;
    // stopping after an actual miss in recovery mode still must.
    struct StopAfter {
        on_miss: bool,
        stop: bool,
    }
    impl Ui for StopAfter {
        fn from_here(&mut self, _: &str) -> bool { true }
        fn step(&mut self, s: Step) {
            match s {
                Step::Note(t) if !self.on_miss && t.starts_with(crate::usb::LUMIN_STAYS) => self.stop = true,
                Step::Missed(..) if self.on_miss => self.stop = true,
                _ => {}
            }
        }
        fn agree(&mut self, _: &Plan) -> bool { true }
        fn stopped(&mut self) -> bool { self.stop }
        fn pause(&mut self) {}
    }
    let b = start("clings-stop", vec![(0, Trouble::Started), (0, Trouble::Clings)]);
    let mut u = StopAfter { on_miss: false, stop: false };
    let mut h = &b.fake;
    let err = Engine::new(&mut h, &mut u, &b.table, b.home.clone()).bring(&everything()).unwrap_err();
    assert_eq!(err, STOPPED, "{err}");
    let b = start("from-here-miss-stop", vec![(0, Trouble::Started), (0, Trouble::Miss)]);
    let mut u = StopAfter { on_miss: true, stop: false };
    let mut h = &b.fake;
    let err = Engine::new(&mut h, &mut u, &b.table, b.home.clone()).bring(&everything()).unwrap_err();
    assert_eq!(err, format!("{STOPPED}. {START_BY_HAND}"), "{err}");
}

/// The same number, but another build: refused with a reason that is not a riddle.
#[test]
fn the_business_edition_is_refused_by_name() {
    let (t, mut d) = invented();
    let page = d.get_mut(&(Slot::A.first() + table::BUILD_PROP[0])).unwrap();
    let at = page.windows(3).position(|w| w == b"A4C").unwrap();
    page[at + 2] = b'D';
    let b = Bench::new("business", t, d.clone());
    let err = b.with(&mut Person::default(), |e| e.bring(&everything())).unwrap_err();
    assert!(err.contains("Only 0.98.35 is supported, and only the build A4C") && err.contains("business edition"), "{err}");
    assert!(differs(&d, &b.disk()).is_empty());
}

/// Undo and a new unlock on the images of a whole backup, written into copies, so that another tool can compare
/// all of the system with Magic Leap's signature, not only the blocks that this program knows. Private:
/// ML1_BACKUP=<its images folder> ML1_OUT=<empty folder> cargo test undo_of_a_whole -- --nocapture
#[test]
fn undo_of_a_whole_backup() {
    let (Some(dir), Some(out)) = (std::env::var_os("ML1_BACKUP").map(PathBuf::from), std::env::var_os("ML1_OUT").map(PathBuf::from)) else {
        return eprintln!("skipped: ML1_BACKUP and ML1_OUT are not set");
    };
    let page = |name: &str, b: u32| {
        let mut p = [0; BS];
        ml1_mpk::zip::Source::read(&fs::File::open(dir.join(name)).unwrap(), b as u64 * BS as u64, &mut p).unwrap();
        p
    };
    let t = Table::load();
    let mut d = Disk::from([(NOTES, page("MDA.img", 4))]);
    for (s, name) in [(Slot::A, "APP.img"), (Slot::B, "APP_b.img")] {
        d.extend(t.read_list().into_iter().map(|b| (s.first() + b, page(name, b))));
    }
    let b = Bench::new("whole", t, d.clone());
    for (goal, name) in [(Goal::AsShipped, "undone"), (everything(), "unlocked")] {
        assert!(b.bring(&goal).unwrap());
        let now = b.disk();
        let changed = differs(&d, &now);
        eprintln!("{name}: {} blocks differ from the backup: {changed:?}", changed.len());
        fs::write(out.join(format!("{name}-notes.bin")), now[&NOTES]).unwrap();
        let copy = out.join(format!("{name}.img"));
        fs::copy(dir.join("APP.img"), &copy).unwrap();
        let mut f = fs::OpenOptions::new().write(true).open(copy).unwrap();
        for x in changed.into_iter().filter(|x| *x != NOTES) {
            let at = x.checked_sub(Slot::A.first()).unwrap() as u64 * BS as u64;
            f.seek(SeekFrom::Start(at)).unwrap();
            f.write_all(&now[&x]).unwrap();
        }
    }
}

/// "Check the headset" on the saved partitions of a real one, which other tools changed. Private:
/// ML1_SAVED=<folder with a.img, b.img, notes.img> cargo test check_of_a_saved -- --nocapture
#[test]
fn check_of_a_saved_headset() {
    let Some(dir) = std::env::var_os("ML1_SAVED").map(PathBuf::from) else {
        return eprintln!("skipped: ML1_SAVED is not set");
    };
    let page = |name: &str, b: u32| {
        let mut p = [0; BS];
        ml1_mpk::zip::Source::read(&fs::File::open(dir.join(name)).unwrap(), b as u64 * BS as u64, &mut p).unwrap();
        p
    };
    let t = Table::load();
    let mut d = Disk::from([(NOTES, page("notes.img", 0))]);
    for (s, name) in [(Slot::A, "a.img"), (Slot::B, "b.img")] {
        d.extend(t.read_list().into_iter().map(|b| (s.first() + b, page(name, b))));
    }
    let b = Bench::new("saved", t, d.clone());
    let mut p = Person::default();
    let told = b.with(&mut p, |e| {
        let v = e.look()?;
        Ok::<_, String>(format!("{}\n{:?}\nunfinished: {}", crate::worker::status(e, &v)?, e.advice(), e.unfinished()))
    });
    eprintln!("{}", told.unwrap());
    assert!(b.disk() == d && b.fake.borrow().changes == 0, "only read");
    for (name, goal) in [("the whole unlock", everything()), ("the undo", Goal::Undone), ("the undo that also forbids changes", Goal::AsShipped)] {
        let mut p = Person { declines: true, ..Default::default() };
        let r = b.with(&mut p, |e| e.bring(&goal));
        eprintln!("{name}: {r:?}, asked {} time(s)", p.asked);
        b.fake.borrow_mut().waits = 0;
    }
    assert!(b.disk() == d);
}

/// Never the real folders and keys of whoever runs the tests.
pub fn own_home() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let dir = std::env::temp_dir().join(format!("ml1-home-{}", std::process::id()));
        // It exists on every computer, and the folder for backups is only made inside it.
        std::fs::create_dir_all(&dir).unwrap();
        std::env::set_var("PHYDRE_CONFIG", &dir);
        std::env::set_var("HOME", &dir);
    });
}

/// Everything a change can leave behind, then every goal, broken off at every point.
#[test]
fn every_goal_from_every_half_done_state() {
    let no_root = || Goal::On(vec!["base", "setup", "native"]);
    let off = || Goal::Undone;
    let goals = [everything(), no_root(), Goal::On(vec!["pairing"]), Goal::Off(vec!["pairing"]), off(), Goal::AsShipped];
    let (t, stock) = invented();
    let b = Bench::new("all", t, stock.clone());
    let a = Slot::A.first();
    let mode = |d: &Disk| crate::capture::verity(&d[&NOTES]).unwrap().mode;
    let safe = |d: &Disk, what: &str| {
        let changed = differs(&stock, d);
        let works = |n: &str| { let p = b.table.get(n); [p.block, p.parity_block].iter().all(|x| changed.contains(&(a + x))) };
        assert!(!works("ROOT-2") || works("ROOT-1") && works("ROOT-3"), "{what}");
        mode(d) == 1 || changed.iter().all(|x| *x == NOTES)
    };
    let put = |d: &Disk| b.fake.borrow_mut().disk = d.clone();
    let plan = |goal: &Goal| -> Vec<(u32, Page)> {
        // The blocks in their order, from the job itself.
        struct Peek(Vec<(u32, Page)>, bool);
        impl Ui for Peek {
            fn step(&mut self, _: Step) {}
            fn agree(&mut self, p: &Plan) -> bool {
                self.0 = p.job().unwrap().changes.iter().map(|c| (c.block, c.after)).collect();
                self.1 = p.more;
                false
            }
            fn stopped(&mut self) -> bool { false }
            fn pause(&mut self) {}
        }
        b.fake.borrow_mut().waits = 0;
        let (mut h, mut ui) = (&b.fake, Peek(vec![], false));
        let _ = Engine::new(&mut h, &mut ui, &b.table, b.home.clone()).bring(goal);
        ui.0
    };
    // Whole ones first, then what is left when the way between two of them breaks off.
    let mut whole = vec![stock.clone()];
    for g in [no_root(), everything(), Goal::On(vec!["old"]), Goal::On(vec!["pairing"])] {
        put(whole.last().unwrap());
        b.fake.borrow_mut().waits = 0;
        b.bring(&g).unwrap();
        whole.push(b.disk());
    }
    let mut starts = vec![];
    for d in &whole {
        for g in &goals {
            put(d);
            let mut now = d.clone();
            for (block, page) in plan(g) {
                starts.push(now.clone());
                now.insert(block, page);
            }
        }
        // The state that restarts for ever.
        let mut d = d.clone();
        d.insert(NOTES, stock[&NOTES]);
        starts.push(d);
    }
    let mut seen = std::collections::BTreeSet::new();
    starts.retain(|d| seen.insert(d.iter().map(|(k, v)| format!("{k}{}", sha(v))).collect::<String>()));
    assert!(starts.len() > 30, "{}", starts.len());
    for (i, d) in starts.iter().enumerate() {
        let could = safe(d, "start");
        for g in &goals {
            let what = format!("{i} {g:?}");
            put(d);
            let mut now = d.clone();
            for (n, (block, page)) in plan(g).into_iter().enumerate() {
                now.insert(block, page);
                // The first write of a headset that restarts for ever already heals that.
                assert!(safe(&now, &what) || !could && *g == Goal::AsShipped || !could && *g == off(), "{what} write {n}");
            }
            put(d);
            b.fake.borrow_mut().waits = 0;
            let changed = b.bring(g).unwrap();
            assert!(b.disk() == now, "{what}");
            assert!(safe(&now, &what), "{what}: restarts for ever");
            b.fake.borrow_mut().waits = 0;
            b.with(&mut Person::default(), |e| {
                let v = e.look().unwrap();
                assert!(e.states(&v).unwrap().iter().all(|s| s.3 != State::Half), "{what}");
                assert_eq!(e.advice().unwrap(), START_BY_HAND, "{what} {changed}");
            });
            // Nobody gets a root shell or the pairing help from clearing up.
            let has = |d: &Disk, n: &str| { let p = b.table.get(n); [p.block, p.parity_block].iter().all(|x| d[&(a + x)] != stock[&(a + x)]) };
            for (patch, asked) in [("ROOT-2", *g == everything()), ("LS-1", *g == Goal::On(vec!["pairing"]))] {
                assert!(!has(&now, patch) || asked || has(d, patch), "{what} {patch}");
            }
        }
    }
}

#[test]
fn a_storage_error_has_its_own_advice() {
    let (t, d) = invented();
    let b = Bench::new("storage", t, d);
    b.bring(&everything()).unwrap();
    let zero = notes(&b.disk(), Slot::A, 0);
    b.fake.borrow_mut().disk.insert(NOTES, zero);
    b.with(&mut Person::default(), |e| {
        e.look().unwrap();
        assert_eq!(e.advice().unwrap(), STORAGE);
    });
    for g in [everything(), Goal::AsShipped] {
        assert!(b.bring(&g).unwrap_err().ends_with(STORAGE));
    }
}

/// Its number is in no record yet, so a report could not hide it.
#[test]
fn another_headset_is_not_named() {
    let (t, d) = invented();
    let b = Bench::new("swap", t, d);
    b.fake.borrow_mut().trouble = vec![(1, Trouble::Unseen)];
    let e = b.with(&mut Person::default(), |e| {
        e.look().unwrap();
        e.serial = "G0000M000001".into();
        fs::create_dir_all(e.dir()).unwrap();
        e.bring(&everything()).unwrap_err()
    });
    assert!(e.starts_with("this is another headset") && !e.contains("G0000M") && !e.contains("Power"), "{e}");
}

/// Experimental mode lets community testers inspect/patch another release ONLY if every block hash matches.
#[test]
fn allow_untested_still_verifies_block_hashes() {
    let (t, mut d) = invented();
    let page = d.get_mut(&(Slot::A.first() + table::BUILD_PROP[0])).unwrap();
    let at = page.windows(8).position(|w| w == b":0.98.35").unwrap();
    page[at + 7] = b'3'; // 0.98.33
    // 1. With default allow_untested = false, 0.98.33 is rejected.
    let b1 = Bench::new("untested-off", invented().0, d.clone());
    let err = b1.with(&mut Person::default(), |e| e.look().err().unwrap());
    assert!(err.contains("Only 0.98.35 is supported"), "{err}");
    // 2. With allow_untested = true and matching blocks, a read-only look succeeds.
    let b2 = Bench::new("untested-on", invented().0, d.clone());
    b2.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        assert!(e.look().is_ok());
    });
    // 3. With allow_untested = true and a differing block byte, bring() refuses to write anything.
    let patch_block = Slot::A.first() + t.0[0].block;
    d.get_mut(&patch_block).unwrap()[0] ^= 0xff;
    let b3 = Bench::new("untested-mismatch", t, d);
    let err = b3.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        e.bring(&everything())
    }).unwrap_err();
    assert!(err.contains("nothing will be written"), "{err}");
    assert_eq!(b3.fake.borrow().changes, 0);
}

/// If Phydre restarts after an experimental-release change was started or finished (when allow_untested
/// resets to false), resuming or undoing our own change must still work, while a plain check or a
/// different release must stay refused.
#[test]
fn interrupted_untested_release_can_resume_and_undo_after_restart() {
    let (t, mut d) = invented();
    let page = d.get_mut(&(Slot::A.first() + table::BUILD_PROP[0])).unwrap();
    let at = page.windows(8).position(|w| w == b":0.98.35").unwrap();
    page[at + 7] = b'3'; // 0.98.33
    let stock = d.clone();
    let b = Bench::new("untested-resume-undo", t, d);

    // 1. Plain read-only Check (look) with allow_untested = true does NOT let a later Unlock run without opt-in.
    b.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        assert!(e.look().is_ok());
    });
    let err = b.with(&mut Person::default(), |e| e.bring(&everything())).unwrap_err();
    assert!(err.contains("Only 0.98.35 is supported"), "{err}");

    // 2. Unlock on 0.98.33 with allow_untested = true writes release.txt.
    assert!(b.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        e.bring(&everything())
    }).unwrap());
    assert_eq!(differs(&stock, &b.disk()).len(), ALL);

    // 3. Even after release.txt exists, a fresh Unlock (Goal::On) without an open mark stays refused when allow_untested = false.
    let err = b.with(&mut Person::default(), |e| e.bring(&everything())).unwrap_err();
    assert!(err.contains("Only 0.98.35 is supported"), "{err}");

    // 4. With an open UNFINISHED mark AND matching release.txt, Resume succeeds with allow_untested = false.
    let mark = b.home.join("G0000M000000").join(crate::files::UNFINISHED);
    crate::files::replace(&mark, "").unwrap();
    b.with(&mut Person::default(), |e| {
        assert!(!e.allow_untested);
        assert!(e.bring(&everything()).is_ok(), "must be able to resume own interrupted experimental change");
    });
    assert!(!mark.exists());

    // 5. With an open mark on a DIFFERENT release than release.txt, Resume is refused.
    crate::files::replace(&mark, "").unwrap();
    crate::files::replace(&b.home.join("G0000M000000").join("release.txt"), "other-release").unwrap();
    let err = b.with(&mut Person::default(), |e| e.bring(&everything())).unwrap_err();
    assert!(err.contains("Only 0.98.35 is supported"), "{err}");
    let _ = fs::remove_file(&mark);

    // 6. Restore matching release.txt -> Undo (Goal::AsShipped) succeeds with allow_untested = false.
    let rel = "ml/phaedra_full/phaedra:0.98.33/A4C.220708.01/78:user/release-keys";
    crate::files::replace(&b.home.join("G0000M000000").join("release.txt"), rel).unwrap();
    assert!(b.with(&mut Person::default(), |e| {
        assert!(!e.allow_untested);
        e.bring(&Goal::AsShipped)
    }).unwrap());
    assert!(differs(&stock, &b.disk()).is_empty());

    // 7. If Check (look) with allow_untested = true discovers a half-changed headset, settle() records
    // both UNFINISHED and release.txt so Resume works after restarting with allow_untested = false.
    let n = b.fake.borrow().sessions;
    b.fake.borrow_mut().trouble = vec![(n + 1, Trouble::Torn(2)), (n + 2, Trouble::Lost), (n + 3, Trouble::Lost), (n + 4, Trouble::Lost)];
    let _ = b.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        e.bring(&everything())
    });
    b.fake.borrow_mut().trouble.clear();
    let _ = fs::remove_file(&mark);
    let _ = fs::remove_file(b.home.join("G0000M000000").join("release.txt"));
    b.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        assert!(e.look().is_ok());
    });
    assert!(mark.exists() && b.home.join("G0000M000000").join("release.txt").exists());
    assert!(b.with(&mut Person::default(), |e| {
        assert!(!e.allow_untested);
        e.bring(&everything())
    }).unwrap());
}

/// Experimental mode with missing BUILD_PROP compares all blocks and logs them, but never writes.
#[test]
fn allow_untested_missing_build_prop_compares_without_writing() {
    for slot in [Slot::A, Slot::B] {
        let (t, mut d) = invented();
        if slot == Slot::B {
            let n = notes(&d, Slot::B, 2);
            d.insert(NOTES, n);
        }
        d.insert(slot.first() + table::BUILD_PROP[0], [0; BS]);
        d.insert(slot.first() + table::BUILD_PROP[1], [0; BS]);

        // 1. Toggle off: original error, 0 writes, journal still records layout + comparison + failure.
        let b_off = Bench::new("missing-bp-off", invented().0, d.clone());
        let err = b_off.with(&mut Person::default(), |e| e.look().err().unwrap());
        assert!(err.contains("not where 0.98.35 has it; this release is not supported"), "{err}");
        assert_eq!(b_off.fake.borrow().changes, 0);
        let j_off = fs::read_to_string(b_off.home.join("G0000M000000").join("journal.txt")).unwrap();
        assert!(j_off.contains("untested releases allowed: no"), "{j_off}");
        assert!(j_off.contains(&format!("layout {}: runs yes", slot.letter())), "{j_off}");
        assert!(j_off.contains("compare: all 15 blocks match 0.98.35"), "{j_off}");
        assert!(j_off.contains("stopped: the release name is not where 0.98.35 has it"), "{j_off}");

        // 2. Toggle on, all 15 blocks match: STILL refuses to write and creates no release.txt.
        let b_match = Bench::new("missing-bp-match", invented().0, d.clone());
        let err = b_match.with(&mut Person::default(), |e| {
            e.allow_untested = true;
            e.bring(&everything())
        }).unwrap_err();
        assert!(err.contains("only compared it") && err.contains("all 15 checked blocks match 0.98.35") && err.contains("Nothing was changed"), "{err}");
        assert_eq!(b_match.fake.borrow().changes, 0);
        assert!(!b_match.home.join("G0000M000000").join("release.txt").exists());

        // 3. Toggle on, 2 blocks differ: lists every differing block across look/unlock/undo/pairing, 0 writes.
        let mut d_diff = d.clone();
        let p0 = &t.0[0];
        let p1 = &t.0[1];
        d_diff.get_mut(&(slot.first() + p0.block)).unwrap()[0] ^= 0xff;
        d_diff.get_mut(&(slot.first() + p1.block)).unwrap()[0] ^= 0xff;
        for goal in [None, Some(everything()), Some(Goal::Undone), Some(Goal::On(vec!["pairing"]))] {
            let b_diff = Bench::new("missing-bp-diff", invented().0, d_diff.clone());
            let err = b_diff.with(&mut Person::default(), |e| {
                e.allow_untested = true;
                match &goal {
                    None => e.look().err().unwrap(),
                    Some(g) => e.bring(g).unwrap_err(),
                }
            });
            assert!(err.contains("2 of 15 blocks (13 matched)"), "{slot:?} {goal:?}: {err}");
            assert!(err.contains(&p0.name) && err.contains(&p1.name), "{err}");
            assert!(err.contains("Nothing was changed"), "{err}");
            assert_eq!(b_diff.fake.borrow().changes, 0);
            let j = fs::read_to_string(b_diff.home.join("G0000M000000").join("journal.txt")).unwrap();
            assert!(j.contains("compare: 13/15 match 0.98.35, 2 differ:"), "{j}");
            assert!(j.contains(&format!("{}@{}=", p0.name, p0.block)), "{j}");
        }
    }

    // 4. Missing BUILD_PROP preserves an existing UNFINISHED mark and warning.
    let (t, mut d) = invented();
    d.insert(Slot::A.first() + table::BUILD_PROP[0], [0; BS]);
    let b_mark = Bench::new("missing-bp-mark", t, d);
    let mark = b_mark.home.join("G0000M000000").join(crate::files::UNFINISHED);
    crate::files::replace(&mark, "").unwrap();
    let err = b_mark.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        e.look().err().unwrap()
    });
    assert!(mark.exists(), "must not clear UNFINISHED when compare-only exits before settle()");
    assert!(err.contains("Do not turn on this headset yet"), "{err}");
}

/// Readable non-0.98.35 releases (including A4D) list all differing blocks and journal comparison.
#[test]
fn readable_unsupported_release_lists_all_differing_blocks_and_journals() {
    let (t, mut d) = invented();
    let page = d.get_mut(&(Slot::A.first() + table::BUILD_PROP[0])).unwrap();
    let at = page.windows(4).position(|w| w == b"/A4C").unwrap();
    page[at + 3] = b'D'; // Business Edition A4D
    let (p0, p1) = (&t.0[0], &t.0[2]);
    d.get_mut(&(Slot::A.first() + p0.block)).unwrap()[0] ^= 0xaa;
    d.get_mut(&(Slot::A.first() + p1.block)).unwrap()[0] ^= 0x55;

    // 1. Toggle off: refused by version gate, yet journal captures the full comparison.
    let b_off = Bench::new("a4d-off", invented().0, d.clone());
    let err = b_off.with(&mut Person::default(), |e| e.look().err().unwrap());
    assert!(err.contains("business edition"), "{err}");
    let j = fs::read_to_string(b_off.home.join("G0000M000000").join("journal.txt")).unwrap();
    assert!(j.contains("compare: 13/15 match 0.98.35, 2 differ:"), "{j}");
    assert!(j.contains(&format!("{}@{}=", p0.name, p0.block)), "{j}");
    assert!(j.contains(&format!("{}@{}=", p1.name, p1.block)), "{j}");

    // 2. Toggle on: reports both differing blocks and writes nothing.
    let b_on = Bench::new("a4d-on", invented().0, d);
    let err = b_on.with(&mut Person::default(), |e| {
        e.allow_untested = true;
        e.bring(&everything())
    }).unwrap_err();
    assert!(err.contains("2 of 15 blocks (13 matched)"), "{err}");
    assert!(err.contains(&p0.name) && err.contains(&p1.name), "{err}");
    assert!(err.contains("neither the shipped nor the patched") && err.contains("nothing will be written"), "{err}");
    assert_eq!(b_on.fake.borrow().changes, 0);
}

/// Layout mismatch and malformed identity blocks never panic, keep the same error, and log sanitized layout.
#[test]
fn layout_mismatch_and_malformed_identity_journal_safely() {
    // 1. Salt differs -> layout check fails, journal has layout summary, block comparison, and failure reason.
    let (t, mut d) = invented();
    let id = d.get_mut(&(Slot::A.first() + table::IDENTITY)).unwrap();
    id[300] ^= 1;
    let b = Bench::new("layout-journal", t, d);
    let err = b.with(&mut Person::default(), |e| e.look().err().unwrap());
    assert!(err.contains("layout"), "{err}");
    let j = fs::read_to_string(b.home.join("G0000M000000").join("journal.txt")).unwrap();
    assert!(j.contains("layout a: runs yes, table present"), "{j}");
    assert!(j.contains("compare: all 15 blocks match 0.98.35"), "{j}");
    assert!(j.contains("stopped: this system partition has another layout"), "{j}");

    // 1b. Incomplete/empty block maps never panic in layout_summary() or plan::compare() / journal_compare().
    let empty_sys = crate::capture::System { slot: Slot::A, blocks: BTreeMap::new() };
    assert!(empty_sys.layout_summary(false).contains("identity missing"));
    assert!(crate::plan::journal_compare(&empty_sys, &Table::load()).contains("=missing"));

    // 2. Malformed identity block (oversized len, non-ASCII text) never panics in layout_summary().
    let (t, mut d) = invented();
    let id = d.get_mut(&(Slot::A.first() + table::IDENTITY)).unwrap();
    id[264..268].copy_from_slice(&u32::MAX.to_le_bytes());
    let mut blocks = BTreeMap::new();
    for blk in t.read_list() {
        blocks.insert(blk, d[&(Slot::A.first() + blk)]);
    }
    let sys = crate::capture::System { slot: Slot::A, blocks };
    let line = sys.layout_summary(true);
    assert!(line.contains("table missing"), "{line}");

    // Non-ASCII bytes in table fields are stripped.
    let mut bad_id = [0u8; BS];
    bad_id[..4].copy_from_slice(&[0x01, 0xB0, 0x01, 0xB0]);
    let raw = b"1 a b 4096\x07 4096 2064436 0 sha256\x1b root salt";
    bad_id[264..268].copy_from_slice(&(raw.len() as u32).to_le_bytes());
    bad_id[268..268 + raw.len()].copy_from_slice(raw);
    let mut blocks = BTreeMap::new();
    for blk in t.read_list() {
        blocks.insert(blk, d[&(Slot::A.first() + blk)]);
    }
    blocks.insert(table::IDENTITY, bad_id);
    let sys2 = crate::capture::System { slot: Slot::A, blocks };
    let line2 = sys2.layout_summary(false);
    assert!(line2.is_ascii() && !line2.contains('\x07') && !line2.contains('\x1b'), "{line2:?}");
    assert!(line2.contains("salt differs"), "{line2}");

    // 3. Failure before a serial is known must never write a stray journal.txt in the records root.
    let (t, d) = invented();
    let b_no_serial = Bench::new("no-serial-journal", t, d);
    let err = b_no_serial.with(&mut Person { leaves: true, ..Person::default() }, |e| e.look().err().unwrap());
    assert!(err.contains("canceled"), "{err}");
    assert!(!b_no_serial.home.join("journal.txt").exists());
}

/// AGENTS.md is printed by `phydre agents`; keep its safety-stop and driver keywords in sync with src/.
#[test]
fn agents_guide_matches_safety_warnings() {
    let guide = include_str!("../AGENTS.md");
    let stop_lead = crate::engine::DO_NOT_START.split(':').next().unwrap();
    assert!(guide.contains(stop_lead), "AGENTS.md must quote \"{stop_lead}\"");
    let driver_lead = crate::words::need(crate::engine::Need::Help(crate::usb::Trouble::Driver)).0;
    assert!(guide.contains(driver_lead), "AGENTS.md must quote \"{driver_lead}\"");
}

/// Whoever has only the program file has no `docs` folder: messages must help by themselves.
/// It reads the sources, which are not there where the Windows build is tried out.
#[cfg(unix)]
#[test]
fn messages_need_no_other_file() {
    for f in fs::read_dir(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src")).unwrap().flatten() {
        let f = f.path();
        if f.extension().is_none_or(|e| e != "rs") || f.to_string_lossy().contains("tests") {
            continue;
        }
        for l in fs::read_to_string(&f).unwrap().lines() {
            assert!(!l.contains("docs/") || l.contains("include_") || l.trim_start().starts_with("//"), "{}: {l}", f.display());
        }
    }
}

/// A miss leaves no file, so the next start of the program began with its number again.
#[test]
fn tries_keep_counting_after_misses() {
    use crate::engine::last_try;
    assert_eq!(last_try("1 012 read: ready for the next\n2 Phydre 0.8.3, linux\n3 016 read: missed, why\n4 013 change: program 00\nblock 409203 MXS-1\n5 layout a: x\n"), Some(16));
    assert_eq!(last_try("5 agreed\n  block 154063   MXS-2 patched: /x\n"), None);
    let b = Bench::new("numbers", invented().0, invented().1);
    let dir = b.home.join("G0000M000000");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("journal.txt"), "1798743764 016 read: missed, mark 4 of 10\n").unwrap();
    b.with(&mut Person::default(), |e| e.look().map(|_| ())).unwrap();
    assert!(fs::read_to_string(dir.join("journal.txt")).unwrap().contains(" 017 read: program "));
    assert!(dir.join("017-read.bin").exists());
}
