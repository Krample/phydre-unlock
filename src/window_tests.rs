//! Clicks through the window with an imitation headset. ML1_PICTURES=<folder> also saves
//! what it looks like. ML1_WINDOW=small does it in the smallest window.
use super::{clip::tests::Paper, *};
use crate::{job::End, tests::{invented, Fake, Trouble as Fault}, usb::{Outcome, Progress, Seen}, Res};
use egui_kittest::{kittest::{NodeT, Queryable}, Harness};
use std::{sync::{Arc, Mutex}, thread::sleep, time::Duration};

struct Cabled {
    fake: Fake,
    seen: Vec<Seen>,
    /// Stay in this part of a session, for a picture.
    hold: bool,
    /// Lumin never asks whether to trust this computer.
    silent: bool,
    /// Questions about its release.
    asked: usize,
    /// Somebody plugs in another one during the pairing.
    swap: bool,
    /// Its files, for backup and restore.
    files: crate::backup::tests::Fake,
    no_root: bool,
    /// The pairing help is on.
    helped: bool,
    /// How often it was asked for trust before the unlock.
    offered: u32,
    /// It falls asleep in the middle of a backup.
    sleeps: bool,
    /// Stay in the middle of a large partition.
    freeze: bool,
    /// Optional custom OS release string for testing unsupported versions.
    release_override: Option<String>,
    /// Serial numbers of headsets that actually received `restart()`.
    restarts: Vec<String>,
    /// Its kernel refuses every app that is started.
    refused: bool,
}

#[derive(Clone)]
struct Headset2(Arc<Mutex<Cabled>>);

impl Headset for Headset2 {
    fn seen(&mut self) -> Res<Vec<Seen>> {
        Ok(self.0.lock().unwrap().seen.clone())
    }
    fn session(&mut self, program: &[u8], again: bool, progress: &mut dyn FnMut(Progress)) -> Res<Outcome> {
        // A program that waits gets the next job at once.
        let waits = again && self.0.lock().unwrap().fake.end == Some(End::Wait);
        progress(if waits { Progress::Running(0) } else { Progress::Opening(0.42) });
        while self.0.lock().unwrap().hold {
            sleep(Duration::from_millis(20));
        }
        let mut c = self.0.lock().unwrap();
        let r = c.fake.session(program, again, progress);
        // The headset does what the job told it.
        match c.fake.end {
            Some(End::Recovery | End::Wait) if c.fake.waits > 0 => c.seen = one(Mode::Recovery, None),
            Some(End::Lumin) => c.seen = vec![],
            _ => {}
        }
        r
    }
    fn back(&mut self) -> Res<bool> {
        self.0.lock().unwrap().fake.back()
    }
    fn leave_lumin(&mut self) {
        self.0.lock().unwrap().fake.leave_lumin()
    }
}

struct Home(Vec<String>, Headset2);
/// As the real headset said it.
const IN_SETUP: &str = "Permission denied. Must complete first-time device setup.";
const NO_ROOT: &str = "no answer from the root channel";
impl Home {
    fn hold(&self) {
        while self.1.0.lock().unwrap().hold {
            sleep(Duration::from_millis(20));
        }
    }
}
impl Lumin for Home {
    fn pair(&mut self) -> Res<()> {
        let mut c = self.1.0.lock().unwrap();
        if c.silent {
            return Err(crate::mldb::NO_TRUST.into());
        }
        if c.swap {
            c.seen[0].serial = "G0000M000001".into();
        }
        Ok(())
    }
    fn offer(&mut self) -> Res<()> {
        let mut c = self.1.0.lock().unwrap();
        c.offered += 1;
        if c.silent { Err(crate::mldb::NO_TRUST.into()) } else { Ok(()) }
    }
    fn packages(&mut self) -> Res<String> {
        if self.1.0.lock().unwrap().helped {
            return Err(IN_SETUP.into());
        }
        Ok(self.0.join("  Debug false\n"))
    }
    fn battery(&mut self) -> Res<String> {
        Ok("\tcharge: 80%\n".into())
    }
    fn release(&mut self) -> Res<String> {
        let mut c = self.1.0.lock().unwrap();
        c.asked += 1;
        Ok(c.release_override.clone().unwrap_or_else(|| "ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys".into()))
    }
    fn log(&mut self) -> Res<String> {
        Ok(String::new())
    }
    fn running(&mut self) -> Res<String> {
        let c = self.1.0.lock().unwrap();
        Ok(format!("PID UID State Package Component\n{}", if c.refused { "" } else { "4356 116002 Running com.local.desktimer .main\n" }))
    }
    fn launch(&mut self, _: &str) -> Res<String> {
        Ok("Success".into())
    }
    fn stop(&mut self, _: &str) -> Res<String> {
        Ok(String::new())
    }
    fn uninstall(&mut self, a: &str) -> Res<String> {
        self.0.retain(|x| x != a);
        Ok(String::new())
    }
    fn install(&mut self, d: &[u8], update: bool, sent: &mut dyn FnMut(u64)) -> Res<String> {
        assert!(ml1_mpk::check::check(&d.to_vec(), &[]).unwrap().good());
        if update {
            return Err("Failure: Developer certificate is different than the one installed".into());
        }
        sent(d.len() as u64);
        self.0.push("com.local.desktimer".into());
        Ok("Success".into())
    }
    fn had_root(&mut self) -> bool {
        let b = self.1.0.lock().unwrap();
        !b.no_root && !b.helped
    }
    fn root(&mut self, c: &str, _: u64) -> Res<String> {
        self.hold();
        let mut b = self.1.0.lock().unwrap();
        if b.helped {
            return Err(IN_SETUP.into());
        }
        if b.no_root {
            return Err(NO_ROOT.into());
        }
        if c.contains("echo READY") && std::mem::take(&mut b.sleeps) {
            b.seen = vec![];
        }
        b.files.root(c)
    }
    fn serial(&mut self) -> Res<String> {
        match &self.1.0.lock().unwrap().seen[..] {
            [one] if one.mode == Mode::Lumin => Ok(one.serial.clone()),
            _ => Err("no headset is running on the cable".into()),
        }
    }
    fn pull(&mut self, name: &str) -> Res<Vec<u8>> {
        while name == "bk/APP.1" && self.1.0.lock().unwrap().freeze {
            sleep(Duration::from_millis(20));
        }
        let mut b = self.1.0.lock().unwrap();
        b.files.pull(name)
    }
    fn push(&mut self, d: &[u8], name: &str) -> Res<()> {
        self.1.0.lock().unwrap().files.push(d, name);
        Ok(())
    }
    fn restart(&mut self) -> Res<()> {
        let mut c = self.1.0.lock().unwrap();
        let serial = match &c.seen[..] {
            [one] => Some(one.serial.clone()),
            _ => None,
        };
        if let Some(serial) = serial {
            c.restarts.push(serial);
        }
        c.seen = vec![];
        Ok(())
    }
}

struct Bench {
    h: Harness<'static, Window>,
    headset: Headset2,
    /// What was copied. Never the real clipboard of this computer.
    paper: Paper,
    pictures: usize,
    name: &'static str,
    /// The last one here, so it goes when the window is closed.
    _home: Folder,
}

impl Drop for Bench {
    fn drop(&mut self) {
        let mut c = self.headset.0.lock().unwrap();
        c.hold = false;
        c.freeze = false;
    }
}

struct Folder(PathBuf);
impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn one(mode: Mode, trouble: Option<Trouble>) -> Vec<Seen> {
    // As on a real one: recovery mode has another name and no number.
    let (name, serial) = match mode {
        Mode::Lumin => ("Magic Leap One Creator Edition", "G0000M000000"),
        Mode::Fastboot => ("", "G0000M000000"),
        Mode::Recovery => ("APX", ""),
    };
    let hidden = trouble == Some(Trouble::Driver);
    vec![Seen { mode, name: if hidden { "" } else { name }.into(), serial: if hidden { "" } else { serial }.into(), trouble }]
}

impl Bench {
    fn new(name: &'static str) -> Bench {
        Bench::with_dt(name, 0.25)
    }

