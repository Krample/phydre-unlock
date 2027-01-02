//! The whole way, step by step: read, compare, show, ask, change, look at the proof.
//! The window and the command line both use this.
use crate::{
    about,
    capture::{self, Slot, System, Verity, NOTES},
    collect::{self, Collection},
    files, hex,
    job::{End, Job},
    plan::{self, Kept, Plan, State},
    sha,
    table::Table,
    usb::{self, Headset, Mode, Outcome, Progress, Trouble},
    Res,
};
use std::{fs, io::Write as _, path::PathBuf, time::Duration};

/// The program for the headset's chip, built from chip/.
pub const PROGRAM: &[u8] = include_bytes!("../data/ml1-chip.bin");

/// What the person at the headset has to do before we can go on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Need {
    /// Hold Volume Down + Power.
    Fastboot,
    /// Switch off first: the chip waits in recovery mode with a dark screen.
    OffFromRecovery,
    /// Switch off first: Lumin runs.
    OffFromLumin,
    OnlyOne,
    Help(Trouble),
}

#[derive(Clone, Debug, PartialEq)]
pub enum Step {
    Need(Need),
    /// `true`: this session changes something.
    Session(Progress, bool),
    /// The way in did not open; how often so far. Nothing happened to the headset.
    Missed(usize, String),
    /// Something worth telling.
    Note(String),
}

pub trait Ui {
    fn step(&mut self, s: Step);
    /// Shows the plan. Only `true` starts the change.
    fn agree(&mut self, p: &Plan) -> bool;
    /// The person wants to stop. Only looked at while nothing runs on the headset.
    fn stopped(&mut self) -> bool;
    /// Which headset it is, and once that was read: its release and the name of the product.
    fn headset(&mut self, _serial: &str, _read: Option<(&str, &str)>) {}
    /// A change of this headset may be half done, so nobody may start it. Told together with each
    /// need. `sure`: it is the one on the cable; otherwise nobody knows yet.
    fn unfinished(&mut self, _serial: Option<&str>, _sure: bool) {}
    /// The headset runs and has to be switched off. `true`: the person wants this program to send it
    /// into recovery mode instead. Asked again and again until it is off.
    fn from_here(&mut self, _serial: &str) -> bool {
        false
    }
    /// Between two looks at the USB ports.
    fn pause(&mut self) {
        std::thread::sleep(Duration::from_millis(500));
    }
}

pub struct Engine<'a> {
    pub headset: &'a mut dyn Headset,
    pub ui: &'a mut dyn Ui,
    pub table: &'a Table,
    /// Records of all headsets.
    pub home: PathBuf,
    /// Also accept 0.98.30, where the same blocks were patched on one headset.
    pub older: bool,
    /// Experimental: allow any release that has readable BUILD_PROP; block SHA-256 checks still apply.
    pub allow_untested: bool,
    pub serial: String,
    /// Grows whenever Lumin was seen. A read from before is then worthless.
    starts: u32,
    count: u32,
    /// Our last program waits for one more job, or brought the headset back into recovery mode.
    back: bool,
    /// It is not running, as far as we know.
    dark: bool,
    /// Its notes tell of a storage error, which this program does not touch.
    storage: bool,
    /// Somebody plugged in another one meanwhile.
    other: bool,
}

/// What one headset looks like right now.
pub struct View {
    pub notes: Verity,
    pub system: System,
    starts: u32,
}

