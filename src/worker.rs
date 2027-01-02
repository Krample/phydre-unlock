//! Does the work beside the window, one task at a time, and keeps what the window shows.
use crate::{
    about::{self, About},
    backup::{self, images::Extra, restore::What, Saved, Talk, Watch},
    driver,
    engine::{Engine, Goal, Step, Ui, STOPPED},
    files,
    lumin::{self, Lumin},
    plan::{Plan, State},
    table::Table,
    turn::{self, Turn, Who},
    usb::{Headset, Mode, Seen},
    words, Res,
};
use std::{
    collections::VecDeque,
    path::PathBuf,
    sync::{atomic::{AtomicBool, Ordering}, mpsc::{self, Receiver, RecvTimeoutError, Sender}, Arc, Mutex, MutexGuard},
    thread::JoinHandle,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    Unlock { setup: bool, root: bool },
    /// `true`: also forbid changes again. Only for a headset that nothing else has changed.
    Undo(bool),
    Status,
    /// What is needed for another release, as a file in this folder.
    Collect(PathBuf),
    PairingHelp(bool),
    AllowUsb,
    /// Pair, open the root shell (if `true`), list the apps.
    Finish(bool),
    Apps,
    Install { path: PathBuf, serial: String },
    FirstApp(String),
    Start { app: String, serial: String },
    Stop { app: String, serial: String },
    Uninstall { app: String, serial: String },
    /// The installed app as a file, into this folder.
    SaveApp { app: String, serial: String, to: PathBuf },
    /// Every added app, and a list of what has no copy.
    SaveApps { serial: String, to: PathBuf },
    Root { command: String, serial: String },
    /// Into a new folder below this one.
    Backup { serial: String, to: PathBuf, extra: Extra },
    Restore { from: Box<Saved>, what: What, keep: PathBuf },
    Restart(String),
    /// A backup on this computer.
    Delete(Box<Saved>),
}

pub fn unlock_goal(setup: bool, root: bool) -> Goal {
    let mut g = vec!["base"];
    if setup {
        g.push("setup");
    }
    g.push("native");
    if root {
        g.extend(["export", "root"]);
    }
    Goal::On(g)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Open {
    pub serial: String,
    /// It is the one on the cable, or the one we worked on last.
    pub sure: bool,
}

#[derive(Clone, Default)]
pub struct Shown {
    pub seen: Vec<Seen>,
    pub usb_trouble: Option<String>,
    /// Which headset is on the cable. During a task it stays, also while the headset is dark.
    pub about: Option<About>,
    /// A change may be half done: nobody may start this headset.
    pub unfinished: Option<Open>,
    pub busy: Option<Task>,
    pub started: Option<std::time::Instant>,
    pub step: Option<Step>,
    /// How many tries in a row did not get in.
    pub missed: usize,
    /// The question: in short, and every block.
    pub plan: Option<(String, String)>,
    /// The answer to it was yes, in the task that runs or ran last.
    pub agreed: bool,
    pub log: Vec<LogEntry>,
    /// How the last task ended.
    pub done: Option<(Task, Result<String, String>)>,
    /// Actual folder created by the last successful backup, for "Open backup folder".
    pub last_backup: Option<PathBuf>,
    /// True when the last Task::Restore actually wrote files and needs a headset restart.
    pub restore_wrote: bool,
    pub apps: Vec<String>,
    /// Which headset serial `apps` came from, so reconnects after an agent turn don't clear them.
    pub apps_serial: Option<String>,
    /// 0 to 1.
    pub sending: Option<f32>,
    /// What a backup or restore does right now.
    pub now: Option<words::Now>,
    /// Who else has the headset, and what AI agents did.
    pub agents: turn::Look,
    /// The headset comes and goes on the cable while nothing is done with it.
    pub shaky: bool,
}

/// So often within this time is not a restart or a cable that somebody moves.
const DROPS: (usize, Duration) = (4, Duration::from_secs(120));

/// Whether the cable is unsteady. Forgets what is long ago.
fn shaky(drops: &mut VecDeque<Instant>, now: Instant) -> bool {
    drops.retain(|d| now.saturating_duration_since(*d) < DROPS.1);
    drops.len() >= DROPS.0
}

/// Keep the original message separately. Status labels and duplicate checks
/// should never depend on the time at which the UI happened to repaint.
#[derive(Clone, Debug)]
pub struct LogEntry {
    pub at: u64,
    pub text: String,
}

impl Shown {
    fn record(&mut self, text: String) {
        self.log.push(LogEntry { at: backup::seconds(), text });
    }

    pub fn log_lines(&self) -> Vec<String> {
        self.log.iter().map(|e| {
            format!("[{}] {}", backup::moment(e.at), e.text.trim())
        }).collect()
    }
}

impl Task {
    // Never format a whole Task here. It can contain commands or local paths.
    fn activity(&self) -> &'static str {
        match self {
            Self::Unlock { .. } => "Headset setup",
            Self::Undo(_) => "System restore",
            Self::Status => "System check",
            Self::Collect(_) => "Collecting files",
            Self::PairingHelp(_) => "Temporary auto-pair mode",
            Self::AllowUsb => "USB permissions",
            Self::Finish(_) => "Headset connection",
            Self::Apps => "App list",
            Self::Install { .. } | Self::FirstApp(_) => "App installation",
            Self::Start { .. } => "App launch",
            Self::Stop { .. } => "App stop",
            Self::Uninstall { .. } => "App removal",
            Self::SaveApp { .. } => "App copy",
            Self::SaveApps { .. } => "Copies of all apps",
            Self::Root { .. } => "Developer command",
            Self::Backup { extra: Extra::All, .. } => "Data, calibration and partition backup",
            Self::Backup { extra: Extra::Startup, .. } => "Data, calibration and kernel backup",
            Self::Backup { .. } => "Data and calibration backup",
            Self::Restore { .. } => "File restore",
            Self::Restart(_) => "Headset restart",
            Self::Delete(_) => "Backup deletion",
        }
    }
}