    fn with_dt(name: &'static str, step_dt: f32) -> Bench {
        let (table, disk) = invented();
        let home = std::env::temp_dir().join(format!("ml1-window-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        crate::tests::own_home();
        let fake = Fake::new(disk);
        let headset = Headset2(Arc::new(Mutex::new(Cabled { fake, seen: vec![], hold: false, silent: false, asked: 0, swap: false, files: Default::default(), no_root: false, helped: false, offered: 0, sleeps: false, freeze: false, release_override: None, restarts: vec![], refused: false })));
        let apps = Home(vec!["com.magicleap.dcapairing".into()], headset.clone());
        let ctx = egui::Context::default();
        let paper = Paper::default();
        let w = Window::new(&ctx, Box::new(headset.clone()), Box::new(apps), table, home.clone(), Clip::new(Ok(Box::new(paper.clone()))));
        // ML1_WINDOW=small: the smallest size, with the compact step indicator.
        let small = std::env::var("ML1_WINDOW").is_ok_and(|v| v == "small");
        let size = if small { [600.0, 500.0] } else { [820.0, 680.0] };
        let h = Harness::builder().with_size(size).with_step_dt(step_dt).with_context_setup(slate::install).with_pixels_per_point(1.5)
            .with_wait_for_pending_images(false).build_ui_state(|ui, w: &mut Window| w.show(ui), w);
        Bench { h, headset, paper, pictures: 0, name, _home: Folder(home) }
    }

    fn wait(&mut self, text: &str) {
        self.wait_for(400, text);
    }

    fn wait_for(&mut self, looks: usize, text: &str) {
        for _ in 0..looks {
            self.h.step();
            if self.h.query_by_label_contains(text).is_some() {
                self.h.step();
                return self.picture();
            }
            sleep(Duration::from_millis(20));
        }
        self.cable(|c| c.hold = false);
        panic!("\"{text}\" never came; log: {:?}", self.h.state().worker.shown().log);
    }

    /// The list of apps is there a moment before the work that fetched it is done, and the buttons need that.
    fn idle(&mut self) {
        for _ in 0..400 {
            self.h.step();
            if self.h.state().worker.shown().busy.is_none() {
                return self.h.step();
            }
            sleep(Duration::from_millis(20));
        }
        panic!("never done; log: {:?}", self.h.state().worker.shown().log);
    }

    fn wait_log(&mut self, text: &str) {
        for _ in 0..400 {
            self.h.step();
            if self.h.state().worker.shown().log.iter().any(|l| l.text.contains(text)) {
                return;
            }
            sleep(Duration::from_millis(20));
        }
        panic!("\"{text}\" never came into the log");
    }

    /// Until it stands still for longer than the program takes between two looks at the cable.
    fn settle(&mut self, text: &str) {
        let (mut place, mut still) = (None, 0);
        while still < 50 {
            self.h.step();
            let now = Some(self.h.get_by_label(text).rect());
            still = if now == place { still + 1 } else { 0 };
            place = now;
            sleep(Duration::from_millis(20));
        }
    }

    fn click(&mut self, text: &str) {
        // As a person would, down to the button first.
        let find = |h: &Harness<'static, Window>, scroll: bool| {
            let n = h.query_by_label(text).unwrap_or_else(|| h.get_by_label_contains(text));
            if scroll { n.scroll_to_me() } else { n.click() }
        };
        find(&self.h, true);
        self.h.run_steps(8);
        find(&self.h, false);
        self.h.step();
        self.h.step();
    }

    /// What the window finds out meanwhile can move the box away from under the click.
    fn allow_untested(&mut self) {
        for _ in 0..20 {
            if self.h.state().allow_untested {
                return;
            }
            self.click("Allow untested Lumin OS releases");
        }
        panic!("the box stays empty");
    }

    fn click_nth(&mut self, text: &str, index: usize) {
        self.h.get_all_by_label(text).nth(index).unwrap().scroll_to_me();
        self.h.run_steps(8);
        self.h.get_all_by_label(text).nth(index).unwrap().click();
        self.h.step();
        self.h.step();
    }

    fn pause(&mut self, seconds: f64) {
        // egui_kittest advances virtual time by step_dt = 0.25 s per step.
        self.h.run_steps((seconds * 4.0).ceil() as usize + 1);
    }

    /// Runs one task to its end, as after a click.
    fn task(&mut self, t: Task) -> Result<String, String> {
        self.h.state_mut().worker.start(t.clone());
        for _ in 0..400 {
            self.h.step();
            if let Some((done, r)) = self.h.state().worker.shown().done {
                assert_eq!(done, t);
                return r;
            }
            sleep(Duration::from_millis(20));
        }
        panic!("{t:?} never ended");
    }

    fn picture(&mut self) {
        let Some(dir) = std::env::var_os("ML1_PICTURES") else { return };
        self.pictures += 1;
        self.h.render().unwrap().save(PathBuf::from(dir).join(format!("{}-{:02}.png", self.name, self.pictures))).unwrap();
    }

    fn cable(&self, f: impl FnOnce(&mut Cabled)) {
        f(&mut self.headset.0.lock().unwrap());
    }
}

/// What somebody new does, in the order in which the window asks for it.
fn set_up(b: &mut Bench, root: bool) {
    b.wait("Set up a new or reset headset");
    b.click("Set up headset");
    b.wait("Prepare your headset");
    // Nothing goes on without a yes to the risk.
    b.click("Continue");
    b.wait("Prepare your headset");
    b.click("I own this headset");
    b.wait("factory calibration (+5 min)");
    assert!(b.h.state().copy);
    assert!(!b.h.state().root_consent);
    b.click("Continue");
    b.wait("Prepare your headset");
    if root {
        b.click("I allow root access");
    } else {
        b.click("Unlock only (apps only, no backup)");
    }
    b.click("Continue");
    b.wait("Turn on the headset and plug it in");
    b.click("Headset is ready");
    assert!(b.h.state().worker.shown().busy.is_none(), "no headset yet");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Found your headset");
    b.wait("Magic Leap One Creator Edition");
    b.wait("G0000M000000");
    b.wait("Pending system check");
    b.click("Headset is ready");
    b.wait("Turn off the headset, then hold two buttons");
}

fn buttons(b: &Bench) -> usize {
    b.headset.0.lock().unwrap().fake.buttons
}

#[test]
fn a_new_headset_from_the_first_click_to_an_app() {
    let mut b = Bench::new("new");
    // The kept choice of a folder is shared by all tests; another one may have backups there.
    let dir = b.h.state().home.join("copies");
    std::fs::create_dir_all(&dir).unwrap();
    b.h.state_mut().folder = dir;
    set_up(&mut b, false);
    b.cable(|c| c.seen = vec![]);
    b.wait("Hold two buttons on the Lightpack");
    b.cable(|c| (c.hold, c.seen) = (true, one(Mode::Fastboot, None)));
    b.wait("Entering recovery mode");
    b.wait("42%");
    b.cable(|c| c.hold = false);
    b.wait("Review changes");
    b.wait("Lumin OS 0.98.35 (A4C.220708.01)");
    assert_eq!(b.headset.0.lock().unwrap().fake.changes, 0);
    b.click("Block details");
    b.h.run_steps(20);
    b.picture();
    b.cable(|c| c.hold = true);
    b.click("Apply changes");
    // At once, over the same connection.
    b.wait("Applying and verifying changes");
    b.cable(|c| c.hold = false);
    // It restarts by itself, and so does the window's next page.
    b.wait("Starting the headset");
    let changes = b.headset.0.lock().unwrap().fake.changes;
    assert_eq!((changes, buttons(&b)), (1, 1), "the buttons were needed once");
    assert_eq!(b.headset.0.lock().unwrap().offered, 1, "introduced before the unlock");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Put the headset on");
    b.wait("Lumin OS 0.98.35");
    assert_eq!(b.headset.0.lock().unwrap().asked, 1, "once, right after it began to trust us");
    b.click("I see the home menu");
    // Opting out bypasses the optional step and leaves root access off.
    assert!(!b.h.state().root);
    b.wait("Your headset is ready");
    b.wait("None yet");
    b.wait("80%");
    b.click("Install test app (Desk Timer)");
    b.wait("com.local.desktimer");
    b.wait("Desk Timer 0.2.0 installed");
    // The headset refuses an update that another computer signed. The list stays, to remove it.
    b.click("Update Desk Timer");
    b.wait("is on the headset already, with another signature");
    b.wait("com.local.desktimer");
}

#[test]
fn shows_which_headset_is_plugged_in() {
    let mut b = Bench::new("which");
    b.wait("Set up a new or reset headset");
    assert!(b.h.query_by_label_contains("Serial number").is_none());
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("G0000M000000");
    b.wait("Magic Leap One Creator Edition");
    // It never answered this computer, so it is not asked anything.
    for _ in 0..200 {
        b.h.step();
        sleep(Duration::from_millis(20));
    }
    assert_eq!(b.headset.0.lock().unwrap().asked, 0);
    b.wait("Pending system check");
    b.click("Manage apps");
    b.click("I see the home menu");
    b.wait("80%");
    b.click("Manage apps");
    b.click("Back");
    // Pulled out, the details go. Plugged in again it is known, and asked for its battery.
    b.cable(|c| c.seen = vec![]);
    b.wait("No headset connected");
    assert!(b.h.query_by_label_contains("Serial number").is_none());
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Lumin OS 0.98.35");
    b.wait("80%");
    assert_eq!(b.headset.0.lock().unwrap().asked, 2);
    // Without a number nobody knows which one it is.
    b.cable(|c| c.seen = one(Mode::Recovery, None));
    b.wait("Headset in recovery mode");
    assert!(b.h.query_by_label_contains("Serial number").is_none());
}

#[test]
fn a_miss_and_a_headset_that_does_not_come_back() {
    let mut b = Bench::new("miss");
    set_up(&mut b, false);
    b.cable(|c| {
        c.fake.trouble = vec![(0, Fault::Miss), (1, Fault::Stays)];
        c.seen = one(Mode::Fastboot, None);
        c.hold = true;
    });
    b.wait("Entering recovery mode");
    b.wait("42%");
    b.cable(|c| (c.hold, c.seen) = (false, one(Mode::Recovery, None)));
    b.wait("Hold the two buttons again");
    b.wait("Attempt 1 missed. Press the buttons again.");
    assert!(b.h.query_by_label_contains("Each attempt requires holding the two buttons again").is_some());
    // The page says what to do. The log has why it missed, and the count of questions, as the report does.
    assert!(b.h.query_by_label_contains(crate::tests::MISS).is_none());
    let line = format!("UTC] Attempt 1 missed: {}", crate::tests::MISS);
    assert!(line.contains("asked 28"));
    let home = b.h.state().home.clone();
    let lines = b.h.state().worker.shown().log_lines();
    assert_eq!(files::session_log(&home, &lines).matches(&line).count(), 1, "{lines:?}");
    assert!(files::report(&home, &[]).contains(crate::tests::MISS));
    assert!(!files::session_log(&home, &lines).contains("G0000M000000"));
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("Review changes");
    b.cable(|c| c.seen = one(Mode::Recovery, None));
    b.click("Apply changes");
    b.wait("Hold the two buttons again");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("Starting the headset");
    assert_eq!(buttons(&b), 3);
}

#[test]
fn a_headset_that_is_ready_waits_for_power() {
    let mut b = Bench::new("again");
    for round in 0..2 {
        b.cable(|c| c.seen = one(Mode::Fastboot, None));
        b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
        if round == 0 {
            b.wait("Review changes");
            b.click("Apply changes");
            b.wait("Starting the headset");
        } else {
            // Nothing to write: it stays in recovery mode, and the window says what to do.
            b.wait("Start the headset");
            b.wait("Hold Power for 15 seconds");
        }
    }
    assert_eq!(b.headset.0.lock().unwrap().fake.changes, 1);
}

#[test]
fn help_for_a_headset_that_never_asks() {
    let mut b = Bench::new("help");
    b.click("Manage apps");
    b.wait("Connect your headset");
    b.cable(|c| (c.silent, c.seen) = (true, one(Mode::Lumin, None)));
    b.wait("Put the headset on");
    b.click("I see the home menu");
    b.wait("Connection failed");
    b.wait("No prompt in the headset?");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.click("Enable auto-pair mode");
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("trust any computer");
    b.cable(|c| (c.silent, c.helped, c.seen) = (false, true, one(Mode::Lumin, None)));
    b.click("Connect");
    b.wait("Put the headset on");
    b.click("I see the home menu");
    b.wait("Paired. Now turn auto-pair mode off");
    assert!(b.h.query_by_label("Your headset is ready").is_none());
    assert!(b.h.query_by_label("Manage apps").is_none());
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.click("Turn off auto-pair mode");
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("Temporary auto-pair mode is turned off");
    b.cable(|c| c.helped = false);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.click("Connect");
    b.wait("Put the headset on");
    b.click("I see the home menu");
    b.wait("Install test app (Desk Timer)");
}

#[test]
fn stop_after_an_uncertain_change_never_says_start() {
    let mut b = Bench::new("uncertain");
    b.cable(|c| {
        c.fake.trouble = vec![(1, Fault::Torn(2))];
        c.seen = one(Mode::Fastboot, None);
    });
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
    b.wait("Review changes");
    b.cable(|c| c.hold = true);
    b.click("Apply changes");
    // At once, over the same connection.
    b.wait("Applying and verifying changes");
    b.cable(|c| (c.hold, c.seen) = (false, one(Mode::Recovery, None)));
    b.wait("Hold the two buttons again");
    b.wait("Do not turn on this headset yet");
    b.click("Stop");
    b.wait("Stopped");
    b.wait("Do not turn on this headset yet");
    assert!(b.h.query_by_label_contains("press Power once").is_none());
    b.click("Home");
    // The page that usually says how to start a dark headset.
    b.click("Manage apps");
    b.wait("Setup incomplete");
    assert!(b.h.query_by_label_contains("Press Power").is_none());
    b.click("Resume setup");
    b.wait("Prepare your headset");
    // From here straight to the buttons, without the page that says to switch it on.
    b.wait("Do not turn on this headset yet");
    b.cable(|c| c.fake.waits = 0);
    b.click("I own this headset");
    b.click("Unlock only (apps only, no backup)");
    b.click("Continue");
    b.wait("Hold the two buttons again");
    b.click("No response after 20 seconds");
    b.h.run_steps(20);
    assert!(b.h.query_by_label_contains("ress Power once").is_none());
    b.click("Stop");
    b.wait("Stopped");
    b.click("Home");
    b.wait("Do not turn on this headset yet");
    b.h.state_mut().page = Page::More;
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("Reverts every block");
    // Its details push the button down when they come.
    b.wait("G0000M000000");
    b.click("Check the headset");
    b.wait("System changes");
    b.wait("Do not turn on this headset yet");
    b.cable(|c| (c.fake.waits, c.seen) = (0, one(Mode::Fastboot, None)));
    b.click("Home");
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("Starting the headset");
    // Off already: nothing is written, and it does not start by itself.
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.h.state_mut().worker.start(Task::PairingHelp(false));
    b.wait("Everything is already in place");
}

/// A dead headset in a drawer, or one that was sold, must not stand in the way of another one.
#[test]
fn an_open_change_of_another_headset() {
    let mut b = Bench::new("drawer");
    let drawer = b.h.state().home.join("G0000M000009");
    std::fs::create_dir_all(&drawer).unwrap();
    std::fs::write(drawer.join(files::UNFINISHED), "").unwrap();
    // Nobody knows yet which one it is, so it says which one is meant.
    b.wait("Do not turn on this headset yet");
    b.wait("G0000M000009");
    b.click("I'm using a different headset");
    b.h.run_steps(8);
    assert!(b.h.query_by_label_contains("Do not turn on").is_none());
    b.click("Set up headset");
    b.click("I own this headset");
    b.click("Unlock only (apps only, no backup)");
    b.click("Continue");
    b.wait("Turn on the headset and plug it in");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("G0000M000000");
    b.click("Headset is ready");
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("Starting the headset");
    for _ in 0..100 {
        b.h.step();
        sleep(Duration::from_millis(20));
    }
    assert!(b.h.query_by_label_contains("Do not turn on").is_none());
}

/// Plugged in again, it is recognised, and nobody is sent through the setup.
#[test]
fn a_finished_headset_needs_no_setup() {
    let mut b = Bench::new("finished");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Already unlocked on another computer?");
    // This computer knows it from an earlier time.
    let known = |b: &mut Bench, root: bool| {
        b.cable(|c| (c.no_root, c.seen) = (!root, vec![]));
        b.wait("No headset connected");
        About { trusts: true, ..About::load(&b.h.state().home, "G0000M000000", "") }.save(&b.h.state().home);
        b.cable(|c| c.seen = one(Mode::Lumin, None));
        b.wait("Checking whether this headset is already set up");
    };
    known(&mut b, false);
    b.wait("Root access hasn't answered yet");
    b.h.get_by_label("Enable root access");
    b.h.run_steps(8);
    let place = b.h.get_by_label("Manage apps").rect();
    // The root shell starts later than the headset, and is asked again.
    b.cable(|c| c.no_root = false);
    b.wait_for(1600, "This headset is already set up");
    b.h.run_steps(8);
    assert_eq!(b.h.get_by_label("Manage apps").rect(), place, "a click must not land elsewhere");
    known(&mut b, true);
    b.wait("This headset is already set up");
    assert!(b.h.query_by_label("Set up headset").is_none());
    // Straight to the apps, without the page that asks for the home menu.
    b.click("Manage apps");
    b.wait("com.magicleap.dcapairing");
    b.idle();
    b.click("Back");
    // Half changed: that comes first.
    let mark = b.h.state().home.join("G0000M000000").join(files::UNFINISHED);
    std::fs::write(mark, "").unwrap();
    b.wait("Do not turn on this headset yet");
    b.h.get_by_label("Resume setup");
}

/// Both could only be waited for before (a user's report, 2026-12-31).
#[test]
fn connecting_and_copying_an_app_can_be_stopped() {
    let mut b = Bench::new("stop-connect");
    b.h.state_mut().root = true;
    b.cable(|c| (c.seen, c.hold, c.no_root) = (one(Mode::Lumin, None), true, true));
    b.click("Manage apps");
    b.wait("G0000M000000");
    b.click("I see the home menu");
    b.wait("Paired. Checking root access.");
    b.click("Stop");
    b.wait("Stopping. This can take up to 90 seconds");
    b.cable(|c| c.hold = false);
    // Back to the question, and no error.
    b.wait("I see the home menu");
    assert!(b.h.query_by_label_contains("Connection failed").is_none() && b.h.state().worker.shown().done.is_none());

    b.cable(|c| c.no_root = false);
    b.click("I see the home menu");
    b.wait("Your headset is ready");
    b.click("Install test app (Desk Timer)");
    b.wait("Desk Timer 0.2.0 installed");
    let made = lumin::prepare(lumin::first_app().unwrap()).unwrap();
    b.cable(|c| (c.files.add_app(lumin::FIRST, &made.data), c.hold = true).1);
    let to = b.h.state().home.join("copies");
    b.h.state_mut().folder = to.clone();
    // The last row is the app of the root shell, which has no copy.
    b.click_nth("Save a copy", 0);
    b.wait("Stop copying");
    b.click("Stop copying");
    b.wait("Stopping safely…");
    b.cable(|c| c.hold = false);
    b.wait("Stopped.");
    assert!(b.h.query_by_label("Action failed").is_none() && !to.join("Apps").join("Desk Timer 0.2.0.mpk").exists());
    b.cable(|c| assert!(c.files.is_clean()));
}

/// A user's headset came and went every few seconds; the window only blinked.
#[test]
fn an_unsteady_cable_gets_advice() {
    let mut b = Bench::new("shaky");
    b.click("Manage apps");
    for _ in 0..4 {
        assert!(b.h.query_by_label_contains("keeps dropping").is_none());
        b.cable(|c| c.seen = one(Mode::Lumin, None));
        b.wait("Put the headset on");
        b.cable(|c| c.seen = vec![]);
        b.wait("Connect your headset");
    }
    b.wait("The USB connection keeps dropping");
}

/// What an app has saved is lost with it, so the second half of a double click must not say yes.
#[test]
fn removing_an_app_takes_a_tick() {
    let mut b = Bench::new("remove");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.click("Manage apps");
    b.wait("G0000M000000");
    b.click("I see the home menu");
    b.wait("Your headset is ready");
    b.click("Install test app (Desk Timer)");
    b.wait("Desk Timer 0.2.0 installed");
    // The first row is not the app of the root shell, which has to stay.
    b.h.get_all_by_label("Remove…").next().unwrap().scroll_to_me();
    b.h.run_steps(4);
    let at = b.h.get_all_by_label("Remove…").next().unwrap().rect().center();
    let button = |pressed| egui::Event::PointerButton { pos: at, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() };
    b.h.event(egui::Event::PointerMoved(at));
    b.h.step();
    for _ in 0..2 {
        b.h.event(button(true));
        b.h.event(button(false));
        b.h.step();
    }
    b.h.get_by_label("com.local.desktimer");
    b.h.get_by_label("Remove this app?");
    b.h.get_by_label("Remove for good").click();
    b.h.run_steps(4);
    assert!(b.h.state().worker.shown().busy.is_none() && b.h.state().remove.is_some(), "nothing goes without the tick");
    b.picture();

    // The copy first: then the question is gone, and has to be asked again.
    let made = lumin::prepare(lumin::first_app().unwrap()).unwrap();
    b.cable(|c| c.files.add_app(lumin::FIRST, &made.data));
    let to = b.h.state().home.join("copies");
    b.h.state_mut().folder = to.clone();
    b.click("Save a copy first");
    b.wait("Desk Timer 0.2.0 saved");
    b.h.get_by_label("Open folder");
    assert!(to.join("Apps").join("Desk Timer 0.2.0.mpk").exists() && b.h.query_by_label("Remove this app?").is_none());

    b.click_nth("Remove…", 0);
    b.wait("Remove this app?");
    b.click("I have a copy of this app, or I do not need it any more");
    b.click("Remove for good");
    b.wait("com.local.desktimer removed");
}

/// A tester's wish: all of them at once, and a list of those that have no copy.
#[test]
fn all_apps_are_saved_with_a_list() {
    let mut b = Bench::new("save-all");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.click("Manage apps");
    b.wait("G0000M000000");
    b.click("I see the home menu");
    b.wait("Your headset is ready");
    b.click("Install test app (Desk Timer)");
    b.wait("Desk Timer 0.2.0 installed");
    b.idle();
    let made = lumin::prepare(lumin::first_app().unwrap()).unwrap();
    b.cable(|c| {
        c.files.add_app(lumin::FIRST, &made.data);
        c.files.add_named("com.too.large", &made.data);
        c.files.sizes.insert("com.too.large".into(), 2_000_000);
        c.files.system = vec![crate::mldb::ROOT_APP];
        c.hold = true;
    });
    let to = b.h.state().home.join("copies");
    b.h.state_mut().folder = to.clone();
    b.click("Save all apps");
    b.wait("Stop copying");
    b.cable(|c| c.hold = false);
    b.wait("1 of 2 added apps are saved in:");
    b.wait("com.too.large is too large");
    b.wait("Not every app is saved");
    assert!(to.join("Apps").join("Desk Timer 0.2.0.mpk").exists());
    b.picture();
    b.click("Copy list");
    b.wait("Copied");
    assert!(b.paper.0.lock().unwrap().text.contains("Saved now:\n  Desk Timer 0.2.0"));
    b.cable(|c| assert!(c.files.is_clean()));
}

/// Swapped while the first one was asked for its trust.
#[test]
fn details_stay_with_their_headset() {
    let mut b = Bench::new("swapped");
    b.cable(|c| (c.seen, c.swap) = (one(Mode::Lumin, None), true));
    b.click("Manage apps");
    b.wait("G0000M000000");
    b.click("I see the home menu");
    b.wait("Your headset is ready");
    b.wait("G0000M000001");
    let first = About::load(&b.h.state().home, "G0000M000000", "");
    assert_eq!((first.release, first.trusts), (None, false));
}

#[test]
fn a_root_shell_for_developers() {
    let mut b = Bench::new("root");
    b.click("Manage apps");
    b.cable(|c| (c.seen, c.no_root) = (one(Mode::Lumin, None), true));
    b.wait("Put the headset on");
    b.click("I see the home menu");
    b.wait("Your headset is ready");
    b.click("Manage apps");
    b.wait("com.magicleap.dcapairing");
    // Nobody meets it on the way to their apps.
    assert!(b.h.query_by_label_contains("oot shell").is_none());
    b.click("Back");
    b.click("Help and recovery");
    b.click("Developer tools");
    b.wait("AI agents");
    b.wait("Open root shell");
    // Not by a click: the window looks by itself, too, and the button may be gone by then.
    b.cable(|c| c.no_root = false);
    b.h.state().worker.start(Task::Finish(true));
    // The text for agents begins with this word, too, so exactly the button.
    for _ in 0..400 {
        b.h.step();
        if b.h.query_by_label("Run").is_some() {
            break;
        }
        sleep(Duration::from_millis(20));
    }
    b.h.state_mut().command = "id".into();
    b.h.step();
    b.click("Run");
    b.wait("uid=0(root)");
    // The answer stays when the main window goes on, and does not show up there.
    b.h.state_mut().go(Page::Apps);
    b.wait("uid=0(root)");
    b.click("Copy output");
    b.wait("Copied");
    assert!(b.paper.0.lock().unwrap().text.contains("uid=0(root)"));
    b.paper.0.lock().unwrap().forgets = true;
    b.click("Copy text");
    b.wait("Could not copy: the clipboard holds something else");
    assert!(b.h.query_by_label("Copied").is_none());
    b.paper.0.lock().unwrap().forgets = false;
    b.click("Copy text");
    b.wait("Copied");
    assert_eq!(b.paper.0.lock().unwrap().text, for_agents());
    // Meant for the headset that was there when "Run" was pressed, and for no other.
    b.idle();
    b.h.state().worker.start(Task::Root { command: "id".into(), serial: "G0000M000009".into() });
    b.wait("the headset changed");
    b.h.state_mut().tools = false;
    b.h.run_steps(3);
    assert!(b.h.query_by_label_contains("uid=0(root)").is_none());
}

#[test]
fn the_text_for_agents_survives_an_update() {
    let program = std::env::current_exe().unwrap();
    let replaced = PathBuf::from(format!("{} (deleted)", program.display()));
    assert_eq!(in_place(replaced), program);
    assert_eq!(in_place(program.clone()), program);
    let gone = PathBuf::from("/none/phydre (deleted)");
    assert_eq!(in_place(gone.clone()), gone);
}

#[test]
fn an_agent_is_seen_and_nobody_gets_in_its_way() {
    use crate::turn::{self, Who};
    let mut b = Bench::new("agent");
    b.wait("Set up a new or reset headset");
    assert!(b.h.query_by_label_contains("last active").is_none(), "nothing for people without an agent");
    let home = b.h.state().home.clone();
    let claude = Who::Agent("Claude Code".into());
    let take = |what: &str| turn::take(&home, &claude, what, Duration::from_secs(20), &mut |_| true).unwrap();
    let t = take("backing up");
    b.wait("Claude Code: backing up");
    // Meanwhile the window does not touch the cable, and its own work waits.
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    sleep(Duration::from_millis(1600));
    b.h.run_steps(3);
    assert!(b.h.state().worker.shown().seen.is_empty());
    b.h.state_mut().worker.start(Task::Apps);
    b.wait("Claude Code: backing up");
    sleep(Duration::from_millis(500));
    let s = b.h.state().worker.shown();
    assert!(s.busy == Some(Task::Apps) && s.apps.is_empty());
    assert!(s.log.iter().any(|l| l.text.contains("Waiting: the headset is busy: Claude Code is busy (backing up)")));
    turn::note(&home, "Claude Code", "backing up", Ok(()));
    drop(t);
    b.wait("Claude Code: last active just now");
    b.wait("G0000M000000");
    assert_eq!(b.h.state().worker.shown().apps, ["com.magicleap.dcapairing"]);
    // The line leads to the list, in the window for developers.
    turn::note(&home, "Claude Code", "root command: cat /data/local/tmp/a-rather-long-name-of-a-file | grep something | sort | uniq -c", Err("no answer from the root channel"));
    b.click("Claude Code: last active");
    b.wait("Recent agent activity");
    b.h.get_by_label("done");
    let t = take("installing demo.mpk");
    b.wait("working");
    b.h.get_by_label_contains("failed");
    b.h.get_by_label_contains("Recent agent activity").scroll_to_me();
    b.h.run_steps(20);
    b.picture();
    drop(t);
    b.h.state_mut().tools = false;
    b.wait("Claude Code: last active");
    // Closing the window does not wait for somebody else's work.
    let _t = take("backing up");
    b.h.state_mut().worker.start(Task::Apps);
    let begin = std::time::Instant::now();
    drop(b);
    assert!(begin.elapsed() < Duration::from_secs(5));
}

#[test]
fn no_changes_nothing_and_undo_works() {
    let mut b = Bench::new("undo");
    let before = b.headset.0.lock().unwrap().fake.disk.clone();
    for yes in [false, true] {
        b.cable(|c| c.seen = one(Mode::Fastboot, None));
        b.h.state_mut().worker.start(Task::Unlock { setup: true, root: true });
        b.wait("Review changes");
        b.click(if yes { "Apply changes" } else { "Cancel" });
        b.wait(if yes { "Starting the headset" } else { "You can resume later" });
        b.click("Home");
        assert_eq!(b.headset.0.lock().unwrap().fake.changes, yes as usize);
        b.cable(|c| c.fake.waits = 0);
    }
    b.click("Help and recovery");
    b.wait("Reverts every block");
    b.cable(|c| c.seen = vec![]);
    b.wait("No headset connected");
    b.settle("Check the headset");
    assert!(b.h.query_by_label_contains("G0000M000000").is_none());
    let place = |b: &Bench| ["Check the headset", "Undo the unlock"].map(|t| b.h.get_by_label(t).rect());
    let empty = place(&b);
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("G0000M000000");
    assert_eq!(place(&b), empty, "the buttons stay where they are when the headset appears");
    b.click("Check the headset");
    b.wait("System changes");
    // Only read, so it stays dark, and somebody has to start it.
    b.wait("press Power once briefly to start it");
    b.click("Home");
    b.cable(|c| c.fake.waits = 0);
    // The start page moves when the headset leaves the cable. A click just then lands beside it.
    b.settle("Help and recovery");
    b.click("Help and recovery");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.click("Undo the unlock");
    b.wait("Review changes");
    b.wait("goes on accepting changed system blocks");
    b.click("Apply changes");
    b.wait("Changes undone");
    // Everything is back, but nothing is forbidden without being asked for.
    let differs = |b: &Bench| b.headset.0.lock().unwrap().fake.disk.iter().filter(|(k, v)| before[k] != **v).map(|x| *x.0).collect::<Vec<_>>();
    assert_eq!(differs(&b), [crate::capture::NOTES]);
    b.click("Home");
    b.settle("Help and recovery");
    b.click("Help and recovery");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.h.state_mut().strict = true;
    b.click("Undo the unlock");
    b.wait("only continue if a system check found");
    b.click("Apply changes");
    b.wait("Changes undone");
    assert!(differs(&b).is_empty());
}

/// The headset says "Success" for an app that its kernel then refuses.
#[test]
fn an_app_that_ends_at_once_did_not_start() {
    let mut b = Bench::new("refused");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Headset connected");
    let start = || Task::Start { app: "com.local.desktimer".into(), serial: "G0000M000000".into() };
    assert!(b.task(start()).is_ok());
    b.cable(|c| c.refused = true);
    assert!(b.task(start()).unwrap_err().contains("it was not running"));
}

#[test]
fn asks_for_the_driver_and_shows_errors() {
    let mut b = Bench::new("trouble");
    b.cable(|c| c.seen = one(Mode::Lumin, Some(Trouble::Permission)));
    b.wait("Linux USB permission needed");
    b.cable(|c| c.seen = one(Mode::Lumin, Some(Trouble::Driver)));
    b.wait("Windows USB driver needed");
    b.cable(|c| {
        c.seen = one(Mode::Fastboot, None);
        c.fake.disk.values_mut().for_each(|p| p[0] ^= 1);
    });
    b.h.state_mut().worker.start(Task::Status);
    b.wait("Headset check failed");
}

fn connected(name: &'static str) -> Bench {
    let mut b = Bench::new(name);
    let dir = b.h.state().home.join("copies");
    std::fs::create_dir_all(&dir).unwrap();
    b.h.state_mut().folder = dir;
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("G0000M000000");
    b.click("Backup and restore");
    b.wait("Headset G0000M000000");
    b
}

/// Setup, then the offer at its end. The first folder has no disk behind it.
#[test]
fn a_backup_at_the_end_of_the_setup() {
    let mut b = Bench::new("offer");
    let home = b.h.state().home.clone();
    b.h.state_mut().folder = home.join("pulled-disk").join("copies");
    set_up(&mut b, true);
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("Starting the headset");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Put the headset on");
    // Everything else works already, and the page says so.
    b.cable(|c| c.no_root = true);
    b.click("I see the home menu");
    b.wait("Connected, but root access did not respond");
    b.wait("take up to 2 minutes");
    b.h.get_by_label("Continue without root");
    b.cable(|c| c.no_root = false);
    b.click("Try again");
    b.wait("Back up your headset");
    b.wait("Allow about five minutes");
    b.wait("Folder unavailable");
    b.click("Back up now");
    assert!(b.h.state().worker.shown().busy.is_none(), "nowhere to put it");
    // As the dialog for folders does.
    let other = home.join("other-disk");
    std::fs::create_dir_all(&other).unwrap();
    b.h.state_mut().choose(other.clone());
    b.wait("free)");
    assert!(b.h.query_by_label_contains("Folder unavailable").is_none());
    // The next start of the program knows it.
    assert_eq!(backup::root(), other);
    b.cable(|c| c.no_root = true);
    b.click("Back up now");
    b.wait("Backup failed");
    b.wait("Continue without backup");
    b.cable(|c| c.no_root = false);
    b.click("Try again");
    b.wait("Backed up");
    b.paper.0.lock().unwrap().forgets = true;
    b.click("Copy path");
    b.wait("Could not copy");
    b.paper.0.lock().unwrap().forgets = false;
    b.click("Copy path");
    b.wait("Copied");
    let dir = b.h.state().worker.shown().last_backup.unwrap();
    assert_eq!(b.paper.0.lock().unwrap().text, dir.display().to_string());
    b.click("Continue");
    b.wait("Your headset is ready");
    b.wait("Last backup");
    assert!(b.h.query_by_label_contains("None yet").is_none());
    // A second one goes beside the first.
    b.click("Back up");
    b.click("Back up now");
    b.wait("Backed up");
    assert_eq!(backup::list(&other).len(), 2);
}

/// It sleeps or loses its cable. The window says so in the bright box, and what helps.
#[test]
fn a_headset_that_goes_away_during_a_backup() {
    let mut b = connected("sleeps");
    b.wait("Settings > Device > Sleep");
    b.picture();
    b.cable(|c| c.sleeps = true);
    b.click("Back up now");
    b.wait("Headset disconnected");
    b.wait("Waiting for the headset");
    b.wait("Settings > Device > Sleep");
    b.picture();
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Backed up");
    // Nothing follows, so it leads home.
    b.click("Done");
    b.wait("Help and recovery");
    assert_eq!(b.h.state().page, Page::Start);
}

#[test]
fn a_backup_and_the_way_back() {
    let mut b = connected("backup");
    b.click("Back up now");
    b.wait("Backed up");
    b.h.get_by_label("Open backup folder");
    b.click("Back");
    b.click("Restore");
    b.wait("UTC: data and calibration");
    b.cable(|c| c.files.set("data/app/state", "level 1"));
    // Nothing is chosen for the person.
    b.click("Compare with headset");
    assert!(b.h.state().worker.shown().busy.is_none());
    b.click("UTC: data and calibration");
    b.click("Compare with headset");
    b.wait("Review files to restore");
    b.click("File details");
    b.h.run_steps(20);
    b.picture();
    b.click("Cancel");
    b.wait("No files were modified");
    b.click("Try again");
    b.wait("Review files to restore");
    assert_eq!(b.headset.0.lock().unwrap().files.body("data/app/state"), b"level 1");
    b.click("Restore files");
    b.wait("Restored");
    assert_eq!(b.headset.0.lock().unwrap().files.body("data/app/state"), b"level 7");
    b.click("Restart the headset");
    b.wait("The headset is restarting");
    // It is gone for a while, and nothing can be started without it.
    b.wait("Looking for the headset");
    assert!(b.h.state().saved.is_empty());
    b.click("Back up now");
    assert!(b.h.state().worker.shown().busy.is_none());
    b.click("Restore");
    b.wait("Connect one headset to view its backups");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("previous files replaced by restore");
}

#[test]
fn a_backup_of_another_headset_stays_out() {
    let mut b = connected("other");
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.click("Restore");
    b.wait("UTC: data and calibration");
    b.click("UTC: data and calibration");
    b.click("Factory calibration only");
    assert!(b.h.state().chosen.is_some() && b.h.state().what.calibration);
    b.cable(|c| c.seen[0].serial = "G0000M000001".into());
    b.wait("No backups for headset G0000M000001 yet");
    assert!(b.h.state().chosen.is_none() && !b.h.state().what.calibration);
    assert!(b.h.query_by_label_contains("UTC: data and calibration").is_none());
    b.click("Back up");
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.click("Restore");
    b.wait("UTC: data and calibration");
    assert_eq!(b.h.state().saved.len(), 1);
    b.cable(|c| c.seen.extend(one(Mode::Lumin, None)));
    b.wait("Multiple headsets connected");
    assert!(b.h.state().saved.is_empty());
    b.click("Back up");
    b.click("Back up now");
    assert!(b.h.state().worker.shown().busy.is_none());
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.click("Restore");
    b.wait("UTC: data and calibration");
    assert_eq!(b.h.state().saved.len(), 1);
    assert!(b.h.state().chosen.is_none());
}

#[test]
fn a_backup_retry_stays_bound_to_the_original_headset() {
    let mut b = connected("backup-retry");
    b.cable(|c| c.no_root = true);
    b.click("Back up now");
    b.wait("Backup failed");
    b.cable(|c| {
        c.no_root = false;
        c.seen[0].serial = "G0000M000001".into();
    });
    b.click("Try again");
    b.wait("The headset changed");
    assert!(backup::list(&b.h.state().folder).is_empty());
}

#[test]
fn swapping_headsets_during_restore_review_stops_the_restore() {
    let mut b = connected("restore-swap");
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.click("Restore");
    b.wait("UTC: data and calibration");
    b.cable(|c| c.files.set("data/app/state", "level 1"));
    b.click("UTC: data and calibration");
    b.click("Compare with headset");
    b.wait("Headset G0000M000000 · Backup from");
    b.cable(|c| c.seen[0].serial = "G0000M000001".into());
    b.click("Restore files");
    b.wait("Restore failed");
    assert_eq!(b.headset.0.lock().unwrap().files.body("data/app/state"), b"level 1");
    assert_eq!(backup::list(&b.h.state().folder).len(), 1);
}

#[test]
fn a_backup_without_the_root_shell() {
    let mut b = connected("no-root");
    b.cable(|c| c.no_root = true);
    b.click("Back up now");
    b.wait("Backup and restore require root access");
    b.click("Review setup");
    b.wait("Prepare your headset");
    assert!(b.h.state().copy);
}

/// Seen on Windows 11 with an imitation headset: after a good backup the first page still offered "Enable root access".
#[test]
fn a_backup_shows_that_the_root_shell_is_there() {
    let mut b = connected("root-seen");
    b.cable(|c| (c.no_root, c.seen) = (true, vec![]));
    b.wait("Looking for the headset");
    b.click("Back");
    About { trusts: true, ..About::load(&b.h.state().home, "G0000M000000", "") }.save(&b.h.state().home);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Root access hasn't answered yet");
    b.cable(|c| c.no_root = false);
    b.click("Backup and restore");
    b.click("Back up now");
    b.wait("Backed up");
    assert!(b.h.state().worker.shown().about.is_some_and(|a| a.is_set_up()));
    b.click("Back");
    b.click("Back");
    b.wait("This headset is already set up");
}

#[test]
fn a_backup_with_every_partition_can_be_stopped() {
    let mut b = connected("stopped");
    b.cable(|c| c.hold = true);
    b.click("Advanced backup options");
    b.click("All partitions (");
    b.click("Back up with partitions");
    b.wait("Connecting");
    b.wait("Elapsed  00:");
    b.click("Stop");
    b.wait("Stopping safely");
    b.cable(|c| c.hold = false);
    b.wait("Completed partition copies are kept");
    b.click("Try again");
    b.wait("Backed up");
    b.click("Back");
    b.click("Restore");
    b.wait("data, calibration, and all partitions");
}

#[test]
fn a_backup_with_the_kernel() {
    let mut b = connected("kernel");
    b.click("Advanced backup options");
    b.wait("Phydre cannot restore partition images");
    b.click("Kernel and startup files (");
    b.wait("Advanced · Kernel and startup files selected");
    b.click("Back up with kernel");
    b.wait("Backed up");
    b.click("Back");
    b.click("Restore");
    b.wait("data, calibration, kernel, and startup files");
    // Another headset starts with the plain choice again.
    b.cable(|c| c.seen[0].serial = "G0000M000001".into());
    b.wait("No backups for headset G0000M000001 yet");
    b.click("Back up");
    b.wait("Advanced backup options");
}

/// How far, how fast, how long, and which kind of backup it is.
#[test]
fn a_long_backup_says_how_far_it_is() {
    let mut b = connected("pace");
    b.cable(|c| c.freeze = true);
    b.click("Advanced backup options");
    b.click("All partitions (");
    b.click("Back up with partitions");
    b.wait("Now \"APP\"");
    b.wait("Full backup with every partition");
    for name in ["Copied", "Speed", "Time left", "Under a minute"] {
        b.h.get_by_label(name);
    }
    // Three seconds of work are enough for a speed.
    assert!(b.h.query_by_label_contains(" MB of ").is_some());
    b.cable(|c| c.freeze = false);
    b.wait("Backed up");

    // As it looks in the middle of a real one.
    let small = std::env::var("ML1_WINDOW").is_ok_and(|v| v == "small");
    let pace = words::Pace { amount: "11.2 GB of 18.6 GB".into(), speed: "12.4 MB/s".into(), left: "About 1 h 20 min".into() };
    let shown = Shown {
        busy: Some(Task::Backup { serial: "G0000M000000".into(), to: PathBuf::new(), extra: Extra::All }),
        started: std::time::Instant::now().checked_sub(Duration::from_secs(4000)),
        now: Some(words::Now { title: "Copying the partitions".into(), text: "Now \"APP\".\n\nLeave the cable in and keep the headset awake. You can stop at any time and go on later.".into(), done: Some(0.61), pace: Some(pace) }),
        ..Default::default()
    };
    let home = b.h.state().home.join("still");
    let (table, disk) = invented();
    let headset = Headset2(Arc::new(Mutex::new(Cabled { fake: Fake::new(disk), seen: vec![], hold: false, silent: false, asked: 0, swap: false, files: Default::default(), no_root: false, helped: false, offered: 0, sleeps: false, freeze: false, release_override: None, restarts: vec![], refused: false })));
    let w = Window::new(&egui::Context::default(), Box::new(headset.clone()), Box::new(Home(vec![], headset)), table, home, Clip::new(Ok(Box::new(Paper::default()))));
    let mut h = Harness::builder().with_size(if small { [600.0, 500.0] } else { [820.0, 400.0] }).with_context_setup(slate::install).with_pixels_per_point(1.5).build_ui_state(move |ui, w: &mut Window| {
        egui::CentralPanel::default().show(ui, |ui| {
            let mut nav = ui.new_child(egui::UiBuilder::new().max_rect(ui.max_rect().with_min_y(ui.max_rect().bottom() - 50.0)));
            w.copying(ui, &mut nav, &shown);
        });
    }, w);
    h.step();
    h.get_by_label_contains("Elapsed  1:06:4");
    for name in ["11.2 GB of 18.6 GB", "12.4 MB/s", "About 1 h 20 min", "61%"] {
        h.get_by_label(name);
    }
    if let Some(dir) = std::env::var_os("ML1_PICTURES") {
        h.render().unwrap().save(PathBuf::from(dir).join("pace-real.png")).unwrap();
    }
}

/// Without a headset: what is there, how large it is, and one goes after a second yes.
#[test]
fn backups_can_be_looked_at_and_deleted() {
    let mut b = connected("library");
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.click("Advanced backup options");
    b.click("Kernel and startup files (");
    b.click("Back up with kernel");
    b.wait("Backed up");
    b.cable(|c| c.seen[0].serial = "G0000M000001".into());
    b.click("Back");
    b.wait("Headset G0000M000001");
    // A backup is dated to the second. Within the same one, this would not be the newest below.
    let newest = backup::list(&b.h.state().folder)[0].made;
    while backup::seconds() <= newest {
        sleep(Duration::from_millis(50));
    }
    b.click("Back up now");
    b.wait("Backed up");
    b.cable(|c| c.seen = vec![]);
    b.wait("No headset connected");
    b.click("Back");
    // Entering Backup without a headset lands directly on Saved backups with no connection warning.
    b.wait("3 backups, ");
    assert!(b.h.query_by_label_contains("Connect your headset").is_none());
    b.wait("Headset G0000M000000");
    b.wait("Headset G0000M000001");
    b.wait("Data, calibration, kernel, and startup files");
    let folder = b.h.state().folder.clone();
    // The newest one is the only one of its headset.
    b.click_nth("Delete…", 0);
    b.h.run_steps(3);
    b.wait("Delete this backup permanently?");
    b.wait("only complete backup for this headset");
    b.click("Keep backup");
    b.h.run_steps(3);
    assert!(b.h.query_by_label("Delete permanently").is_none());
    assert_eq!(backup::list(&folder).len(), 3);
    // One of two: no such warning.
    b.click_nth("Delete…", 1);
    b.wait("Delete this backup permanently?");
    assert!(b.h.query_by_label_contains("only complete backup").is_none());
    b.pause(0.9);
    b.click("Delete permanently");
    b.wait("freed");
    b.wait("2 backups, ");
    let left = backup::list(&folder);
    assert!(left.len() == 2 && left.iter().all(|b| b.images.is_empty()));
    // A restore that was cut off may need its backup.
    let home = b.h.state().home.clone();
    files::replace(&home.join("G0000M000001").join(backup::CUT_OFF), "").unwrap();
    b.click_nth("Delete…", 0);
    b.pause(0.9);
    b.click("Delete permanently");
    b.wait("Finish that restore first");
    assert_eq!(backup::list(&folder).len(), 2);
    b.click("Back");
    b.wait("Set up a new or reset headset");
}

#[test]
fn slate_home_and_log() {
    let mut b = Bench::new("slate");
    b.wait("Set up a new or reset headset");
    let icon = slate::icon();
    assert_eq!((icon.width, icon.height), (256, 256));
    assert!(b.h.query_by_label("Manage apps").is_some());
    assert!(b.h.query_by_label("Help and recovery").is_some());
    assert!(b.h.query_by_label("Step 1 of 6").is_none());
    assert!(b.h.query_by_label("No activity yet").is_none());
    b.click("Log");
    b.wait("No activity yet");
    b.click("Log");
    b.h.run_steps(20);
    assert!(b.h.query_by_label("No activity yet").is_none());
}

#[test]
fn root_consent_is_explicit_and_resets() {
    let mut b = Bench::new("consent");
    b.click("Set up headset");
    b.wait("Step 1 of 6");
    b.click("I own this headset");
    b.click("Continue");
    b.wait("Allow root access or choose Unlock only");
    assert!(!b.h.state().root);
    b.click("I allow root access");
    assert!(b.h.state().root_consent);
    b.click("Unlock only (apps only, no backup)");
    assert!(!b.h.state().root_consent);
    b.click("Unlock + backup & root");
    b.click("Continue");
    assert_eq!(b.h.state().page, Page::Before);
    b.click("I allow root access");
    b.click("Continue");
    b.wait("Step 2 of 6");
    b.click("Back");
    b.click("Back");
    b.wait("Set up a new or reset headset");
    assert!(!b.h.state().root && !b.h.state().root_consent && !b.h.state().accepted);
}

#[test]
fn session_log_is_timestamped_and_excludes_journals() {
    let mut b = Bench::new("log");
    b.h.run_steps(3);
    let target = b.h.get_by_label("Manage apps").rect().center();
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("G0000M000000");
    b.h.run_steps(5);
    assert!(b.h.get_by_label("Manage apps").rect().contains(target));
    b.click("Log");
    b.wait("Save log…");
    // Not "Copied" while it is not true.
    b.paper.0.lock().unwrap().busy = usize::MAX;
    b.click("Copy log");
    b.wait("Could not copy: another program is using the clipboard");
    assert!(b.h.query_by_label("Copied").is_none());
    b.paper.0.lock().unwrap().busy = 0;
    b.click("Copy log");
    b.wait("Copied");
    let copied = b.paper.0.lock().unwrap().text.clone();
    assert!(copied.contains(" UTC] USB connected") && !copied.contains("G0000M000000"), "{copied}");
    let shown = b.h.state().worker.shown();
    let lines = shown.log_lines();
    assert!(lines.iter().any(|line| line.contains(" UTC] USB connected")));
    let home = &b.h.state().home;
    let device = home.join("G0000M000000");
    std::fs::create_dir_all(&device).unwrap();
    std::fs::write(device.join("journal.txt"), "older events").unwrap();
    let exported = files::session_log(home, &["G0000M000000 connected".into()]);
    assert_eq!(exported, "(serial number) connected");
    b.click("Log");
    b.h.run_steps(20);
    assert!(b.h.query_by_label("Copy log").is_none());
}

#[test]
fn optional_backup_can_be_declined_at_the_last_step() {
    let mut b = Bench::new("skip");
    let w = b.h.state_mut();
    w.fresh = true;
    w.root = true;
    w.go(Page::Keep);
    b.wait("Step 6 of 6");
    b.click("Skip backup");
    b.wait("Your headset is ready");
    assert!(b.h.state().root);
    assert!(b.h.state().worker.shown().busy.is_none());
    assert!(b.h.query_by_label_contains("Step 6").is_none());
}

#[test]
fn the_window_fits_the_free_screen() {
    assert_eq!(place(None), ([820.0, 680.0], None));
    assert_eq!(place(Some([0.0; 4])), ([820.0, 680.0], None), "nonsense changes nothing");
    // 1280 x 800, 1366 x 768 and full HD at 150 %, each with a taskbar; then a big one with it at the left.
    for free in [[0.0, 0.0, 1280.0, 752.0], [0.0, 0.0, 1366.0, 720.0], [0.0, 0.0, 1280.0, 672.0], [60.0, 0.0, 2560.0, 1440.0]] {
        let ([w, h], Some([x, y])) = place(Some(free)) else { panic!() };
        assert!(x >= free[0] && y >= free[1] && x + w + 16.0 <= free[2] && y + h + 40.0 <= free[3], "{free:?}");
        assert!(w == 820.0 && h >= 600.0);
    }
}

#[test]
fn round1_backup_tabs_and_contradictory_warning_suppressed() {
    let mut b = Bench::new("r1-backup-tabs");
    let dir = b.h.state().home.join("copies");
    std::fs::create_dir_all(&dir).unwrap();
    b.h.state_mut().folder = dir;
    // Entering without a headset defaults to Saved backups with no connection warning.
    b.click("Backup and restore");
    assert_eq!(b.h.state().backup_tab, BackupTab::Saved);
    b.wait("No backups here yet");
    assert!(b.h.query_by_label_contains("Connect your headset").is_none());
    // Connecting a headset later must NOT auto-switch the active tab.
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Headset connected");
    assert_eq!(b.h.state().backup_tab, BackupTab::Saved);
    // Interrupted restore defaults to Restore tab on entry.
    let home = b.h.state().home.clone();
    files::replace(&home.join("G0000M000000").join(backup::CUT_OFF), "").unwrap();
    b.click("Back");
    b.click("Backup and restore");
    assert_eq!(b.h.state().backup_tab, BackupTab::Restore);
    b.wait("Previous restore was interrupted");
    b.wait("Select the same backup below");
    files::replace(&home.join("G0000M000000").join(backup::CUT_OFF), "dir=\ncalibration=false\nin_use=true\n").unwrap();
    b.wait("More than one restore was cut off");
    // Unfinished unlock suppresses contradictory "Power on the headset" instructions on Back up.
    b.cable(|c| c.seen = vec![]);
    let _ = std::fs::remove_file(home.join("G0000M000000").join(backup::CUT_OFF));
    files::replace(&home.join("G0000M000000").join(files::UNFINISHED), "").unwrap();
    b.click("Back up");
    b.wait("Do not turn on this headset yet");
    assert!(b.h.query_by_label_contains("Power on the headset").is_none());
}

/// A running headset that trusts this computer: undone without a hand on the buttons.
#[test]
fn a_trusted_headset_needs_no_buttons() {
    const OFFER: &str = "Send it into recovery mode";
    let mut b = Bench::new("no-buttons");
    let before = b.headset.0.lock().unwrap().fake.disk.clone();
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: true });
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("Starting the headset");
    b.click("Home");
    let buttons = b.headset.0.lock().unwrap().fake.buttons;
    // One that does not trust us gets no such offer.
    let home = b.h.state().home.clone();
    About { trusts: false, ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| (c.silent, c.seen) = (true, one(Mode::Lumin, None)));
    b.h.state_mut().worker.start(Task::Undo(true));
    b.wait("Turn off the headset, then hold two buttons");
    assert!(b.h.query_by_label(OFFER).is_none());
    b.click("Stop");
    b.wait("Home");
    b.click("Home");
    // This one does. It does not go at the first time, which is no miss.
    b.cable(|c| c.seen = vec![]);
    b.wait("No headset connected");
    About { trusts: true, ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| {
        (c.silent, c.seen) = (false, one(Mode::Lumin, None));
        c.fake.trouble = vec![(c.fake.sessions, crate::tests::Trouble::Clings)];
    });
    // Seen anew, so that what is known of it is read again.
    b.wait_log("USB connected (Lumin)");
    b.h.state_mut().worker.start(Task::Undo(true));
    b.wait(OFFER);
    b.click(OFFER);
    b.wait_log("does not count as a missed attempt");
    b.wait(OFFER);
    b.click(OFFER);
    b.wait("Review changes");
    b.click("Apply changes");
    b.wait("Changes undone");
    let c = b.headset.0.lock().unwrap();
    assert_eq!(c.fake.buttons, buttons);
    assert!(c.fake.disk == before);
}