/// Which patches, in which direction.
#[derive(Clone, Debug, PartialEq)]
pub enum Goal {
    /// These groups on, in this order.
    On(Vec<&'static str>),
    Off(Vec<&'static str>),
    /// Everything of ours off, and the headset goes on accepting changed blocks. So it also starts
    /// if another tool left something that this program does not know. Without that, it restarts for
    /// ever; this goal then ends that, too, when nothing of ours is left.
    Undone,
    /// Everything off, and changes forbidden again as shipped. Only for a system that nobody else changed.
    AsShipped,
}

pub const STOPPED: &str = "canceled by user";
pub const DO_NOT_START: &str = "Do not turn on this headset yet: a previous system change may be incomplete. Leave it off and connected, then resume setup or undo the changes so Phydre can finish safely. If that fails, save a report under Help and recovery";
pub const STORAGE: &str = "Start the headset once normally: hold Power for 15 seconds, then press Power once briefly. Wait 2 minutes and check it again. If this message stays, save a report under Help and recovery";
/// Never seen so far.
pub const BOTH: &str = "both system partitions of this headset hold the same system, so this program cannot tell which one starts. Nothing was changed. Save a report under Help and recovery and ask for help";
/// Blocks for the first and the second job over one connection: 6 and 4 transfers of 15 blocks, and 2 of text.
/// 12 in all, as many as an unlock takes.
const FIRST: usize = 90;
const SECOND: usize = 60;
/// Then something else is wrong.
const MISSES: usize = 12;
pub const START_BY_HAND: &str = "The headset is waiting with a dark display: hold Power for 15 seconds, then press Power once briefly to start it";
/// "old" is never put on: it opened the root shell's way out up to 0.6.1, and is only taken back.
pub const ALL: [&str; 7] = ["pairing", "root", "old", "export", "native", "setup", "base"];

/// The program said that all of this very job was done.
fn finished(answer: &[u8], job: &Job) -> bool {
    capture::lines(answer).last().is_some_and(|l| format!("ML1 {l}") == job.receipt())
}

fn last_word(lines: &[String]) -> String {
    lines.iter().rev().find(|l| l.starts_with("FAIL")).or(lines.last()).cloned().unwrap_or("no answer".into())
}

/// The highest number of a try in the journal, from lines like "1798743242 013 read: program …".
pub(crate) fn last_try(journal: &str) -> Option<u32> {
    let number = |l: &str| {
        let mut w = l.split(' ');
        let (time, n, label) = (w.next()?, w.next()?, w.next()?);
        (time.parse::<u64>().is_ok() && n.len() >= 3 && matches!(label, "read:" | "change:")).then(|| n.parse().ok())?
    };
    journal.lines().filter_map(number).max()
}

fn io<T>(r: std::io::Result<T>) -> Res<T> {
    r.map_err(|e| format!("cannot keep the records: {e}"))
}

impl<'a> Engine<'a> {
    pub fn new(headset: &'a mut dyn Headset, ui: &'a mut dyn Ui, table: &'a Table, home: PathBuf) -> Self {
        Engine { headset, ui, table, home, older: false, allow_untested: false, serial: String::new(), starts: 0, count: 0, back: false, dark: false, storage: false, other: false }
    }

    pub fn dir(&self) -> PathBuf {
        self.home.join(&self.serial)
    }

    fn mark(&self) -> PathBuf {
        self.dir().join(files::UNFINISHED)
    }

    /// The headset with an open change, and whether it is surely the one on the cable. Without a
    /// serial number any headset's mark counts.
    fn open(&self) -> Option<(String, bool)> {
        if self.serial.is_empty() {
            files::unfinished(&self.home).map(|s| (s, false))
        } else {
            self.mark().exists().then(|| (self.serial.clone(), !self.other))
        }
    }

    pub fn unfinished(&self) -> bool {
        self.open().is_some()
    }

    fn warn(&mut self) {
        let open = self.open();
        self.ui.unfinished(open.as_ref().map(|o| &*o.0), open.as_ref().is_some_and(|o| o.1));
    }

    /// Judges what was just read, whatever it was read for.
    fn settle(&mut self, v: &View) -> Res<()> {
        self.storage = v.notes.mode == 0;
        // Nothing that this program could finish.
        if self.storage {
            return self.finish();
        }
        let states = self.states(v)?;
        let half = states.iter().any(|s| s.3 == State::Half);
        // Changed blocks that the notes forbid let it restart for ever.
        if !half && (v.notes.mode == 1 || states.iter().all(|s| s.3 == State::Stock)) {
            self.finish()
        } else {
            if let Some(release) = v.system.release() {
                io(fs::write(self.release_file(), release))?;
            }
            io(fs::write(self.mark(), ""))
        }
    }

    fn finish(&self) -> Res<()> {
        if self.mark().exists() { io(fs::remove_file(self.mark())) } else { Ok(()) }
    }

    /// What to do with the headset now that this program leaves it alone.
    pub fn advice(&self) -> Option<String> {
        match self.open() {
            _ if self.storage => Some(STORAGE.into()),
            Some((_, true)) => Some(DO_NOT_START.into()),
            Some((serial, false)) => Some(format!("{DO_NOT_START}. This is about the headset with the serial number {serial}")),
            None => (self.dark && !self.other).then(|| START_BY_HAND.into()),
        }
    }

    fn advise<T>(&self, r: Res<T>) -> Res<T> {
        if let Err(e) = &r {
            if !self.serial.is_empty() && e != STOPPED {
                // Record the raw reason before advice (which may contain a serial number).
                let _ = self.note(&format!("stopped: {e}"));
            }
        }
        r.map_err(|e| self.advice().map_or(e.clone(), |a| format!("{}. {a}", e.trim_end_matches('.'))))
    }

    fn note(&self, line: &str) -> Res<()> {
        let time = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_secs());
        let mut f = io(fs::OpenOptions::new().create(true).append(true).open(self.dir().join("journal.txt")))?;
        io(writeln!(f, "{time} {line}"))
    }

    fn wait(&mut self) -> Res<()> {
        let (mut told, mut ready) = (None, 0);
        loop {
            if self.ui.stopped() {
                return Err(STOPPED.into());
            }
            let now = self.headset.seen()?;
            let trouble = now.iter().find_map(|s| s.trouble);
            let need = match (&now[..], trouble) {
                (_, Some(t)) => Need::Help(t),
                ([], _) => Need::Fastboot,
                ([one], _) if one.mode == Mode::Fastboot => {
                    // Windows needs a moment until the name can be read.
                    ready += 1;
                    if ready > 1 && !one.serial.is_empty() {
                        self.dark = true;
                        return self.found(one.serial.clone());
                    }
                    if ready > 20 {
                        return Err("the headset shows no serial number".into());
                    }
                    self.ui.pause();
                    continue;
                }
                ([one], _) if one.mode == Mode::Recovery => Need::OffFromRecovery,
                ([_], _) => Need::OffFromLumin,
                _ => Need::OnlyOne,
            };
            ready = 0;
            self.dark = need == Need::OffFromRecovery || self.dark && need != Need::OffFromLumin;
            if need == Need::OffFromLumin && told != Some(need) {
                self.starts += 1;
            }
            if told != Some(need) {
                self.ui.step(Step::Need(need));
                self.warn();
                told = Some(need);
            }
            if need == Need::OffFromLumin && !now[0].serial.is_empty() && self.ui.from_here(&now[0].serial) {
                self.found(now[0].serial.clone())?;
                self.note("the running headset is asked to go into recovery mode")?;
                self.headset.leave_lumin();
                return Ok(());
            }
            self.ui.pause();
        }
    }

    fn found(&mut self, serial: String) -> Res<()> {
        // The name becomes a folder name.
        if !about::usable(&serial) {
            return Err("the headset shows no usable serial number".into());
        }
        if self.serial.is_empty() {
            self.serial = serial;
            self.ui.headset(&self.serial, None);
            io(fs::create_dir_all(self.dir()))?;
            // Sessions of earlier runs keep their numbers. A miss leaves no file, only its line in the journal.
            let files = io(fs::read_dir(self.dir()))?.flatten().filter_map(|e| e.file_name().to_str()?.get(..3)?.parse().ok()).max();
            self.count = files.max(fs::read_to_string(self.dir().join("journal.txt")).ok().and_then(|j| last_try(&j))).unwrap_or(0);
            let _ = self.note(&format!(
                "Phydre {}, {}, untested releases allowed: {}, --older: {}",
                env!("CARGO_PKG_VERSION"),
                std::env::consts::OS,
                if self.allow_untested { "yes" } else { "no" },
                if self.older { "yes" } else { "no" },
            ));
        } else if self.serial != serial {
            // Without the numbers: this one has no records, so a report would not know to hide it.
            self.other = true;
            return Err("this is another headset than before. Work on one at a time, and plug the first one in again".into());
        }
        self.warn();
        Ok(())
    }

    /// Until the next session can start. `true`: the headset still waits in recovery mode since the
    /// last one, and nobody has to touch it.
    fn ready(&mut self) -> Res<bool> {
        if std::mem::take(&mut self.back) {
            if self.ui.stopped() {
                return Err(STOPPED.into());
            }
            let now = self.headset.seen()?;
            if matches!(&now[..], [one] if one.mode == Mode::Recovery && one.trouble.is_none()) {
                return Ok(true);
            }
            // It was there and is gone. Somebody may have started it, even if nobody saw that.
            self.starts += 1;
        }
        self.wait().map(|_| false)
    }

    /// Without a driver nothing was tried, so it does not count.
    fn missed(&mut self, miss: &mut usize, why: &str) {
        if why == usb::NO_DRIVER {
            *miss -= 1;
            return self.ui.step(Step::Note(crate::words::NO_DRIVER.into()));
        }
        if why.starts_with(usb::LUMIN_STAYS) {
            *miss -= 1;
            self.dark = false;
            return self.ui.step(Step::Note(format!("{why}. {}", crate::words::LUMIN_STAYS)));
        }
        self.ui.step(Step::Missed(*miss, why.into()));
    }

    /// One session, sent again as long as the way in does not open.
    /// `valid` is the start count that a change was made for. `None`: Lumin ran since then.
    fn send(&mut self, job: &Job, label: &str, valid: Option<u32>) -> Res<Option<Vec<u8>>> {
        let file = job.with(PROGRAM)?;
        let changes = !job.changes.is_empty();
        // What was only read may be half changed. Nobody has judged it yet when the chip restarts.
        if job.end == End::Lumin && !changes {
            return Err("a job that only reads must not start the headset".into());
        }
        let mut miss = 0;
        while miss < MISSES {
            miss += 1;
            let again = self.ready()?;
            if valid.is_some_and(|v| v != self.starts) {
                self.note(&format!("{label}: not sent, Lumin ran since the read"))?;
                return Ok(None);
            }
            self.count += 1;
            self.note(&format!("{:03} {label}: program {}", self.count, sha(&file)))?;
            let open = self.unfinished();
            if changes {
                io(fs::write(self.mark(), ""))?;
            }
            self.dark = true;
            let ui = &mut self.ui;
            match self.headset.session(&file, again, &mut |p| ui.step(Step::Session(p, changes)))? {
                Outcome::Miss(why) => {
                    if why.starts_with(usb::LUMIN_STAYS) {
                        self.dark = false;
                    }
                    // The program never ran, so all is as it was before this try.
                    if changes && !open {
                        self.finish()?;
                    }
                    self.note(&format!("{:03} {label}: missed, {why}", self.count))?;
                    self.missed(&mut miss, &why);
                }
                Outcome::Ran(data) => {
                    // The first of these files is the copy of the untouched blocks.
                    io(fs::write(self.dir().join(format!("{:03}-{label}.bin", self.count)), &data))?;
                    let asked = self.headset.asked().map_or(String::new(), |n| format!(", asked {}", crate::way_in::in_questions(n)));
                    self.note(&format!("{:03} {label}: ran, {} bytes{asked}, {}", self.count, data.len(), capture::lines(&data).join(" | ")))?;
                    if matches!(job.end, End::Wait | End::Recovery) && finished(&data, job) {
                        self.back = self.headset.back()?;
                        self.note(&format!("{:03} {label}: {}", self.count, if self.back { "ready for the next" } else { "did not come back by itself" }))?;
                    }
                    return Ok(Some(data));
                }
                Outcome::Closed(why) => {
                    if changes && !open {
                        self.finish()?;
                    }
                    self.note(&format!("{:03} {label}: not taken over the open connection, {why}", self.count))?;
                    self.ui.step(Step::Note("The headset did not take this change over the open connection, so nothing of it was done. It goes the longer way now, with the two buttons once more.".into()));
                }
            }
        }
        Err("twelve misses in a row. Try another USB port, a shorter cable, no hub".into())
    }

    /// Reads what is there and changes nothing. Afterwards the headset waits in the dark:
    /// whether it may start is only known then, see `advice`.
    pub fn look(&mut self) -> Res<View> {
        let r = self.read(End::Recovery, None);
        self.advise(r)
    }

    /// Everything needed for a decision, both systems at once. `next`: how the headset waits then.
    fn read(&mut self, next: End, goal: Option<&Goal>) -> Res<View> {
        let list = self.table.read_list();
        let all = self.answer(&list, next)?;
        let v = self.judge(all, &list, goal)?;
        self.settle(&v)?;
        Ok(v)
    }

    /// The start-up notes, and these blocks of both systems.
    fn answer(&mut self, list: &[u32], next: End) -> Res<std::collections::BTreeMap<u32, crate::Page>> {
        let mut job = Job { reads: vec![NOTES], end: next, ..Default::default() };
        for s in [Slot::A, Slot::B] {
            job.reads.extend(list.iter().map(|b| s.first() + b));
        }
        let mut why = String::new();
        for _ in 0..3 {
            let data = self.send(&job, "read", None)?.expect("reads are always sent");
            let lines = capture::lines(&data);
            match (finished(&data, &job), capture::blocks(&data, &job.reads)) {
                (true, Ok(b)) => return Ok(b),
                (true, Err(e)) => {
                    why = e;
                    // One connection has no room for a second answer of this size.
                    self.back &= next != End::Wait;
                }
                (false, _) => why = last_word(&lines),
            }
            self.ui.step(Step::Note(format!("The answer is not usable ({why}). Nothing was changed. Reading again.")));
        }
        Err(format!("three unusable answers: {why}. Use another USB port directly on the computer and try again. If it stays, save a report and ask for help"))
    }

    /// Reads what somebody needs to make the changes fit this headset's release. `asked`: more blocks of
    /// its system, by number. Writes nothing, on any release. If it cannot get all, it gives what it has.
    /// More than one only if nothing tells which system the headset starts.
    pub fn collect(&mut self, asked: &[u32]) -> Res<Vec<Collection>> {
        let r = self.gather(asked);
        self.advise(r)
    }

    fn gather(&mut self, asked: &[u32]) -> Res<Vec<Collection>> {
        let list = self.table.read_list();
        let all = self.answer(&list, End::Wait)?;
        // As after every look: is something of ours half done? A refusal is no news here.
        if let Err(e) = self.judge(all.clone(), &list, None).and_then(|v| self.settle(&v)) {
            self.note(&format!("collect goes on: {e}"))?;
        }
        let notes = capture::verity(&all[&NOTES]).ok();
        let systems = [Slot::A, Slot::B].map(|slot| System { slot, blocks: list.iter().map(|b| (*b, all[&(slot.first() + b)])).collect() });
        let running: Vec<&System> = systems.iter().filter(|s| notes.as_ref().is_some_and(|n| s.runs(n) || s.slips(n))).collect();
        // Without notes that name one: whatever looks like a system.
        let whole: Vec<&System> = systems.iter().filter(|s| s.check().is_ok()).collect();
        let (wanted, sure) = match (&running[..], &whole[..]) {
            // Both the same: then it does not matter which.
            ([one, ..], _) => (vec![*one], true),
            (_, []) => (systems.iter().collect(), false),
            _ => (whole, false),
        };
        let (mut done, mut open) = (vec![], true);
        for s in wanted {
            let about = format!(
                "{}, {}, {}",
                s.slot.letter().to_uppercase(),
                if sure { "the one that the headset starts" } else { "A GUESS: the headset's notes do not tell which system it starts" },
                s.check().map_or_else(|e| e, |_| "signed table as in 0.98.35".into())
            );
            self.note(&format!("collect from system {about}"))?;
            let (have, missing) = self.fetch(s, asked, &mut open)?;
            let stuck = missing.is_some();
            done.push(Collection::new(self.table, &have, asked, &about, missing, (!sure).then_some(s.slot)));
            if stuck {
                break;
            }
        }
        Ok(done)
    }

    /// All that is needed from one system, and why something is missing. `open`: the program on the chip
    /// has room for one more job over this connection.
    fn fetch(&mut self, system: &System, asked: &[u32], open: &mut bool) -> Res<(collect::Blocks, Option<String>)> {
        let first = system.slot.first();
        let mut have = system.blocks.clone();
        let (mut bad, mut missing) = (0, None);
        let mut guess = collect::likely();
        loop {
            let mut want = collect::find(self.table, &have).need;
            want.extend(asked);
            // Only worth a place in a job that is sent anyway.
            want.append(&mut guess);
            let mut seen = std::collections::HashSet::new();
            want.retain(|b| !have.contains_key(b) && seen.insert(*b));
            if want.is_empty() {
                break;
            }
            // The chip's own code sends about 13 times over one connection. So each takes two jobs.
            *open &= self.back;
            let left = want.len();
            want.truncate(if *open { SECOND } else { FIRST });
            self.ui.step(Step::Note(format!("Reading {} more blocks{}. Nothing is changed.", want.len(), if left > want.len() { format!(", then at least {} others", left - want.len()) } else { String::new() })));
            let job = Job { reads: want.iter().map(|b| first + b).collect(), end: if *open { End::Recovery } else { End::Wait }, ..Default::default() };
            let data = match self.send(&job, "collect", None) {
                Ok(d) => d.expect("reads are always sent"),
                Err(e) if e == STOPPED => return Err(e),
                Err(e) => {
                    missing = Some(e);
                    break;
                }
            };
            *open = job.end == End::Wait;
            match capture::blocks(&data, &job.reads) {
                Ok(b) if finished(&data, &job) => have.extend(b.into_iter().map(|(b, p)| (b - first, p))),
                r => {
                    let why = r.err().unwrap_or_else(|| last_word(&capture::lines(&data)));
                    self.ui.step(Step::Note(format!("The answer is not usable ({why}). Nothing was changed. Reading again.")));
                    bad += 1;
                    if bad == 3 {
                        missing = Some(format!("three unusable answers, the last one: {why}"));
                        break;
                    }
                }
            }
        }
        if let Some(why) = &missing {
            self.note(&format!("collect is not complete: {why}"))?;
        }
        Ok((have, missing))
    }

    fn judge(&mut self, all: std::collections::BTreeMap<u32, crate::Page>, list: &[u32], goal: Option<&Goal>) -> Res<View> {
        let notes = capture::verity(&all[&NOTES])?;
        let systems: [System; 2] = [Slot::A, Slot::B]
            .map(|slot| System { slot, blocks: list.iter().map(|b| (*b, all[&(slot.first() + b)])).collect() });
        for s in &systems {
            let _ = self.note(&s.layout_summary(s.runs(&notes)));
        }
        if notes.blanks > 0 {
            let _ = self.note(&format!("notes: {} blanks before the signature, mode {}", notes.blanks, notes.mode));
        }
        if systems.iter().any(|s| s.slips(&notes)) {
            return Err(format!("{}. Nothing was changed. {}", capture::SLIPS, about::FINAL));
        }
        let mut last = systems.into_iter().filter(|s| s.runs(&notes));
        let system = last.next().ok_or("neither system partition is the one that started last. Start the headset once normally and begin again")?;
        // Both hold the very same system, and the notes only name its signature. A guess could change
        // the one that does not start, or forbid changes while the other one still has some.
        if last.next().is_some() {
            return Err(BOTH.into());
        }
        drop(last);
        if let Err(e) = system.check() {
            // Still log the 15-block comparison for diagnostic reports; never writes.
            let _ = self.note(&plan::journal_compare(&system, self.table));
            return Err(e);
        }
        let Some(release) = system.release() else {
            let short = "the release name is not where 0.98.35 has it";
            let _ = self.note(&format!("{short}, system {}, mode {}, identity {}", system.slot.letter(), notes.mode, system.fingerprint()));
            let _ = self.note(&plan::journal_compare(&system, self.table));
            if !self.allow_untested {
                return Err(format!("{short}; this release is not supported. Nothing was changed. {}", about::FINAL));
            }
            let text = plan::compare(&system, self.table);
            return Err(format!("{short}, so this program only compared it: {text}. Nothing was changed. {}", about::FINAL));
        };
        self.note(&format!("release {release}, system {}, mode {}, identity {}", system.slot.letter(), notes.mode, system.fingerprint()))?;
        // Also told if it does not fit: then above all.
        self.ui.headset(&self.serial, Some((&release, &system.model().unwrap_or_default())));
        if !about::fits(&release) || !plan::strangers(&system, self.table).is_empty() {
            let _ = self.note(&plan::journal_compare(&system, self.table));
        }
        let prior_release = fs::read_to_string(self.release_file()).ok().is_some_and(|r| r.trim() == release);
        let allow_prior = prior_release && (self.mark().exists() || matches!(goal, Some(Goal::Off(_) | Goal::Undone | Goal::AsShipped)));
        if !(about::fits(&release) || self.older && release.contains(":0.98.30/") || self.allow_untested || allow_prior) {
            return Err(about::refusal(&release));
        }
        if goal.is_some() {
            io(fs::write(self.release_file(), &release))?;
        }
        Ok(View { notes, system, starts: self.starts })
    }

    fn release_file(&self) -> PathBuf {
        self.dir().join("release.txt")
    }

    fn kept_file(&self, slot: Slot) -> PathBuf {
        self.dir().join(format!("check-bytes-{}.txt", slot.letter()))
    }

    fn kept(&self, slot: Slot) -> Res<Kept> {
        let Ok(text) = fs::read_to_string(self.kept_file(slot)) else { return Ok(Kept::new()) };
        text.lines()
            .map(|l| {
                let (b, v) = l.split_once(' ')?;
                Some((b.parse().ok()?, hex::from(v)?.try_into().ok()?))
            })
            .collect::<Option<Kept>>()
            .ok_or(format!("{} is damaged", self.kept_file(slot).display()))
    }

    fn keep(&self, slot: Slot, k: &Kept) -> Res<()> {
        let text: String = k.iter().map(|(b, v)| format!("{b} {}\n", hex::to(v))).collect();
        let file = self.kept_file(slot);
        io(files::replace(&file, &text))
    }

    /// Name, group, description, state.
    pub fn states(&self, v: &View) -> Res<Vec<(String, String, String, State)>> {
        let bad = plan::strangers(&v.system, self.table);
        if bad.len() > 1 {
            return Err(format!(
                "{}; those blocks are neither the shipped nor the patched ones. Another release or another tool's change; nothing will be written. {}",
                plan::compare(&v.system, self.table),
                about::FINAL
            ));
        }
        let kept = self.kept(v.system.slot)?;
        self.table.0.iter().map(|p| Ok((p.name.clone(), p.group.clone(), p.what.clone(), plan::state(&v.system, p, &kept)?))).collect()
    }

    fn plan(&self, v: &View, goal: &Goal) -> Res<Plan> {
        let mut kept = self.kept(v.system.slot)?;
        let (groups, on) = match goal {
            Goal::On(g) => (g.clone(), true),
            Goal::Off(g) => (g.clone(), false),
            Goal::Undone | Goal::AsShipped => (ALL.to_vec(), false),
        };
        let states = self.states(v)?;
        let mut steps: Vec<(&str, bool)> = groups.into_iter().map(|g| (g, on)).collect();
        // The headset starts after this. So whatever is half done is finished with it. What nobody
        // asked for now, root and the pairing help, by taking it back.
        let wanted = steps.len();
        for (optional, order) in [(true, &["pairing", "root", "old", "export"][..]), (false, &["base", "setup", "native"])] {
            for &g in order {
                if !steps.iter().any(|s| s.0 == g) && states.iter().any(|s| s.1 == g && s.3 == State::Half) {
                    steps.push((g, !optional));
                }
            }
        }
        let more = steps.len() > wanted;
        let mut writes = vec![];
        for (g, on) in &steps {
            writes.extend(plan::group(&v.system, &plan::patches(self.table, &[g]), *on, &mut kept)?);
        }
        // Is anything changed when all of this is done?
        let stays = states.iter().any(|s| match steps.iter().find(|x| x.0 == s.1) {
            Some((_, on)) => *on,
            None => s.3 != State::Stock,
        });
        let mode = match (v.notes.mode, goal) {
            (0, _) => return Err("the headset noted a storage error at its last start. This program changes nothing then. Start it once normally and check it again. If this message stays, do not go on; save a report and ask for help".into()),
            // Without this byte a headset with changes restarts for ever. So it is also set when
            // only this is missing, whatever the goal: such a headset does that right now.
            (2, _) if stays => Some(1),
            // Nothing of ours is there. If it restarts for ever all the same, somebody else's change is.
            (2, Goal::Undone) => Some(1),
            (1, Goal::AsShipped) => Some(2),
            _ => None,
        };
        self.keep(v.system.slot, &kept)?;
        Ok(Plan { system: v.system.clone(), notes: v.notes.clone(), mode, writes, more })
    }

    /// Brings the headset to the goal. Looks again after any surprise.
    /// `Ok(true)`: it starts by itself now. `Ok(false)`: nothing was left to do; it still waits in
    /// recovery mode.
    pub fn bring(&mut self, goal: &Goal) -> Res<bool> {
        let r = self.rounds(goal);
        self.advise(r)
    }

    fn rounds(&mut self, goal: &Goal) -> Res<bool> {
        let (mut agreed, mut why) = (String::new(), String::new());
        for _ in 0..4 {
            // The change goes over the same connection. So nothing can start in between, and the way in
            // is taken only once.
            let view = self.read(End::Wait, Some(goal))?;
            let plan = self.plan(&view, goal)?;
            if plan.is_empty() {
                if self.unfinished() {
                    return Err("nothing is left to change, but the headset is not as it should be".into());
                }
                return Ok(false);
            }
            let job = plan.job()?;
            let text = plan.text();
            // After a surprise the same plan needs no second yes.
            if text != agreed {
                if !self.ui.agree(&plan) {
                    self.note("declined")?;
                    return Err(STOPPED.into());
                }
                self.note(&format!("agreed\n{text}"))?;
                agreed = text;
            }
            let Some(data) = self.send(&job, "change", Some(view.starts))? else {
                why = "the headset was started since the read".into();
                self.ui.step(Step::Note("The headset was started since the read. Reading again.".into()));
                continue;
            };
            let lines = capture::lines(&data);
            let done = finished(&data, &job);
            let proof = capture::blocks(&data, &job.reads).is_ok_and(|b| job.changes.iter().all(|c| b[&c.block] == c.after));
            if done && proof {
                self.finish()?;
                return Ok(true);
            }
            // Without a last word it may still be writing. That takes a moment.
            if !usb::complete(&data) {
                (0..20).for_each(|_| self.ui.pause());
            }
            why = if lines.is_empty() { "no answer".into() } else { lines[1.min(lines.len() - 1)..].join(", ") };
            self.ui.step(Step::Note(format!("Not certain that everything was written ({why}). If the headset starts by itself, that is fine; do not start it yourself. Reading again.")));
        }
        Err(format!("four rounds without a certain result ({why})"))
    }
}