pub struct Worker {
    shown: Arc<Mutex<Shown>>,
    tasks: Option<Sender<Task>>,
    answers: Sender<bool>,
    stop: Arc<AtomicBool>,
    from_here: Arc<AtomicBool>,
    allow_untested: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

type Repaint = Arc<dyn Fn() + Send + Sync>;

fn lock(m: &Mutex<Shown>) -> MutexGuard<'_, Shown> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Worker {
    pub fn new(headset: Box<dyn Headset + Send>, lumin: Box<dyn Lumin>, table: Table, home: PathBuf, repaint: Repaint) -> Worker {
        let (tasks, todo) = mpsc::channel();
        let (answers, answer) = mpsc::channel();
        let (shown, stop, from_here, allow_untested) = (
            Arc::new(Mutex::new(Shown::default())),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
            Arc::new(AtomicBool::new(false)),
        );
        let mut w = Work {
            headset,
            lumin,
            table,
            home: home.clone(),
            face: Face { shown: shown.clone(), answer, stop: stop.clone(), from_here: from_here.clone(), goal: Goal::AsShipped, home, last: None, repaint },
            allow_untested: allow_untested.clone(),
            looks: 0,
            drops: VecDeque::new(),
        };
        let thread = std::thread::spawn(move || w.run(todo));
        Worker { shown, tasks: Some(tasks), answers, stop, from_here, allow_untested, thread: Some(thread) }
    }

    pub fn set_allow_untested(&self, allow: bool) {
        self.allow_untested.store(allow, Ordering::Relaxed);
    }

    pub fn shown(&self) -> Shown {
        lock(&self.shown).clone()
    }

    pub fn start(&self, t: Task) {
        let mut s = lock(&self.shown);
        // One at a time; the buttons are off meanwhile anyway.
        if s.busy.is_none() {
            s.started = Some(std::time::Instant::now());
            s.record(format!("{} started", t.activity()));
            (s.busy, s.done, s.last_backup, s.restore_wrote, s.step, s.now, s.agreed, s.missed) = (Some(t.clone()), None, None, false, None, None, false, 0);
            self.stop.store(false, Ordering::Relaxed);
            self.from_here.store(false, Ordering::Relaxed);
            let _ = self.tasks.as_ref().unwrap().send(t);
        }
    }

    pub fn answer(&self, yes: bool) {
        lock(&self.shown).plan = None;
        let _ = self.answers.send(yes);
    }

    pub fn agree(&self) {
        {
            let mut s = lock(&self.shown);
            s.record("Changes approved".into());
            s.agreed = true;
        }
        self.answer(true);
    }