/// A headset that trusts this computer names its release, so nobody has to hold buttons for nothing.
#[test]
fn a_running_headset_of_another_release_is_refused_before_the_buttons() {
    let release = "ml/phaedrax_full/phaedra:0.98.36/A4D.220708.04/81:user/release-keys";
    let mut b = Bench::new("early-release");
    b.cable(|c| {
        c.release_override = Some(release.into());
        c.seen = one(Mode::Lumin, None);
    });
    b.wait("G0000M000000");
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
    b.wait("Only 0.98.35 is supported");
    b.wait("business edition");
    b.h.get_by_label("Save report…");
    assert!(b.h.query_by_label("Try again").is_none(), "it cannot help");
    let s = b.h.state().worker.shown();
    assert!(s.log.iter().all(|l| !l.text.contains("two buttons")) && s.log.iter().any(|l| l.text.contains(release)));
    let home = b.h.state().home.clone();
    assert_eq!(About::load(&home, "G0000M000000", "").release.as_deref(), Some(release), "for the report");
    // Something half done has to be finished all the same, and testers may compare the blocks.
    let mark = home.join("G0000M000000").join(files::UNFINISHED);
    std::fs::write(&mark, "").unwrap();
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
    b.wait("Turn off the headset");
    b.h.state_mut().worker.stop();
    b.wait("Do not turn on this headset yet");
    std::fs::remove_file(&mark).unwrap();
    b.h.state_mut().worker.set_allow_untested(true);
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
    b.wait("Turn off the headset");
    b.click("Stop");
    b.wait("Stopped");
}

