//! What we do with a headset whose Lumin runs: the same for the window and the command line.
use crate::{engine::STOPPED, files, mldb::{self, Device}, usb::{Headset, Mode, Usb}, Res};
use ml1_mpk::{check::{self, App, Level}, roots, sign::{self, Identity}, x509};
use std::{fs, io::Cursor, path::Path, sync::Mutex, time::{Duration, Instant}};

pub trait Lumin: Send {
    /// Makes sure that the headset trusts this computer. The person wearing it may have to agree.
    fn pair(&mut self) -> Res<()>;
    /// The same before the unlock, without waiting for a person: during its own first setup the
    /// headset should trust a computer on the cable without a question.
    fn offer(&mut self) -> Res<()>;
    fn packages(&mut self) -> Res<String>;
    fn battery(&mut self) -> Res<String>;
    fn release(&mut self) -> Res<String>;
    fn log(&mut self) -> Res<String>;
    fn launch(&mut self, app: &str) -> Res<String>;
    /// The headset's own list of running apps.
    fn running(&mut self) -> Res<String>;
    fn stop(&mut self, app: &str) -> Res<String>;
    fn uninstall(&mut self, app: &str) -> Res<String>;
    fn install(&mut self, package: &[u8], update: bool, sent: &mut dyn FnMut(u64)) -> Res<String>;
    /// Whether the root shell ever answered on this headset. Quick.
    fn had_root(&mut self) -> bool;
    /// Whether the root shell answers now. It looks every ten seconds, and an answer took up to
    /// twelve: with less patience a finished headset looks like a new one.
    fn has_root(&mut self) -> bool {
        self.had_root() && self.root("id", 16).is_ok_and(|t| t.contains("uid=0"))
    }
    fn root(&mut self, command: &str, seconds: u64) -> Res<String>;
    /// The serial number of the one headset that runs on the cable.
    fn serial(&mut self) -> Res<String>;
    /// Reads a file that the root shell left beside its answers.
    fn pull(&mut self, name: &str) -> Res<Vec<u8>>;
    /// Leaves a file for the root shell.
    fn push(&mut self, data: &[u8], name: &str) -> Res<()>;
    fn restart(&mut self) -> Res<()>;
}

/// The headset on the cable. Signs on anew for each action.
pub struct Cable;

impl Cable {
    /// Whether the running headset knows this computer already. Nothing appears in the headset.
    pub fn trusts(&self) -> bool {
        self.device().is_ok()
    }
    fn device(&self) -> Res<Device<mldb::usb::Usb>> {
        static LAST: Mutex<usize> = Mutex::new(0);
        let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Device::new(mldb::first_accepted(&mldb::known_keys(), &mut last, mldb::usb::connect)?))
    }
}

impl Lumin for Cable {
    fn pair(&mut self) -> Res<()> {
        if self.device().is_ok() {
            return Ok(());
        }
        Ok(mldb::pair(&mldb::key(&mldb::key_path(), true)?, 90_000)?)
    }
    fn offer(&mut self) -> Res<()> {
        if self.device().is_ok() {
            return Ok(());
        }
        Ok(mldb::pair(&mldb::key(&mldb::key_path(), true)?, 8_000)?)
    }
    fn packages(&mut self) -> Res<String> {
        Ok(self.device()?.packages()?)
    }
    fn battery(&mut self) -> Res<String> {
        Ok(self.device()?.battery()?)
    }
    fn release(&mut self) -> Res<String> {
        Ok(self.device()?.release()?)
    }
    fn log(&mut self) -> Res<String> {
        Ok(self.device()?.log()?)
    }
    fn launch(&mut self, app: &str) -> Res<String> {
        Ok(self.device()?.launch(app)?)
    }
    fn running(&mut self) -> Res<String> {
        Ok(self.device()?.running()?)
    }
    fn stop(&mut self, app: &str) -> Res<String> {
        Ok(self.device()?.stop(app)?)
    }
    fn uninstall(&mut self, app: &str) -> Res<String> {
        Ok(self.device()?.uninstall(app)?)
    }
    fn install(&mut self, package: &[u8], update: bool, sent: &mut dyn FnMut(u64)) -> Res<String> {
        Ok(self.device()?.install(&mut Cursor::new(package), update, sent)?)
    }
    fn had_root(&mut self) -> bool {
        self.device().is_ok_and(|mut d| d.had_root())
    }
    fn root(&mut self, command: &str, seconds: u64) -> Res<String> {
        Ok(self.device()?.root(command, seconds)?)
    }
    fn serial(&mut self) -> Res<String> {
        let seen = Usb::default().seen()?;
        if let Some(t) = seen.iter().find_map(|s| s.trouble) {
            return Err(crate::words::need(crate::engine::Need::Help(t)).0.into());
        }
        let mut all = seen.into_iter().filter(|s| s.mode == Mode::Lumin && !s.serial.is_empty());
        match (all.next(), all.next()) {
            (Some(one), None) => Ok(one.serial),
            (None, _) => Err(crate::driver::missing().unwrap_or("no headset connected".into())),
            _ => Err("connect only one headset".into()),
        }
    }
    fn pull(&mut self, name: &str) -> Res<Vec<u8>> {
        Ok(self.device()?.answer_file(name)?)
    }
    fn push(&mut self, data: &[u8], name: &str) -> Res<()> {
        Ok(self.device()?.leave_file(data, name)?)
    }
    fn restart(&mut self) -> Res<()> {
        Ok(self.device()?.restart()?)
    }
}