    /// Takes effect at the next moment where nothing runs on the headset.
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    /// Send the running headset into recovery mode, instead of waiting for the buttons.
    pub fn from_here(&self) {
        lock(&self.shown).record("Recovery mode without the buttons approved".into());
        self.from_here.store(true, Ordering::Relaxed);
    }

    /// The result was read.
    pub fn clear(&self) {
        let mut s = lock(&self.shown);
        (s.done, s.last_backup, s.restore_wrote, s.step) = (None, None, false, None);
    }
}

/// Closing the window must not break off a session. So it waits for the work to stop.
impl Drop for Worker {
    fn drop(&mut self) {
        self.stop();
        self.answer(false);
        self.tasks = None;
        let _ = self.thread.take().map(JoinHandle::join);
    }
}

struct Face {
    shown: Arc<Mutex<Shown>>,
    answer: Receiver<bool>,
    stop: Arc<AtomicBool>,
    from_here: Arc<AtomicBool>,
    goal: Goal,
    home: PathBuf,
    /// The headset that was here last. While it restarts it has no number.
    last: Option<String>,
    repaint: Repaint,
}

impl Face {
    fn change(&self, f: impl FnOnce(&mut Shown)) {
        f(&mut lock(&self.shown));
        (self.repaint)();
    }
    fn say(&self, t: String) {
        self.change(|s| s.record(t));
    }
    /// Shows a plan and waits for the answer.
    fn ask(&self, plan: (String, String)) -> bool {
        // Answers from before the question do not count.
        while self.answer.try_recv().is_ok() {}
        if self.stop.load(Ordering::Relaxed) {
            return false;
        }
        self.change(|s| (s.step, s.now, s.plan) = (None, None, Some(plan)));
        let yes = self.answer.recv().unwrap_or(false);
        self.change(|s| s.plan = None);
        yes
    }
}