/// A user pressed "Try again" four times while the headset waited in fastboot.
#[test]
fn a_failed_connection_shows_when_the_headset_is_not_running() {
    let mut b = Bench::new("connect-fastboot");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("G0000M000000");
    b.click("Manage apps");
    b.wait("Put the headset on");
    b.h.state_mut().root = true;
    b.cable(|c| c.no_root = true);
    b.click("I see the home menu");
    b.wait("Connected, but root access did not respond");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.pause(6.5);
    b.wait("Start the headset");
    assert!(b.h.query_by_label("Try again").is_none());
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Put the headset on");
    // Without a question in the headset the pairing help stays within reach.
    b.cable(|c| c.silent = true);
    b.click("I see the home menu");
    b.wait("No prompt in the headset?");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.wait("Headset in fastboot");
    b.pause(6.5);
    assert!(b.h.state().dark.is_some(), "it was seen");
    b.h.get_by_label("Enable auto-pair mode");
}

#[test]
fn round1_unsupported_os_blocks_setup_only() {
    let mut b = Bench::new("r1-unsupported-os");
    let home = b.h.state().home.clone();
    let dir = home.join("copies");
    std::fs::create_dir_all(&dir).unwrap();
    b.h.state_mut().folder = dir;
    About { trusts: true, release: Some("0.98.20".into()), ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| {
        c.release_override = Some("ml/phaedra_full/phaedra:0.98.20/A4C.220101.01/1:user/release-keys".into());
        c.seen = one(Mode::Lumin, None);
    });
    b.wait("Unsupported Lumin OS version");
    // Setup is disabled, while offline Saved backups and Help reports stay reachable.
    b.click("Set up headset");
    assert_eq!(b.h.state().page, Page::Start);
    b.click("Backup and restore");
    b.click("Saved backups");
    b.wait("No backups here yet");
    b.click("Back");
    b.click("Help and recovery");
    b.wait("Save diagnostic report…");
    b.h.get_by_label("Developer tools");
    // Enabling the hidden experimental firmware toggle in Developer tools unlocks Home setup for testers.
    b.click("Developer tools");
    b.wait("Experimental firmware testing");
    b.allow_untested();
    b.h.state_mut().tools = false;
    b.click("Back");
    b.wait("Untested Lumin OS version (experimental mode)");
    b.picture();
    b.click("Set up headset");
    b.wait("Prepare your headset");
}