/// The names in the headset's list of apps.
pub fn names(list: &str) -> Vec<String> {
    let mut all: Vec<String> = list
        .lines()
        .filter_map(|l| l.split_whitespace().next())
        .filter(|w| w.contains('.') && w.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_')))
        .map(str::to_string)
        .collect();
    all.sort();
    all.dedup();
    all
}

/// What the headset says to everything while the pairing help is on.
const IN_SETUP: &str = "Must complete first-time device setup";
/// Paired, but nothing else works before the pairing help is off.
pub const HELP_ON: &str = "paired, but Temporary auto-pair mode is still turned on. Turn it off before installing apps or using root access";

/// Pairs and, if wanted, proves the root shell. Says what it is doing. `stopped` counts while it waits for root.
pub fn finish(l: &mut dyn Lumin, root: bool, say: &mut dyn FnMut(&str), stopped: &dyn Fn() -> bool) -> Res<()> {
    say("Asking the headset to trust this computer. Put the headset on and accept the prompt if it appears.");
    let r = l.pair();
    if stopped() {
        return Err(STOPPED.into());
    }
    r?;
    // Only what answers counts. The refusal during a setup is readable here, not in an upload.
    match l.packages() {
        Err(e) if e.contains(IN_SETUP) => return Err(HELP_ON.into()),
        r if !root => return r.map(drop),
        _ => {}
    }
    say("Paired. Checking root access.");
    let start = Instant::now();
    let pause = &mut || {
        // In short pieces, so that a stop does not wait.
        (0..25).take_while(|_| !stopped()).for_each(|_| std::thread::sleep(Duration::from_millis(if cfg!(test) { 0 } else { 200 })));
        if cfg!(test) { Duration::from_secs(120) } else { start.elapsed() }
    };
    let last = match until_root(l, say, stopped, pause) {
        Ok(()) => return Ok(()),
        Err(e) if e == STOPPED => return Err(e),
        Err(e) => e,
    };
    Err(format!("paired and ready for apps, but root access did not respond ({last}). Right after startup this can take up to 2 minutes: keep the headset awake and try again. If it still does not respond, restart the headset once and try again"))
}

/// Right after a start the headset is busy, and the channel starts late. So three tries, and more until
/// two minutes are over: the headset can also refuse within a moment, and then three were over after 16
/// seconds (a user's headset, 2026-12-31). `pause` waits and says how long it all took so far.
fn until_root(l: &mut dyn Lumin, say: &mut dyn FnMut(&str), stopped: &dyn Fn() -> bool, pause: &mut dyn FnMut() -> Duration) -> Res<()> {
    let mut cable = 0;
    for tries in 1.. {
        if stopped() {
            return Err(STOPPED.into());
        }
        let why = match l.root("id", 45) {
            Ok(t) if t.contains("uid=0") => return Ok(()),
            Ok(t) => format!("the headset answered: {}", t.trim()),
            Err(e) => e,
        };
        cable += u32::from(why.starts_with("USB: "));
        // Waiting helps against none of these. Other trouble on the cable is often over at once.
        if why == mldb::NOT_OURS || why == mldb::ONLY_ONE || why.starts_with("USB: ") && (cable >= 3 || mldb::away(&why)) {
            return Err(why);
        }
        if tries == 1 {
            say("Root access is not responding yet. Right after startup this can take up to 2 minutes. Trying again.");
        }
        if pause() >= Duration::from_secs(120) && tries >= 3 {
            return Err(why);
        }
    }
    unreachable!()
}

/// The kernel's list of certificates, once taken from a headset's backup. Not needed.
pub fn known_roots() -> Vec<x509::Cert> {
    fs::read(files::config().join(roots::NAME)).ok().and_then(|d| x509::cert_list(&d).ok()).unwrap_or_default()
}

/// Our own signature for script apps. Made once; updates of an app need the same one.
pub fn identity() -> Res<Identity> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    if let Ok(i) = Identity::usual() {
        return Ok(i);
    }
    // Certificate and key in one file, so that they always belong together.
    let file = files::config().join("app-signing.pem");
    if !file.exists() {
        let (c, k) = Identity::create("ML1 app developer").map_err(|e| e.to_string())?;
        let new = file.with_extension("new");
        let _ = fs::remove_file(&new);
        fs::create_dir_all(files::config())
            .and_then(|_| files::private(&new))
            .and_then(|mut f| std::io::Write::write_all(&mut f, (c + &k).as_bytes()))
            .and_then(|_| fs::rename(&new, &file))
            .map_err(|e| format!("cannot keep the signing key: {e}"))?;
    }
    Identity::load(&file, &file).map_err(|e| e.to_string())
}