impl Watch for Face {
    fn now(&mut self, n: words::Now) {
        self.change(|s| {
            // The log gets each part of the work once, not every percent.
            if s.now.as_ref().is_none_or(|old| old.title != n.title) {
                s.record(n.title.clone());
            }
            s.now = Some(n);
        });
    }
    fn say(&mut self, text: String) {
        Face::say(self, text);
    }
    fn agree(&mut self, short: &str, long: &str) -> bool {
        self.ask((short.into(), long.into()))
    }
    fn stopped(&mut self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

impl Ui for Face {
    fn from_here(&mut self, _: &str) -> bool {
        self.from_here.swap(false, Ordering::Relaxed)
    }
    fn unfinished(&mut self, serial: Option<&str>, sure: bool) {
        self.change(|s| s.unfinished = serial.map(|x| Open { serial: x.into(), sure }));
    }
    fn headset(&mut self, serial: &str, read: Option<(&str, &str)>) {
        self.last = Some(serial.into());
        let old = lock(&self.shown).about.take().filter(|a| a.serial == serial);
        let mut a = old.unwrap_or_else(|| About::load(&self.home, serial, ""));
        if let Some((release, name)) = read {
            a.release = Some(release.into());
            if !name.is_empty() {
                a.name = name.into();
            }
            a.save(&self.home);
        }
        self.change(|s| s.about = Some(a));
    }
    fn step(&mut self, step: Step) {
        self.change(|s| {
            // The reason is for whoever helps. The page only says what to do now.
            if let Step::Missed(n, why) = &step {
                s.record(format!("Attempt {n} missed: {why}"));
            }
            if let Some(text) = words::step(&step).filter(|t| s.log.last().is_none_or(|entry| entry.text != *t)) {
                s.record(text);
            }
            match step {
                Step::Missed(n, _) => s.missed = n,
                Step::Session(crate::usb::Progress::Running(_), _) => s.missed = 0,
                _ => {}
            }
            s.step = Some(step);
        });
    }
    fn agree(&mut self, p: &Plan) -> bool {
        self.ask((words::plan(p, &self.goal), p.text()))
    }
    fn stopped(&mut self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

struct Work {
    headset: Box<dyn Headset + Send>,
    lumin: Box<dyn Lumin>,
    table: Table,
    home: PathBuf,
    face: Face,
    allow_untested: Arc<AtomicBool>,
    /// How often in a row the cable looked the same.
    looks: u32,
    /// When a running headset was gone from the cable all at once.
    drops: VecDeque<Instant>,
}

impl Work {
    fn run(&mut self, todo: Receiver<Task>) {
        loop {
            match todo.recv_timeout(Duration::from_millis(700)) {
                Ok(t) => {
                    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| self.alone(&t)));
                    let r = r.unwrap_or_else(|_| Err("an error in this program. Please report it with the log".into()));
                    let open = self.open();
                    self.face.change(|s| {
                        s.unfinished = open;
                        let result = match &r {
                            Ok(_) => "finished".to_owned(),
                            Err(_) if matches!(t, Task::Root { .. }) => "failed".to_owned(),
                            Err(e) => format!("stopped: {e}"),
                        };
                        let elapsed = s.started.take().map_or(0.0, |start| start.elapsed().as_secs_f32());
                        s.record(format!("{} ({elapsed:.1}s) {result}", t.activity()));
                        (s.busy, s.plan, s.sending, s.now, s.done) = (None, None, None, None, Some((t, r)));
                    });
                }
                Err(RecvTimeoutError::Timeout) => {
                    let open = self.open();
                    if lock(&self.face.shown).unfinished != open {
                        self.face.change(|s| s.unfinished = open);
                    }
                    if self.taken() {
                        continue;
                    }
                    let (seen, trouble) = match self.headset.seen() {
                        Ok(s) => (s, None),
                        Err(e) => (vec![], Some(e)),
                    };
                    let old = lock(&self.face.shown).seen != seen;
                    if seen.is_empty() && lock(&self.face.shown).seen.iter().any(|s| s.mode == Mode::Lumin) {
                        self.drops.push_back(Instant::now());
                    }
                    let shaky = shaky(&mut self.drops, Instant::now());
                    if lock(&self.face.shown).shaky != shaky {
                        self.face.change(|s| {
                            s.shaky = shaky;
                            if shaky {
                                s.record(words::SHAKY.into());
                            }
                        });
                    }
                    self.looks = if old { 0 } else { self.looks.saturating_add(1) };
                    if old {
                        let about = match &seen[..] {
                            [one] if about::usable(&one.serial) => Some(About::load(&self.home, &one.serial, &one.name)),
                            _ => None,
                        };
                        let new_serial = about.as_ref().map(|a| a.serial.clone());
                        let prev_apps_serial = lock(&self.face.shown).apps_serial.clone();
                        let clear_apps = seen.len() != 1
                            || seen[0].mode != Mode::Lumin
                            || seen[0].trouble.is_some()
                            || (new_serial.is_some() && prev_apps_serial.is_some() && prev_apps_serial != new_serial);
                        if let Some(a) = &about {
                            self.face.last = Some(a.serial.clone());
                        }
                        self.face.change(|s| {
                            s.record(match &seen[..] {
                                [] => "USB disconnected".into(),
                                [device] => format!("USB connected ({:?})", device.mode),
                                devices => format!("{} USB headsets detected", devices.len()),
                            });
                            if clear_apps {
                                s.apps.clear();
                                s.apps_serial = None;
                            }
                            (s.seen, s.about) = (seen, about);
                        });
                    }
                    // One that came and went during a job left its name here, but no change of the cable.
                    let gone = { let s = lock(&self.face.shown); s.seen.is_empty() && (s.about.is_some() || !s.apps.is_empty()) };
                    if gone {
                        self.face.change(|s| {
                            s.about = None;
                            s.apps.clear();
                            s.apps_serial = None;
                        });
                    }
                    lock(&self.face.shown).usb_trouble = trouble;
                    // Only a headset that answered this computer before is asked without a click,
                    // a few seconds after it came, and once more if it was not ready.
                    // The root shell starts some minutes after the headset.
                    let due = |a: &About| matches!(self.looks, 4 | 30) && a.battery.is_none() || matches!(self.looks, 4 | 30 | 90 | 260 | 520) && a.root != Some(true);
                    if self.running().is_some_and(|a| a.trusts && due(&a)) {
                        match turn::take(&self.home, &Who::Window, "looking how the headset is", Duration::ZERO, &mut |_| true) {
                            Ok(_turn) => self.ask(false),
                            // Somebody was faster. Then this look does not count.
                            Err(_) => self.looks -= 1,
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    fn engine<R>(&mut self, goal: &Goal, f: impl FnOnce(&mut Engine) -> Res<R>) -> Res<R> {
        self.face.goal = goal.clone();
        let mut engine = Engine::new(&mut *self.headset, &mut self.face, &self.table, self.home.clone());
        engine.allow_untested = self.allow_untested.load(Ordering::Relaxed);
        f(&mut engine)
    }

    fn open(&self) -> Option<Open> {
        match &self.face.last {
            Some(s) => self.home.join(s).join(files::UNFINISHED).exists().then(|| Open { serial: s.clone(), sure: true }),
            None => files::unfinished(&self.home).map(|serial| Open { serial, sure: false }),
        }
    }

    /// Still this one? People swap headsets while a program waits.
    fn still(&mut self, a: &About) -> bool {
        matches!(self.headset.seen().as_deref(), Ok([one]) if one.mode == Mode::Lumin && one.serial == a.serial)
    }

    /// The headset on the cable, if its Lumin runs and this computer may use it.
    fn running(&self) -> Option<About> {
        let s = lock(&self.face.shown);
        matches!(&s.seen[..], [one] if one.mode == Mode::Lumin && one.trouble.is_none()).then(|| s.about.clone())?
    }

    /// Asks for what USB does not tell. Nothing depends on the answers.
    fn ask(&mut self, root: bool) {
        let Some(mut a) = self.running() else { return };
        if !self.still(&a) {
            return;
        }
        let Ok(release) = self.lumin.release() else { return };
        if about::version(&release).is_some() {
            a.release = Some(release);
        }
        a.trusts = true;
        a.battery = self.lumin.battery().ok().and_then(|t| about::percent(&t));
        a.root = Some(root || a.root == Some(true) || self.lumin.has_root());
        if !self.still(&a) {
            return;
        }
        a.save(&self.home);
        self.face.change(|s| s.about = Some(a));
    }

    /// A running headset that trusts us tells its release. That saves the way in, with all its
    /// misses, to somebody whose headset does not fit. If it says nothing, the setup reads it later.
    fn fits(&mut self) -> Res<()> {
        let (Some(mut a), Ok(release)) = (self.running(), self.lumin.release()) else { return Ok(()) };
        if about::version(&release).is_none() || !self.still(&a) {
            return Ok(());
        }
        self.face.say(format!("The headset says that it runs {release}."));
        a.release = Some(release.clone());
        a.save(&self.home);
        self.face.change(|s| s.about = Some(a));
        // What is half done has to be finished, whatever the release.
        if about::fits(&release) || self.allow_untested.load(Ordering::Relaxed) || self.open().is_some() {
            return Ok(());
        }
        Err(about::refusal(&release))
    }

    fn list(&mut self) -> Res<()> {
        let apps = lumin::names(&self.lumin.packages()?);
        let serial = self.lumin.serial().ok().filter(|s| about::usable(s));
        self.face.change(|s| {
            s.apps = apps;
            s.apps_serial = serial;
        });
        Ok(())
    }

    fn check_serial(&mut self, expected: &str) -> Res<()> {
        if !about::usable(expected) {
            return Err("cannot identify the connected headset. Check the cable and try again".into());
        }
        let serial = self.lumin.serial()?;
        if serial != expected || !about::usable(&serial) {
            return Err("the headset changed. Check the connected headset before trying again".into());
        }
        Ok(())
    }

    fn install(&mut self, data: Vec<u8>, serial: &str) -> Res<String> {
        self.check_serial(serial)?;
        let face = &self.face;
        let r = lumin::install(&mut *self.lumin, data, &mut |f| face.change(|s| s.sending = Some(f)));
        // Also after trouble: the app may be there all the same.
        if r.is_err() {
            let _ = self.list();
        }
        let r = r?;
        let suffix = match self.list() {
            Ok(()) => String::new(),
            Err(e) => format!(" (Could not refresh app list: {e}.)"),
        };
        Ok(format!("{} installed. Open it from the headset's app menu, or click Start here.{suffix}", ml1_mpk::manifest::full_name(&r.title, &r.version)))
    }

    /// Backup and restore: the root shell must answer, and the headset stays the same one.
    fn with_root<R>(&mut self, expected: &str, f: impl FnOnce(&mut Talk, &About) -> Res<R>) -> Res<R> {
        let serial = self.lumin.serial()?;
        if serial != expected || !about::usable(&serial) {
            return Err("the headset changed. Go back and check the connected headset before trying again".into());
        }
        let face = &self.face;
        lumin::finish(&mut *self.lumin, true, &mut |t| face.say(t.into()), &|| face.stop.load(Ordering::Relaxed))?;
        let here = self.running().filter(|a| a.serial == serial);
        let shown = here.is_some();
        let about = About { trusts: true, root: Some(true), ..here.unwrap_or_else(|| About::load(&self.home, &serial, "")) };
        // So that a report knows which number to leave out.
        about.save(&self.home);
        // The root shell just answered. The first page must not offer the setup for it.
        if shown {
            self.face.change(|s| s.about = Some(about.clone()));
        }
        f(&mut Talk::new(&mut *self.lumin, &mut self.face, serial), &about)
    }

    /// One task, when nobody else works with the headset any more.
    fn alone(&mut self, t: &Task) -> Res<String> {
        let _turn: Turn;
        if *t != Task::AllowUsb {
            let (face, mut told) = (&self.face, false);
            _turn = turn::take(&self.home, &Who::Window, &t.activity().to_lowercase(), turn::PATIENCE, &mut |why| {
                if !std::mem::replace(&mut told, true) {
                    face.say(format!("Waiting: {why}"));
                }
                !face.stop.load(Ordering::Relaxed)
            })?;
            self.face.change(|s| s.agents.now = None);
        }
        self.one(t)
    }

    /// Whether somebody else has the headset. Then nothing here may touch it, not even with a look
    /// at the cable: on Windows that opens the device, and the way in counts what it is asked.
    fn taken(&self) -> bool {
        let new = turn::look(&self.home);
        let taken = new.now.is_some();
        if lock(&self.face.shown).agents != new {
            self.face.change(|s| s.agents = new);
        }
        taken
    }

    fn one(&mut self, t: &Task) -> Res<String> {
        match t {
            Task::Unlock { setup, root } => {
                // Later it may ask for a person's yes, or never ask at all. Nothing depends on it here.
                if *setup && self.running().is_some() {
                    self.face.say("Introducing this computer to the headset while its first setup is open.".into());
                    let r = self.lumin.offer();
                    self.face.say(if r.is_ok() { "The headset trusts this computer." } else { "Not trusted yet. That comes after the setup." }.into());
                    if r.is_ok() {
                        self.fits()?;
                    }
                }
                let g = unlock_goal(*setup, *root);
                self.engine(&g, |e| e.bring(&g)).map(|new| if new { words::UNLOCKED } else { words::ALREADY }.into())
            }
            Task::Undo(all) => {
                let g = if *all { Goal::AsShipped } else { Goal::Undone };
                self.engine(&g, |e| e.bring(&g)).map(|new| if new { words::UNDONE } else { words::ALREADY }.into())
            }
            Task::PairingHelp(on) => {
                let g = if *on { Goal::On(vec!["pairing"]) } else { Goal::Off(vec!["pairing"]) };
                self.engine(&g, |e| e.bring(&g)).map(|new| {
                    if !new { words::ALREADY } else if *on { "The headset is restarting and will temporarily trust any computer. Connect it, then turn auto-pair mode back off. No apps can be installed while it is on." } else { "Temporary auto-pair mode is turned off. The headset is restarting automatically and this computer stays trusted." }.into()
                })
            }
            Task::Status => self.engine(&Goal::AsShipped, |e| {
                let v = e.look()?;
                Ok(format!("{}\n{}.", status(e, &v)?, e.advice().unwrap_or_default()))
            }),
            Task::Collect(to) => {
                let table = self.table.clone();
                self.engine(&Goal::AsShipped, |e| {
                    let c = e.collect(&[])?;
                    let saved = crate::collect::save(&c, &table, to)?;
                    Ok(format!("{saved}\n\n{}.", e.advice().unwrap_or_default()))
                })
            }
            Task::AllowUsb => driver::allow().map(|_| "USB access is now enabled. If the headset still isn't detected, unplug and reconnect the cable.".into()),
            Task::Finish(root) => {
                let face = &self.face;
                lumin::finish(&mut *self.lumin, *root, &mut |t| face.say(t.into()), &|| face.stop.load(Ordering::Relaxed))?;
                self.list()?;
                self.ask(*root);
                Ok(if *root { "The headset trusts this computer and root access is ready." } else { "The headset trusts this computer." }.into())
            }
            Task::Apps => {
                let r = self.lumin.pair();
                let stopped = |w: &Work| w.face.stop.load(Ordering::Relaxed);
                if stopped(self) {
                    return Err(STOPPED.into());
                }
                r?;
                self.list()?;
                if !stopped(self) {
                    self.ask(false);
                }
                Ok(String::new())
            }
            Task::Install { path, serial } => {
                let data = lumin::read(path)?;
                self.install(data, serial)
            }
            Task::FirstApp(serial) => self.install(lumin::first_app()?, serial),
            Task::Start { app, serial } => {
                self.check_serial(serial)?;
                lumin::start(&mut *self.lumin, app).map(|_| format!("{app} started. Put the headset on to view it."))
            }
            Task::Stop { app, serial } => {
                self.check_serial(serial)?;
                self.lumin.stop(app).map(|_| format!("{app} stopped."))
            }
            Task::Uninstall { app, serial } => {
                self.check_serial(serial)?;
                self.lumin.uninstall(app)?;
                let suffix = match self.list() {
                    Ok(()) => String::new(),
                    Err(e) => format!(" (Could not refresh app list: {e}.)"),
                };
                Ok(format!("{app} removed.{suffix}"))
            }
            Task::SaveApp { app, serial, to } => self.with_root(serial, |t, _| backup::app::save(t, app, to)).map(|(_, text)| text),
            Task::SaveApps { serial, to } => {
                let run = self.with_root(serial, |t, _| backup::apps::save_all(t, to))?;
                let text = run.text(to);
                // Green only if nothing is missing: people remove an app once they have saved it.
                if run.complete() { Ok(text) } else { Err(text) }
            }
            Task::Root { command, serial } => {
                self.check_serial(serial)?;
                self.lumin.root(command, 90)
            }
            Task::Backup { serial, to, extra } => {
                let (saved, text) = self.with_root(serial, |t, a| backup::take::take(t, to, a, *extra))?;
                self.face.change(|s| s.last_backup = Some(saved.dir));
                Ok(text)
            }
            Task::Restore { from, what, keep } => {
                let home = self.home.clone();
                let (wrote, text) = self.with_root(&from.serial, |t, a| backup::restore::run(t, from, *what, a, &home, keep))?;
                self.face.change(|s| s.restore_wrote = wrote);
                Ok(text)
            }
            Task::Delete(b) => b.delete(&self.home),
            Task::Restart(serial) => {
                self.check_serial(serial)?;
                self.lumin.restart().map(|_| "The headset is restarting. This takes 1 to 2 minutes.".into())
            }
        }
    }
}

pub fn status(e: &Engine, v: &crate::engine::View) -> Res<String> {
    let all = e.states(v)?;
    let mut out = format!(
        "release   {}\nsystem    {}\nchanges   {}\n",
        v.system.release().unwrap_or_default(),
        v.system.slot.letter().to_uppercase(),
        ["stopped after a storage error", "allowed (logged only)", "forbidden, as shipped"].get(v.notes.mode as usize).unwrap_or(&"?")
    );
    for (name, _, what, state) in all {
        let state = match state {
            State::Stock => "as shipped",
            State::Patched => "changed",
            State::Half => "HALF",
        };
        out += &format!("{name:<9} {state:<11} {what}\n");
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The times when a user's headset was gone, in seconds (2026-12-31), against an ordinary start.
    #[test]
    fn an_unsteady_cable_is_told_from_a_restart() {
        let start = Instant::now();
        let ever = |times: &[u64]| {
            let mut drops = VecDeque::new();
            times.iter().map(|t| {
                let now = start + Duration::from_secs(*t);
                drops.push_back(now);
                shaky(&mut drops, now)
            }).collect::<Vec<_>>()
        };
        assert_eq!(ever(&[0, 15, 43, 74, 85]), [false, false, false, true, true]);
        assert_eq!(ever(&[0, 4, 17]), [false; 3], "a start, with its own short gaps");
        assert_eq!(ever(&[0, 100, 200, 300, 400]), [false; 5]);
        let mut drops = [0, 1, 2, 3].map(|t| start + Duration::from_secs(t)).into();
        assert!(shaky(&mut drops, start + Duration::from_secs(4)) && !shaky(&mut drops, start + Duration::from_secs(121)));
    }
}