#[test]
fn round1_apps_drop_notice_and_remove_cancel() {
    let mut b = Bench::new("r1-apps-dnd");
    let home = b.h.state().home.clone();
    About { trusts: true, ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("This headset is already set up");
    b.click("Manage apps");
    b.wait("Drop .mpk files here to install");
    b.wait("com.magicleap.dcapairing");
    b.wait("Required for root access");
    // Install a removable app (com.magicleap.dcapairing is the root channel and cannot be removed).
    b.click("Install Desk Timer (test app)");
    b.wait("com.local.desktimer");
    // Non-.mpk files show a clear amber warning.
    let s = b.h.state().worker.shown();
    b.h.state_mut().enqueue_mpks(vec![PathBuf::from("/tmp/notes.txt")], &s);
    b.h.run_steps(4);
    b.wait("Notice:");
    b.wait("notes.txt");
    // Remove confirmation offers explicit Cancel button (com.local.desktimer sorts first).
    b.click_nth("Remove…", 0);
    b.h.run_steps(4);
    b.wait("Remove this app?");
    b.picture();
    b.click("Cancel");
    b.h.run_steps(4);
    assert!(b.h.query_by_label("Remove this app?").is_none());
    // Pressing Escape also disarms Remove.
    b.click_nth("Remove…", 0);
    b.h.run_steps(4);
    b.wait("Remove this app?");
    b.h.key_press(egui::Key::Escape);
    b.h.run_steps(4);
    assert!(b.h.query_by_label("Remove this app?").is_none());
}

#[test]
fn round1_double_click_guard_blocks_early_confirm() {
    let mut b = Bench::with_dt("r1-dblclick", 0.05);
    let home = b.h.state().home.clone();
    let dir = home.join("copies");
    std::fs::create_dir_all(&dir).unwrap();
    b.h.state_mut().folder = dir.clone();
    About { trusts: true, ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("This headset is already set up");
    // Saved backups: Delete… -> immediate Delete permanently (< 0.8 s) is ignored; after 0.8 s it deletes.
    b.click("Backup and restore");
    b.wait("Headset G0000M000000");
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.click("Saved backups");
    b.wait("1 backup, ");
    b.h.get_all_by_label("Delete…").next().unwrap().scroll_to_me();
    b.h.run_steps(4);
    b.h.get_all_by_label("Delete…").next().unwrap().click();
    b.h.step();
    b.h.step();
    b.h.get_by_label("Delete permanently").scroll_to_me();
    b.h.run_steps(2);
    b.h.get_by_label("Delete permanently").click();
    b.h.step();
    assert!(b.h.state().delete.is_some(), "delete within 0.8 s must be ignored");
    assert_eq!(backup::list(&dir).len(), 1);
    b.h.run_steps(18);
    b.click("Delete permanently");
    b.wait("No backups here yet");
    assert!(backup::list(&dir).is_empty());
}

#[test]
fn round2_hold_timer_and_live_output_console() {
    let mut b = Bench::new("r2-timer-console");
    set_up(&mut b, false);
    b.cable(|c| c.seen = vec![]);
    b.wait("Hold two buttons on the Lightpack");
    // Session log console is hidden by default and expands on click.
    assert!(b.h.query_by_label("Session log").is_none());
    b.click("Show session log");
    b.wait("Session log");
    b.wait("Headset setup started");
    b.paper.0.lock().unwrap().forgets = true;
    b.click("Copy");
    b.wait("Could not copy");
    b.paper.0.lock().unwrap().forgets = false;
    b.click("Copy");
    b.wait("Copied");
    assert!(b.paper.0.lock().unwrap().text.contains("Headset setup started"));
    // Optional 15-second hold timer counts down and cues release.
    // First it leaves time to put the mouse down (issue #2).
    b.click("Start 15s hold timer");
    b.wait("Start holding both buttons in 3…");
    b.picture();
    // Not while the words change: that moves the button away from the click.
    b.wait("Keep holding…");
    b.click("Reset");
    b.click("Start 15s hold timer");
    b.pause(1.5);
    b.wait("Start holding both buttons in");
    assert!(b.h.query_by_label_contains("Keep holding…").is_none());
    b.pause(1.6);
    b.wait("Now! Hold both buttons…");
    b.pause(2.0);
    b.wait("Keep holding…");
    b.picture();
    b.pause(13.5);
    b.wait("15 seconds! Let go of both buttons now.");
    b.picture();
    b.click("Hide session log");
    b.h.run_steps(4);
    assert!(b.h.query_by_label("Session log").is_none());
    // The next try begins without the old timer.
    b.click("Stop");
    b.wait("Stopped");
    assert!(b.h.state().hold_timer.is_none());
}

#[test]
fn round1_close_guard_and_error_report_button() {
    let mut b = connected("r1-close-guard");
    b.cable(|c| c.hold = true);
    b.click("Back up now");
    b.wait("Connecting");
    // Simulate blocked close during cancellable work.
    b.h.state_mut().close_blocked = true;
    b.h.run_steps(4);
    b.wait("Operation still in progress");
    b.h.get_by_label("Keep going");
    b.picture();
    b.click("Stop safely");
    b.wait("Stopping safely");
    b.cable(|c| c.hold = false);
    b.wait("Stopped");
    assert!(!b.h.state().close_blocked);
    // Error screens expose 1-click Save report…
    b.cable(|c| {
        c.seen = one(Mode::Fastboot, None);
        c.fake.disk.values_mut().for_each(|p| p[0] ^= 1);
    });
    b.h.state_mut().worker.start(Task::Status);
    b.wait("Headset check failed");
    b.h.get_by_label("Save report…");
}

#[test]
fn round3_wrong_headset_restart_blocked() {
    let mut b = connected("r3-wrong-restart");
    // 1. Take a backup of headset A, mutate a file on A, and restore A so the Restart button appears.
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.cable(|c| c.files.set("data/app/state", "level 1"));
    b.click("Restore");
    b.wait("UTC: data and calibration");
    b.click("UTC: data and calibration");
    b.click("Compare with headset");
    b.wait("Review files to restore");
    b.click("Restore files");
    b.wait("Restored");
    b.h.get_by_label("Restart the headset");
    // 2. Swap to headset B before clicking Restart -> Restart must disable and warn.
    b.cable(|c| {
        let mut s = one(Mode::Lumin, None);
        s[0].serial = "G0000M000001".into();
        c.seen = s;
    });
    b.wait("Reconnect headset to restart:");
    assert!(b.h.get_by_label("Restart the headset").accesskit_node().is_disabled());
    // 3. Even a direct Task::Restart for headset A must fail on B and never restart B.
    b.h.state_mut().worker.start(Task::Restart("G0000M000000".into()));
    b.wait("The headset changed");
    assert!(b.headset.0.lock().unwrap().restarts.is_empty(), "headset B must never be restarted");
}

#[test]
fn round3_stale_apps_cleared_on_disconnect_and_swap() {
    let mut b = Bench::new("r3-stale-apps");
    let home = b.h.state().home.clone();
    About { trusts: true, ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("This headset is already set up");
    b.click("Manage apps");
    b.wait("com.magicleap.dcapairing");
    b.idle();
    b.click("Install Desk Timer (test app)");
    b.wait("com.local.desktimer");
    // Disconnect: stale app list clears immediately and banner shows.
    b.cable(|c| c.seen = vec![]);
    b.wait("No headset connected:");
    assert!(b.h.state().worker.shown().apps.is_empty());
    // Reconnect a different headset B: an uninstall targeted at A is rejected.
    b.cable(|c| {
        let mut s = one(Mode::Lumin, None);
        s[0].serial = "G0000M000001".into();
        c.seen = s;
    });
    b.wait("G0000M000001");
    b.h.state_mut().worker.start(Task::Uninstall { app: "com.local.desktimer".into(), serial: "G0000M000000".into() });
    b.wait("The headset changed");
}

#[test]
fn round3_apps_overwrite_confirmation() {
    let mut b = Bench::new("r3-overwrite");
    let home = b.h.state().home.clone();
    About { trusts: true, ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("This headset is already set up");
    b.click("Manage apps");
    b.wait("com.magicleap.dcapairing");
    b.idle();
    b.click("Install Desk Timer (test app)");
    b.wait("com.local.desktimer");
    b.idle();
    // Drop Desk Timer .mpk again while com.local.desktimer is already installed.
    let mpk = home.join("desktimer.mpk");
    std::fs::write(&mpk, crate::lumin::first_app().unwrap()).unwrap();
    let s = b.h.state().worker.shown();
    b.h.state_mut().enqueue_mpks(vec![mpk.clone()], &s);
    b.h.run_steps(4);
    b.wait("Replace installed app?");
    b.wait("is already installed on this headset");
    b.picture();
    // Cancel leaves the app untouched and clears the confirmation.
    b.click("Cancel");
    b.h.run_steps(4);
    assert!(b.h.query_by_label("Replace installed app?").is_none());
    // Dropping again and choosing Replace app proceeds with installation.
    let s = b.h.state().worker.shown();
    b.h.state_mut().enqueue_mpks(vec![mpk], &s);
    b.h.run_steps(4);
    b.wait("Replace installed app?");
    b.click("Replace app");
    b.wait("with another signature");
}

#[test]
fn round3_nav_double_click_guard_blocks_passthrough() {
    let mut b = Bench::with_dt("r3-nav-guard", 0.05);
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Headset connected");
    b.click("Set up headset");
    b.wait("Prepare your headset");
    b.h.run_steps(10); // pass initial 0.45 s guard on Step 1
    b.click("I own this headset");
    b.click("I allow root access");
    b.click("Continue");
    b.wait("Turn on the headset and plug it in");
    // Immediately after navigating to Step 2 (< 0.45 s), "Headset is ready" is disabled so a double-click cannot skip Step 2.
    assert!(b.h.get_by_label("Headset is ready").accesskit_node().is_disabled());
    b.h.get_by_label("Headset is ready").click();
    b.h.step();
    assert!(b.h.state().worker.shown().busy.is_none(), "double-click on Continue must not trigger Headset is ready");
    // After the 0.45 s cooldown passes, clicking Headset is ready starts setup normally.
    b.h.run_steps(12);
    assert!(!b.h.get_by_label("Headset is ready").accesskit_node().is_disabled());
    b.click("Headset is ready");
    b.wait("Turn off the headset, then hold two buttons");
    b.h.run_steps(12); // pass 0.45 s guard on Stop button
    b.click("Stop");
    b.wait("Stopped");
}

#[test]
fn round3_step1_and_backup_fit_without_clipping() {
    let mut b = Bench::new("r3-layout");
    let small = std::env::var("ML1_WINDOW").is_ok_and(|v| v == "small");
    let (win_w, win_h) = if small { (600.0, 500.0) } else { (820.0, 680.0) };
    b.click("Set up headset");
    b.wait("Prepare your headset");
    b.picture();
    for label in ["I own this headset", "I allow root access", "Unlock only"] {
        let r = b.h.get_by_label_contains(label).rect();
        assert!(r.max.x <= win_w, "{label} clipped horizontally: {r:?} > {win_w}");
        if !small {
            assert!(r.max.y <= win_h - 56.0, "{label} fell below fold at 820x680: {r:?}");
        }
    }
    // Backup and restore: Back up now is in the fixed nav bar and visible above the fold at BOTH sizes.
    b.click("Back");
    b.click("Backup and restore");
    b.click("Back up");
    b.h.run_steps(4);
    b.picture();
    let btn = b.h.get_by_label("Back up now").rect();
    assert!(btn.max.y <= win_h && btn.max.x <= win_w, "Back up now off-screen: {btn:?}");
}

#[test]
fn round3_cancellability_and_driver_help_stop_visible() {
    // 1. Exact cancellability matrix (unlock session, restore phases, non-polling tasks).
    let mut s = Shown::default();
    s.busy = Some(Task::Unlock { setup: true, root: true });
    s.agreed = true;
    s.step = Some(Step::Need(Need::Fastboot));
    assert!(cancellable(&s), "waiting for buttons after a miss must stay cancellable even if agreed=true");
    s.step = Some(Step::Session(crate::usb::Progress::Running(1), true));
    assert!(!cancellable(&s), "active write session must not be cancellable");
    s.step = Some(Step::Session(crate::usb::Progress::Opening(0.5), false));
    assert!(cancellable(&s), "read-only session stays cancellable");

    let dummy = Saved { dir: PathBuf::new(), serial: "G0000M000000".into(), name: String::new(), made: 0, release: String::new(), before: false, files: true, images: String::new() };
    s.busy = Some(Task::Restore { from: Box::new(dummy.clone()), what: What { calibration: false, in_use: false }, keep: PathBuf::new() });
    s.agreed = true;
    s.now = Some(words::Now { title: "Preparing the files".into(), text: String::new(), done: None, pace: None });
    assert!(cancellable(&s), "restore preparation is cancellable");
    s.now = Some(words::Now { title: "Putting the files in their places".into(), text: String::new(), done: None, pace: None });
    assert!(!cancellable(&s), "restore rename phase must not be cancellable");
    s.now = Some(words::Now { title: "Comparing once more".into(), text: String::new(), done: None, pace: None });
    assert!(!cancellable(&s), "restore final verify must not be cancellable");

    s.busy = Some(Task::Delete(Box::new(dummy)));
    assert!(!cancellable(&s), "non-polling Delete task must not offer Stop safely");
    s.busy = Some(Task::Install { path: PathBuf::new(), serial: String::new() });
    assert!(!cancellable(&s), "non-polling Install task must not offer Stop safely");

    // 2. Step::Need(Need::Help(Trouble::Driver)) keeps Stop and Show session log reachable.
    let mut b = Bench::new("r3-driver-stop");
    b.cable(|c| c.seen = one(Mode::Fastboot, Some(Trouble::Driver)));
    b.h.state_mut().worker.start(Task::Unlock { setup: true, root: false });
    b.wait("Windows USB driver needed");
    b.h.get_by_label("Stop");
    b.h.get_by_label("Show session log");
    b.click("Stop");
    b.wait("Stopped");
}

#[test]
fn round3_restarting_banner_clears_when_headset_returns() {
    let mut b = connected("r3-restart-clear");
    b.click("Back up now");
    b.wait("Backed up");
    b.click("Back");
    b.cable(|c| c.files.set("data/app/state", "level 1"));
    b.click("Restore");
    b.wait("UTC: data and calibration");
    b.click("UTC: data and calibration");
    b.click("Compare with headset");
    b.wait("Review files to restore");
    b.click("Restore files");
    b.wait("Restored");
    b.click("Restart the headset");
    b.wait("The headset is restarting");
    // Wait for USB to register the headset leaving during reboot, then bring it back online.
    b.wait("No headset connected");
    b.cable(|c| c.seen = one(Mode::Lumin, None));
    b.wait("Headset connected");
    b.h.run_steps(4);
    assert!(b.h.query_by_label_contains("The headset is restarting").is_none());
}

#[test]
fn experimental_check_compares_blocks_when_build_prop_missing() {
    let mut b = Bench::new("exp-missing-bp");
    let home = b.h.state().home.clone();
    About { trusts: true, release: Some("ml/phaedra_full/phaedra:0.98.20/A4C.220101.01/1:user/release-keys".into()), ..About::load(&home, "G0000M000000", "") }.save(&home);
    b.cable(|c| {
        c.release_override = Some("ml/phaedra_full/phaedra:0.98.20/A4C.220101.01/1:user/release-keys".into());
        c.seen = one(Mode::Lumin, None);
        // Move/wipe BUILD_PROP and alter two patch blocks so comparison must report both.
        c.fake.disk.insert(crate::capture::Slot::A.first() + crate::table::BUILD_PROP[0], [0; crate::BS]);
        c.fake.disk.insert(crate::capture::Slot::A.first() + crate::table::BUILD_PROP[1], [0; crate::BS]);
        let t = Table::load();
        c.fake.disk.get_mut(&(crate::capture::Slot::A.first() + t.0[0].block)).unwrap()[0] ^= 0xff;
        c.fake.disk.get_mut(&(crate::capture::Slot::A.first() + t.0[1].block)).unwrap()[0] ^= 0xff;
    });
    b.wait("Unsupported Lumin OS version");
    b.wait("(unsupported release)");
    b.click("Help and recovery");
    b.click("Developer tools");
    b.wait("Experimental firmware testing");
    b.allow_untested();
    b.h.state_mut().tools = false;
    b.wait("(untested release)");
    b.cable(|c| c.seen = one(Mode::Fastboot, None));
    b.click("Check the headset");
    b.wait("Headset check failed");
    b.wait("2 of 15 blocks (13 matched)");
    assert_eq!(b.headset.0.lock().unwrap().fake.changes, 0);
}

#[test]
fn footer_shows_github_version_and_update_indicator() {
    let mut b = Bench::new("footer-release");
    b.h.run_steps(4);
    b.h.get_by_label(&format!("GitHub v{}", env!("CARGO_PKG_VERSION")));
    b.picture();
    *b.h.state().latest_release.lock().unwrap() = Some(crate::release::Release::from_version((9, 9, 9)));
    b.h.run_steps(4);
    b.h.get_by_label("New release v9.9.9 available on GitHub");
    b.picture();
}

#[test]
fn footer_agent_and_update_badge_never_overlap_log_at_600px() {
    let (table, disk) = invented();
    let home = std::env::temp_dir().join(format!("ml1-window-{}-footer-600", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    crate::tests::own_home();
    let _guard = Folder(home.clone());
    let fake = Fake::new(disk);
    let headset = Headset2(Arc::new(Mutex::new(Cabled { fake, seen: vec![], hold: false, silent: false, asked: 0, swap: false, files: Default::default(), no_root: false, helped: false, offered: 0, sleeps: false, freeze: false, release_override: None, restarts: vec![], refused: false })));
    let apps = Home(vec!["com.magicleap.dcapairing".into()], headset.clone());
    let ctx = egui::Context::default();
    let w = Window::new(&ctx, Box::new(headset), Box::new(apps), table, home.clone(), Clip::new(Ok(Box::new(Paper::default()))));
    *w.latest_release.lock().unwrap() = Some(crate::release::Release::from_version((9, 9, 9)));
    let mut h = Harness::builder()
        .with_size([600.0, 500.0])
        .with_step_dt(0.25)
        .with_context_setup(slate::install)
        .with_pixels_per_point(1.5)
        .with_wait_for_pending_images(false)
        .build_ui_state(|ui, w: &mut Window| w.show(ui), w);
    let long_what = "running a very long diagnostic inspection command on the headset";
    let _turn = crate::turn::take(&home, &crate::turn::Who::Agent("LongAgentName".into()), long_what, Duration::ZERO, &mut |_| true).unwrap();
    for _ in 0..40 {
        h.step();
        if h.query_by_label_contains("LongAgentName").is_some() {
            break;
        }
        sleep(Duration::from_millis(25));
    }
    let log_rect = h.get_by_label("Log").rect();
    let agent_rect = h.get_by_label_contains("LongAgentName").rect();
    let github_rect = h.get_by_label("New release v9.9.9 available on GitHub").rect();
    assert!(agent_rect.left() >= log_rect.right(), "agent {agent_rect:?} overlaps Log {log_rect:?}");
    assert!(github_rect.left() >= agent_rect.right(), "github {github_rect:?} overlaps agent {agent_rect:?}");
}

#[test]
fn an_address_that_no_browser_opens_is_copied_and_said() {
    let mut b = Bench::new("address");
    let url = release::RELEASES_URL;
    *b.h.state().unopened.lock().unwrap() = Some(url.into());
    b.wait("No browser opened. Address copied");
    assert_eq!(b.paper.0.lock().unwrap().text, url);
    b.paper.0.lock().unwrap().forgets = true;
    *b.h.state().unopened.lock().unwrap() = Some(format!("{url}/new"));
    b.wait(&format!("No browser opened. The address: {url}/new"));
}

/// Somebody whose release does not fit, from the refusal to the file that helps with a port.
#[test]
fn a_refused_headset_offers_to_collect_files() {
    let mut b = Bench::new("collect");
    let dir = b.h.state().home.join("copies");
    std::fs::create_dir_all(&dir).unwrap();
    b.h.state_mut().folder = dir.clone();
    b.cable(|c| {
        let first = crate::capture::Slot::A.first();
        let page = c.fake.disk.get_mut(&(first + crate::table::BUILD_PROP[0])).unwrap();
        let at = page.windows(4).position(|w| w == b"/A4C").unwrap();
        page[at + 3] = b'D';
        for n in crate::collect::likely() {
            c.fake.disk.entry(first + n).or_insert([0; crate::BS]);
        }
        c.seen = one(Mode::Fastboot, None);
    });
    b.click("Help and recovery");
    b.wait("Another Lumin OS version than 0.98.35?");
    b.click("Check the headset");
    b.wait("Headset check failed");
    b.wait("Collect files…");
    b.cable(|c| (c.seen, c.fake.waits) = (one(Mode::Fastboot, None), 0));
    b.click("Collect files…");
    b.wait("Nothing was changed. Saved as");
    b.h.get_by_label("Open folder");
    let files: Vec<_> = std::fs::read_dir(crate::collect::place(&dir)).unwrap().map(|f| f.unwrap().file_name()).collect();
    assert_eq!(files, ["phydre-files-0.98.35-A4D.220708.01.zip"]);
    assert_eq!(b.headset.0.lock().unwrap().fake.changes, 0);
}