/// A package that the headset will take, and what it is.
#[derive(Debug)]
pub struct Ready {
    pub data: Vec<u8>,
    pub package: String,
    pub title: String,
    pub version: String,
    pub signed_here: bool,
    /// The headset asks its wearer whether to trust this developer, if it does not know them yet.
    pub asks_for: Option<String>,
}

/// Checks a package. A script app without a good signature gets ours; a native app must stay as
/// it was published.
pub fn prepare(data: Vec<u8>) -> Res<Ready> {
    let roots = known_roots();
    let text = |e: ml1_mpk::Error| format!("this is not an app the headset would take: {e}");
    let mut data = data;
    let mut r = check::check(&data, &roots).map_err(text)?;
    let mut signed_here = false;
    if !r.good() && r.app == App::Script {
        data = sign::sign(&data, &identity()?).map_err(text)?;
        r = check::check(&data, &roots).map_err(text)?;
        signed_here = true;
    }
    if !r.good() {
        let why: Vec<String> = r.lines.into_iter().filter(|l| l.0 == Level::Bad).map(|l| l.1).collect();
        return Err(format!("the headset would not run this app: {}", why.join("; ")));
    }
    Ok(Ready { data, package: r.manifest.package, title: r.manifest.title, version: r.manifest.version, signed_here, asks_for: r.asks_for })
}

/// Everything from a file on this computer to an app in the headset. `sent` gets 0 to 1.
pub fn install(l: &mut dyn Lumin, data: Vec<u8>, sent: &mut dyn FnMut(f32)) -> Res<Ready> {
    let r = prepare(data)?;
    let update = names(&l.packages()?).contains(&r.package);
    let size = r.data.len().max(1) as f32;
    // Only then there is a question that can stay without an answer. A log that cannot be read says nothing.
    let before = if r.asks_for.is_some() { l.log().ok().map(|t| last_unanswered(&t)) } else { None };
    l.install(&r.data, update, &mut |n| sent(n as f32 / size)).map_err(|e| refused(&r.title, e))?;
    // Its list may take a moment.
    let mut there = false;
    for wait in [0, 2, 5] {
        pause(wait);
        there = names(&l.packages()?).contains(&r.package);
        if there {
            break;
        }
    }
    if !there {
        return Err(format!("the headset took {}, but it is not in its list of apps. Look at the list again in a minute; if it stays away, restart the headset and install it once more", r.title));
    }
    if let (Some(who), Some(before)) = (&r.asks_for, before) {
        let after = l.log().ok().and_then(|t| last_unanswered(&t));
        if after.is_some() && after != before {
            return Err(unanswered(&r.title, who));
        }
    }
    Ok(r)
}

fn pause(seconds: u64) {
    if !cfg!(test) {
        std::thread::sleep(Duration::from_secs(seconds));
    }
}

/// The headset's own words when nobody answered its question about an app's developer. It installs
/// the app all the same and says "Success", but the kernel then refuses to run it. The line begins
/// with its time, so a new one differs from an old one.
fn last_unanswered(log: &str) -> Option<String> {
    log.lines().rfind(|l| l.contains("No user input received for install certificate dialog")).map(str::to_string)
}

fn unanswered(title: &str, who: &str) -> String {
    format!("{title} is on the headset, but it most likely cannot start: the headset noted that nobody answered its question whether to trust {who}. Put the headset on and try to start it. If it closes at once, remove it from the list of apps, install it again while you wear the headset, and accept the question. What it had saved is lost with a removal")
}

/// Starts an app and looks whether it stays. The headset says "Success" also for one that its
/// kernel refuses a moment later.
pub fn start(l: &mut dyn Lumin, app: &str) -> Res<String> {
    let said = l.launch(app)?;
    for seconds in [2, 3] {
        pause(seconds);
        // Without its list nobody can tell. Then its "Success" has to do.
        match l.running() {
            Ok(t) if t.contains("PID") && t.contains("Package") => {
                if t.lines().any(|line| line.split_whitespace().any(|w| w == app)) {
                    return Ok(said);
                }
            }
            _ => return Ok(said),
        }
    }
    Err(format!("the headset started {app}, but a few seconds later it was not running. It may have ended at once, or just finished what it does: look into the headset. A new app of another developer ends at once if nobody answered the question whether to trust that developer. Then remove it, which deletes what it had saved, and install it again while you wear the headset"))
}

/// What the headset's own words mean for somebody who moved to another computer.
fn refused(title: &str, e: String) -> String {
    if !e.contains("different than the one installed") {
        return e;
    }
    format!("{title} is on the headset already, with another signature. That happens when it came from another computer. Remove it in the list of apps, then install it again. What it had saved is lost with it. The headset said: {e}")
}

pub fn read(path: &Path) -> Res<Vec<u8>> {
    fs::read(path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The package name of the app that comes with this tool.
pub const FIRST: &str = "com.local.desktimer";
const FIRST_APP: [(&str, &str); 4] = [
    ("manifest.xml", include_str!("../apps/desk-timer/manifest.xml")),
    ("bin/index.js", include_str!("../apps/desk-timer/bin/index.js")),
    ("bin/main.js", include_str!("../apps/desk-timer/bin/main.js")),
    ("bin/countdown.js", include_str!("../apps/desk-timer/bin/countdown.js")),
];

/// The small app that comes with this tool, to see whether everything works.
pub fn first_app() -> Res<Vec<u8>> {
    sign::pack_files(FIRST_APP.map(|(n, d)| (n.to_string(), d.into())).into()).map_err(|e| e.to_string())
}

/// A folder with the same app under a new name, to begin an app of one's own.
pub fn new_app(folder: &Path) -> Res<String> {
    let title = folder.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let id: String = title.to_lowercase().chars().filter(char::is_ascii_alphanumeric).collect();
    if !id.starts_with(|c: char| c.is_ascii_alphabetic()) || !title.bytes().all(|b| b.is_ascii_alphanumeric() || b" -_".contains(&b)) {
        return Err("the folder's name becomes the app's name: letters, digits, spaces, - and _, starting with a letter".into());
    }
    let text = |e: std::io::Error| crate::files::not_made(&folder.display().to_string(), e);
    // Fails if the folder is there already.
    fs::create_dir(folder).and_then(|_| fs::create_dir(folder.join("bin"))).map_err(text)?;
    for (name, content) in FIRST_APP {
        let content = content.replace("com.local.desktimer", &format!("com.local.{id}")).replace("Desk Timer", title);
        fs::write(folder.join(name), content).map_err(text)?;
    }
    Ok(format!("com.local.{id}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_app_is_signed_once() {
        crate::tests::own_home();
        let unsigned = first_app().unwrap();
        let a = prepare(unsigned.clone()).unwrap();
        assert_eq!((&a.package[..], a.signed_here), ("com.local.desktimer", true));
        assert!(!prepare(a.data.clone()).unwrap().signed_here);
        assert_eq!(prepare(unsigned).unwrap().data, a.data, "the same key again");
        assert!(prepare(b"no zip".to_vec()).is_err());
    }

    #[test]
    fn a_new_app_is_ready_to_install() {
        crate::tests::own_home();
        let dir = std::env::temp_dir().join(format!("My App {}", std::process::id()));
        let id = new_app(&dir).unwrap();
        assert!(new_app(&dir).unwrap_err().ends_with("exists already; choose another name"), "never overwrites");
        let r = prepare(sign::pack(&dir).unwrap()).unwrap();
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!((&r.package, r.title), (&id, format!("My App {}", std::process::id())));
        assert!(new_app(Path::new("1x")).is_err() && new_app(Path::new("a\"b")).is_err());
    }

    #[test]
    fn only_a_new_line_means_that_nobody_answered() {
        let line = |t: &str| format!("07-11 02:{t}   910   910 E PackageManagerService: PackageManagerService: No user input received for install certificate dialog\n");
        let old = format!("a\n{}b\n", line("24:25.483"));
        assert_eq!(last_unanswered("a\nb\n"), None);
        assert_eq!(last_unanswered(&old), last_unanswered(&format!("{old}more\n")));
        assert_ne!(last_unanswered(&old), last_unanswered(&(old.clone() + &line("30:00.000"))));
    }

    /// Only its root shell is asked. Gives these answers, the last one again and again.
    struct Root(Vec<&'static str>, usize);
    impl Lumin for Root {
        fn pair(&mut self) -> Res<()> { Ok(()) }
        fn offer(&mut self) -> Res<()> { Ok(()) }
        fn packages(&mut self) -> Res<String> { Ok(String::new()) }
        fn battery(&mut self) -> Res<String> { unreachable!() }
        fn release(&mut self) -> Res<String> { unreachable!() }
        fn log(&mut self) -> Res<String> { unreachable!() }
        fn launch(&mut self, _: &str) -> Res<String> { unreachable!() }
        fn running(&mut self) -> Res<String> { unreachable!() }
        fn stop(&mut self, _: &str) -> Res<String> { unreachable!() }
        fn uninstall(&mut self, _: &str) -> Res<String> { unreachable!() }
        fn install(&mut self, _: &[u8], _: bool, _: &mut dyn FnMut(u64)) -> Res<String> { unreachable!() }
        fn had_root(&mut self) -> bool { unreachable!() }
        fn root(&mut self, _: &str, _: u64) -> Res<String> {
            let a = self.0[self.1.min(self.0.len() - 1)];
            self.1 += 1;
            if a.starts_with("uid") { Ok(a.into()) } else { Err(a.into()) }
        }
        fn serial(&mut self) -> Res<String> { unreachable!() }
        fn pull(&mut self, _: &str) -> Res<Vec<u8>> { unreachable!() }
        fn push(&mut self, _: &[u8], _: &str) -> Res<()> { unreachable!() }
        fn restart(&mut self) -> Res<()> { unreachable!() }
    }

    #[test]
    fn root_gets_two_minutes_after_a_start() {
        // Each round takes `step` seconds. The result, how often it was asked, and how often somebody was told.
        let go = |answers: &[&'static str], step: u64, stop_after: usize| {
            let (mut l, mut told, mut waited) = (Root(answers.to_vec(), 0), 0, Duration::ZERO);
            let rounds = std::cell::Cell::new(0);
            let r = until_root(&mut l, &mut |_| told += 1, &|| rounds.get() >= stop_after, &mut || {
                rounds.set(rounds.get() + 1);
                waited += Duration::from_secs(step);
                waited
            });
            (r, l.1, told)
        };
        let no = "the headset ended the upload";
        // As on the user's headset, where three quick refusals were the end.
        assert_eq!(go(&[no, no, no, no, no, "uid=0(root)"], 5, 99), (Ok(()), 6, 1));
        assert_eq!(go(&[no], 5, 99), (Err(no.into()), 24, 1));
        assert_eq!(go(&[no], 50, 99).1, 3, "slow ones as before");
        assert_eq!(go(&[no], 200, 99).1, 3);
        assert_eq!(go(&["USB: Pipe error", "uid=0(root)"], 5, 99), (Ok(()), 2, 1));
        // The headset refused for a while, as it does after a start, and only then the cable had trouble.
        assert_eq!(go(&[no, no, no, "USB: Pipe error", "uid=0(root)"], 5, 99), (Ok(()), 5, 1));
        assert_eq!(go(&["USB: Operation timed out"], 5, 99), (Err("USB: Operation timed out".into()), 3, 1));
        for other in [&[][..], &[crate::usb::Mode::Fastboot], &[crate::usb::Mode::Recovery]] {
            assert!(mldb::away(&mldb::usb::absent(other, false)) && mldb::away(&mldb::usb::absent(other, true)));
        }
        for hopeless in ["USB: no headset found", "USB: Access denied (insufficient permissions)", mldb::NOT_OURS, mldb::ONLY_ONE] {
            assert_eq!(go(&[hopeless], 5, 99), (Err(hopeless.into()), 1, 0));
        }
        assert_eq!(go(&[no], 5, 2), (Err(STOPPED.into()), 2, 1));
        // The same through the door that everybody uses.
        assert_eq!(finish(&mut Root(vec![no], 0), true, &mut |_| (), &|| true).unwrap_err(), STOPPED);
        // Stopped while the headset asked: then nothing more is wanted from it.
        let mut l = Root(vec!["uid=0(root)"], 0);
        assert_eq!((finish(&mut l, true, &mut |_| (), &|| true).unwrap_err(), l.1), (STOPPED.into(), 0));
    }

    #[test]
    fn reads_the_list_of_apps() {
        assert_eq!(names("com.local.demo  Debug false\ncom.a.b  Debug true\n\nTotal 2\n"), ["com.a.b", "com.local.demo"]);
    }
}
