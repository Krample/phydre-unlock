//! The command line: the same work as in the window.
use crate::{
    about::About,
    backup::{self, images::Extra, restore::What, Saved, Talk, Watch},
    collect, driver,
    engine::{Engine, Goal, Step, Ui, DO_NOT_START, STOPPED},
    files,
    lumin::{self, Cable, Lumin},
    plan::Plan,
    table::Table,
    turn::{self, Turn, Who},
    usb::{self, Headset, Progress, Usb},
    words, worker, Res,
};
use ml1_mpk::{check::{self, App, Level}, manifest::full_name, roots, sign, x509};
use std::{fs::File, io::{BufRead, BufReader, IsTerminal, Read, Write}, path::Path, sync::{mpsc::{self, RecvTimeoutError}, Mutex}, time::{Duration, Instant}};

pub const HELP: &str = "phydre: a Magic Leap One without Magic Leap's servers (Phydre Unlock)

Without a command it opens its window; on Windows that is a program of its own.
Everything also works from here. For AI agents: read `phydre agents` first.

Unlocking (headset in fastboot: from off, hold Volume Down + Power for 15 s or longer)
  unlock                 the whole unlock, step by step
    --root                 also a root shell at every start; proven on two headsets
    --home                 leaves the setup screen as it is
  status                 read and show what is changed; writes nothing. The headset waits dark afterwards
  undo                   takes back everything that this program changed. Also ends endless restarts
                         that a change of another tool causes
    --as-shipped           also forbids changed system blocks again. Only if check-system found nothing
                           else: otherwise the headset restarts endlessly
  pairing-help on|off    for a while, trust any computer without a question

With the unlocked headset (home menu, worn and awake)
  finish                 pair and look whether it answers
    --root                 also open the root shell and prove it
  pair                   only let the headset trust this computer
  install FILE.mpk       checks it, signs script apps if needed, installs or updates
  first-app              installs the small app that comes with this tool
  apps | battery | log
    --save                 log: into a new file in this folder, with the date and time in its name
  start APP | stop APP
  save-app APP [FOLDER]  with the root shell: the app as an .mpk file on this computer, to install it
                         again. Not possible for other developers' native apps
  save-apps [FOLDER]     with the root shell: all added apps, one after the other, and a list of those
                         that cannot be saved. Apps that are saved already are not copied again
  uninstall APP          what the app has saved is lost with it. Many apps can no longer be downloaded
  root \"COMMAND\"         runs one shell command as root; fails if the command does
  restart                starts it anew
  check-system           with the root shell: did anything besides the unlock change the system? Changes nothing

Backup (needs the root shell; the headset stays on and awake)
  backup [FOLDER]        your data and the factory's calibration
    --startup              also the kernel and all small partitions: about 500 MB, ten minutes
    --images               also every partition: about 18 GB, about an hour
  backups [FOLDER]       what is there
  delete-backup BACKUP   deletes one from this computer, after a yes
  restore BACKUP         compares, asks, and puts files back. Never a partition, never keys
    --calibration          only the factory's calibration
    --in-use               also files that are in use at the moment

Another Lumin release than 0.98.35
  collect                reads what is needed to make the changes fit there, into one file to send to
                         whoever makes them fit. Writes nothing. Headset in fastboot, as for unlock
    BLOCK or FROM-TO       also these blocks of its system, if somebody asked you for them
  port FILE.zip          what such a file tells, and the beginning of a patch table. Without a headset
    NEW.img                also as an image of the system partition, with gaps

Your own script apps
  new FOLDER             begins one, from the included example
  run FOLDER             packs, signs, installs and starts it

Apps as files (never touches a headset)
  check FILE.mpk...      will an unlocked headset take it?
  sign FILE.mpk NEW.mpk  sign a script app
  pack FOLDER NEW.mpk    make an app from a folder with manifest.xml
  roots kernel.img       take the kernel's certificate list from a backup, for `check`

This computer
  allow-usb              let this computer use the headset (asks for an administrator)
  doctor                 is everything here?
  report                 what happened so far, without serial numbers
    --save                 into a new file in this folder, with the date and time in its name
  agents                 how an AI agent works with this program and the person beside it
  licenses               the licence of this program and of everything in it
  version                which one this is

Before or after any command
  --agent NAME           an AI agent gives its name: the window shows who works, and what was done

--yes answers the first question, not the one before a change. --older accepts release 0.98.30.";

/// The same page that lies beside the program, for who has only the program.
const AGENTS: &str = include_str!("../AGENTS.md");

/// How often the command line looks whether a running headset trusts this computer.
const LOOKS: u8 = 5;

struct Terminal {
    goal: Goal,
    line: bool,
    /// The way without buttons was offered, or looked for often enough.
    offered: u8,
}

/// Lines from the keyboard. One is read only after a question, by a thread of its own, so that a
/// question can end while nobody has answered it.
struct Keys {
    next: mpsc::Sender<()>,
    lines: mpsc::Receiver<Res<String>>,
    /// Somebody types, so a line that is there at once was typed before the question. A script
    /// that sends all its answers beforehand means them in their order.
    person: bool,
    /// A question ended without an answer. Its line may still come.
    owed: bool,
}

impl Keys {
    fn new(from: impl Read + Send + 'static, person: bool) -> Keys {
        let ((next, wanted), (to, lines)) = (mpsc::channel(), mpsc::channel());
        std::thread::spawn(move || {
            let mut from = BufReader::new(from);
            while wanted.recv().is_ok() {
                let mut s = String::new();
                let line = match from.read_line(&mut s) {
                    Ok(0) => Err("no answer. This question is for a person at the keyboard: run the same command in a terminal".into()),
                    Ok(_) => Ok(s.trim().to_string()),
                    Err(e) => Err(e.to_string()),
                };
                if to.send(line).is_err() {
                    return;
                }
            }
        });
        Keys { next, lines, person, owed: false }
    }

    /// `None`: `over` said that the question has settled itself.
    fn ask(&mut self, q: &str, over: &mut dyn FnMut() -> bool) -> Res<Option<String>> {
        const GONE: &str = "the keyboard cannot be read any more";
        // What was typed for the question before is no answer to this one, a "yes" least of all.
        if self.owed {
            if self.lines.try_recv().is_err() {
                say("\nPress Enter once, for the question from before: ")?;
                self.lines.recv().map_err(|_| GONE)??;
            }
            self.owed = false;
        }
        self.next.send(()).map_err(|_| GONE)?;
        while self.person {
            match self.lines.recv_timeout(Duration::from_millis(200)) {
                Ok(early) => early?,
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return Err(GONE.into()),
            };
            self.next.send(()).map_err(|_| GONE)?;
        }
        say(q)?;
        loop {
            match self.lines.recv_timeout(Duration::from_millis(500)) {
                Ok(line) => return line.map(Some),
                Err(RecvTimeoutError::Disconnected) => return Err(GONE.into()),
                Err(RecvTimeoutError::Timeout) if over() => {
                    self.owed = true;
                    return Ok(None);
                }
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

fn say(q: &str) -> Res<()> {
    print!("{q}");
    std::io::stdout().flush().map_err(|e| e.to_string())
}

fn ask_until(q: &str, over: &mut dyn FnMut() -> bool) -> Res<Option<String>> {
    static KEYS: Mutex<Option<Keys>> = Mutex::new(None);
    KEYS.lock().map_err(|e| e.to_string())?.get_or_insert_with(|| Keys::new(std::io::stdin(), std::io::stdin().is_terminal())).ask(q, over)
}

pub fn ask(q: &str) -> Res<String> {
    ask_until(q, &mut || false).map(Option::unwrap_or_default)
}

impl Ui for Terminal {
    fn unfinished(&mut self, serial: Option<&str>, _: bool) {
        if let Some(s) = serial {
            println!("\n!! {DO_NOT_START}. This is about the headset with the serial number {s}.");
        }
    }
    fn headset(&mut self, serial: &str, read: Option<(&str, &str)>) {
        let mut a = About::load(&files::records(), serial, read.map_or("", |r| r.1));
        a.release = read.map(|r| r.0.to_string()).or(a.release);
        if read.is_some() {
            a.save(&files::records());
        }
        println!("{}", a.line());
    }
    fn step(&mut self, s: Step) {
        if let Step::Session(p @ Progress::Opening(f), c) = &s {
            if std::io::stdout().is_terminal() {
                print!("\r{:3.0} %  {}   ", f * 100.0, words::progress(*p, *c).text);
                let _ = std::io::stdout().flush();
                self.line = true;
            }
            return;
        }
        if std::mem::take(&mut self.line) {
            println!();
        }
        if let Some(t) = words::step(&s) {
            println!("{t}");
        }
        // Here is no button for it. The helper lasts as long as this command.
        #[cfg(windows)]
        if s == Step::Need(crate::engine::Need::Help(crate::usb::Trouble::Driver)) && !driver::helping() {
            println!("Windows asks for the administrator now.");
            if let Err(e) = driver::allow() {
                println!("{e}. To be asked again, end this with Ctrl-C and run the command once more.");
            }
        }
    }
    fn from_here(&mut self, _: &str) -> bool {
        // Asks nobody in the headset: only a key that it knows already counts.
        // One look is not enough: a headset can be away from the cable for a moment.
        if self.offered >= LOOKS {
            return false;
        }
        self.offered += 1;
        if !Cable.trusts() {
            return false;
        }
        self.offered = LOOKS;
        let q = format!("\n{}\nFor that, type yes. For the buttons, just use them, without an answer: ", words::FROM_HERE);
        match ask_until(&q, &mut usb::waits) {
            Ok(Some(a)) => a.eq_ignore_ascii_case("yes"),
            // Somebody took the buttons without an answer.
            Ok(None) => {
                println!("\nThe headset is there already, so this needs no answer.");
                false
            }
            Err(_) => false,
        }
    }
    fn agree(&mut self, p: &Plan) -> bool {
        println!("\n{}\n{}", p.text(), words::plan(p, &self.goal));
        ask("\nType yes to make this change: ").is_ok_and(|a| a.eq_ignore_ascii_case("yes"))
    }
    /// Ctrl-C ends the command line; nothing runs on the headset while we wait.
    fn stopped(&mut self) -> bool {
        false
    }
}

const EVERY: Duration = Duration::from_secs(30);

/// A backup or restore, told line by line.
#[derive(Default)]
struct Told {
    title: String,
    line: bool,
    /// The last line about how far it is, where nothing can be overwritten: a file, or an agent.
    told: Option<Instant>,
}

impl Told {
    fn end_line(&mut self) {
        if std::mem::take(&mut self.line) {
            println!();
        }
    }
}

impl Watch for Told {
    fn now(&mut self, n: words::Now) {
        if self.title != n.title {
            self.end_line();
            println!("{}", n.title);
            self.title = n.title;
        }
        let Some(f) = n.done else { return };
        let terminal = std::io::stdout().is_terminal();
        if terminal || self.told.is_none_or(|t| t.elapsed() > EVERY) {
            let line = n.pace.map_or_else(|| n.text.lines().next().unwrap_or("").to_string(), |p| format!("{}  {}  left: {}", p.amount, p.speed, p.left));
            if !terminal {
                self.told = Some(Instant::now());
                return println!("{:3.0} %  {line}", f * 100.0);
            }
            print!("\r{:3.0} %  {line:<70}", f * 100.0);
            let _ = std::io::stdout().flush();
            self.line = true;
        }
    }
    fn say(&mut self, t: String) {
        self.end_line();
        println!("{t}");
    }
    fn agree(&mut self, short: &str, long: &str) -> bool {
        self.end_line();
        println!("\n{long}\n{short}");
        ask("\nType yes to put these files back: ").is_ok_and(|a| a.eq_ignore_ascii_case("yes"))
    }
    /// Ctrl-C ends the command line. What is left on the headset then, the next run removes.
    fn stopped(&mut self) -> bool {
        false
    }
}

fn with_root(l: &mut Cable, me: &Me, f: impl FnOnce(&mut Talk, &About) -> Res<()>) -> Res<()> {
    let _turn = me.turn()?;
    println!("Put the headset on and keep it awake at its home menu.");
    let serial = l.serial()?;
    lumin::finish(l, true, &mut |t| println!("{t}"), &|| false)?;
    let about = About::load(&files::records(), &serial, "");
    // So that a report knows which number to leave out.
    about.save(&files::records());
    f(&mut Talk::new(l, &mut Told::default(), serial), &about)
}

fn show(name: &str, r: &check::Report) {
    let kind = match r.app {
        App::Script => "script app",
        App::Native => "native app",
        App::Unknown => "unknown kind",
    };
    println!("{name}\n  {} {}  \"{}\"  {kind}", r.manifest.package, r.manifest.version, r.manifest.title);
    for (level, text) in &r.lines {
        println!("  {}  {text}", match level { Level::Ok => "ok  ", Level::Note => "note", Level::Bad => "BAD " });
    }
    println!("  => {}", r.verdict);
}

/// What a root command wrote, and how it ended. The root shell says that in its last line.
fn ended(answer: String) -> (String, i32) {
    let (out, last) = answer.trim_end().rsplit_once('\n').unwrap_or(("", answer.trim_end()));
    match last.strip_prefix("rc=").and_then(|c| c.parse().ok()) {
        Some(code) if out.is_empty() => (String::new(), code),
        Some(code) => (format!("{out}\n"), code),
        None => (answer, 0),
    }
}

fn text(e: impl ToString) -> String {
    e.to_string()
}

/// A name as it has to be typed: PowerShell, cmd and Linux shells all split at a space.
fn quoted(name: &str) -> String {
    if name.contains(' ') { format!("\"{name}\"") } else { name.into() }
}

/// Checks the finished package before it is written; never overwrites a file.
fn write(out: &str, data: &[u8]) -> Res<()> {
    let r = check::check(&data.to_vec(), &lumin::known_roots()).map_err(text)?;
    show(out, &r);
    if !r.good() {
        return Err("nothing was written".into());
    }
    let mut f = File::options().write(true).create_new(true).open(out).map_err(|e| files::not_made(out, e))?;
    f.write_all(data).map_err(text)
}

fn doctor() -> Res<()> {
    println!("version   {VERSION}");
    println!("records   {}", files::records().display());
    #[cfg(target_os = "linux")]
    println!("USB rule  {}", if driver::allowed() { "fine" } else { "missing: run phydre allow-usb" });
    // Not even a look then: on Windows that opens the device, which can spoil the way in.
    if let Some(w) = turn::look(&files::records()).now {
        println!("busy      {}: {}, started {}", w.name, w.what, turn::ago(w.since));
        return Ok(());
    }
    let mut cable = Usb::default();
    let mut seen = cable.seen()?;
    // It may have come just now, and then Windows still looks for the driver.
    if driver::entries().is_some_and(|all| usb::bare(&all).is_some()) {
        std::thread::sleep(usb::PATIENCE);
        seen = cable.seen()?;
    }
    if seen.is_empty() {
        println!("headset   none on the cable, or it is dark");
    }
    for s in seen {
        println!("headset   {:?}{}", s.mode, match s.trouble { None => String::new(), Some(t) => format!(", but {}", words::need(crate::engine::Need::Help(t)).0) });
        if !s.serial.is_empty() {
            println!("          {}", About::load(&files::records(), &s.serial, &s.name).line());
        }
    }
    Ok(())
}

/// Asks a person at the keyboard. An agent gets the reason with the answer of its command instead:
/// the question would appear on a screen that nobody may look at.
#[cfg(windows)]
fn ask_for_driver(me: &Me) {
    if me.who != Who::Terminal || !std::io::stdin().is_terminal() || driver::missing().is_none() {
        return;
    }
    println!("Windows has no driver for the headset at the moment. It asks for the administrator now.");
    match driver::allow() {
        // The helper lasts as long as this command.
        Ok(()) => drop(driver_comes()),
        Err(e) => println!("{e}"),
    }
}

/// Waits for the helper. `false`: a headset still has none.
#[cfg(windows)]
fn driver_comes() -> bool {
    let start = Instant::now();
    loop {
        let bare = driver::entries().is_some_and(|all| usb::bare(&all).is_some());
        if !bare || start.elapsed().as_secs() > 40 {
            return !bare;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
}

/// Windows may need this again at another port, and with a headset that does not name its driver also
/// after a restart and at the first sign-on. So this stays open for a person, and ends by itself for a script.
#[cfg(windows)]
fn allow_usb() -> Res<()> {
    driver::allow()?;
    if !driver_comes() {
        return Err(driver::failed().unwrap_or("Windows did not give the headset its driver yet; `phydre report` has the details".into()));
    }
    if !std::io::stdin().is_terminal() {
        return print("Done.".into());
    }
    println!("Done, for what is plugged in. Leave this open while you use the headset, in case Windows wants it again after a restart or on another USB port. Ctrl-C ends it.");
    while driver::helping() {
        std::thread::sleep(Duration::from_secs(1));
    }
    Err("the helper has ended".into())
}

/// Whoever reads this may have enough after a few lines, such as `head`. That is no trouble.
fn print(t: String) -> Res<()> {
    let _ = writeln!(std::io::stdout(), "{}", t.trim_end());
    Ok(())
}

/// Into a file of its own in this folder, for who sends it to somebody.
fn saved(what: &str, text: &str) -> Res<()> {
    print(format!("Saved in {}. Read it before you share it.", files::save_new(Path::new("."), what, text)?.display()))
}

/// Who runs this command, and which one it is.
struct Me {
    who: Who,
    what: String,
}

impl Me {
    fn turn(&self) -> Res<Turn> {
        let mut told = false;
        turn::take(&files::records(), &self.who, &self.what, turn::PATIENCE, &mut |why| {
            if !std::mem::replace(&mut told, true) {
                eprintln!("Waiting: {why}");
            }
            true
        })
    }
}

/// These ask the running headset once. The others take their turn later: they first ask the
/// person, or read files.
const LIVE: [&str; 13] = ["finish", "pair", "install", "first-app", "run", "apps", "battery", "log", "start", "stop", "uninstall", "restart", "root"];

const VERSION: &str = concat!("Phydre Unlock ", env!("CARGO_PKG_VERSION"));

/// What a command does, for the person who looks at the window meanwhile.
fn doing(words: &[&str]) -> Option<String> {
    let of = words.get(1).copied().unwrap_or("?");
    // Only the last part of a path.
    let file = Path::new(of).file_name().and_then(|n| n.to_str()).unwrap_or(of);
    Some(match words.first().copied().unwrap_or("help") {
        "agents" => "reading the guide".into(),
        "help" => "reading the help".into(),
        "version" => "reading the version".into(),
        "licenses" => "reading the licences".into(),
        "doctor" => "looking for the headset".into(),
        "report" => "reading the report".into(),
        "unlock" => "unlocking".into(),
        "undo" => "undoing the unlock".into(),
        "status" => "checking the system".into(),
        "collect" => "collecting files for another release".into(),
        "port" => format!("looking at {file}"),
        "pairing-help" => format!("switching pairing help {of}"),
        "finish" => "connecting".into(),
        "pair" => "pairing".into(),
        "install" => format!("installing {file}"),
        "first-app" => "installing Desk Timer".into(),
        "apps" => "listing apps".into(),
        "battery" => "checking the battery".into(),
        "log" => "reading the headset's log".into(),
        "start" => format!("starting {of}"),
        "stop" => format!("stopping {of}"),
        "uninstall" => format!("uninstalling {of}"),
        "save-app" => format!("saving a copy of {of}"),
        "save-apps" => "saving copies of all apps".into(),
        "root" => format!("root command: {of}"),
        "restart" => "restarting the headset".into(),
        "check-system" => "checking the whole system".into(),
        "backup" => "backing up".into(),
        "backups" => "listing backups".into(),
        "delete-backup" => format!("deleting backup {file}"),
        "restore" => format!("restoring from {file}"),
        "new" => format!("creating app {file}"),
        "run" => format!("installing and starting {file}"),
        "check" => format!("checking {file}"),
        "sign" => format!("signing {file}"),
        "pack" => format!("packing {file}"),
        "roots" => "reading certificates".into(),
        "allow-usb" => "setting up USB".into(),
        _ => return None,
    })
}

/// Takes `--agent NAME` or `--agent=NAME` out, wherever it stands.
fn agent(args: &[String]) -> Res<(Vec<String>, Option<String>)> {
    let (mut rest, mut name, mut all) = (vec![], None, args.iter());
    while let Some(a) = all.next() {
        if a == "--agent" {
            name = Some(all.next().ok_or("--agent needs a name, for example: --agent Codex")?.clone());
        } else if let Some(n) = a.strip_prefix("--agent=") {
            name = Some(n.into());
        } else {
            rest.push(a.clone());
        }
    }
    Ok((rest, name))
}

pub fn run(args: &[String]) -> Res<()> {
    let (args, name) = agent(args)?;
    let mut who = Who::runs(name.as_deref());
    let words: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with("--")).collect();
    // Nobody else reads that page without a terminal.
    if who == Who::Terminal && words.first() == Some(&"agents") && !std::io::stdout().is_terminal() {
        who = Who::Agent(turn::UNNAMED.into());
    }
    let me = Me { who, what: doing(&words).unwrap_or("an unknown command".into()) };
    let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&args, &me)));
    if let Who::Agent(name) = &me.who {
        let end = r.as_ref().map_or(Err(turn::BROKEN), |r| r.as_ref().map(|_| ()).map_err(String::as_str));
        turn::note(&files::records(), name, &me.what, end);
    }
    r.unwrap_or_else(|e| std::panic::resume_unwind(e))
}

fn work(args: &[String], me: &Me) -> Res<()> {
    let words: Vec<&str> = args.iter().map(String::as_str).filter(|a| !a.starts_with("--")).collect();
    let flags: Vec<&str> = args.iter().map(String::as_str).filter(|a| a.starts_with("--")).collect();
    if words.first().map_or(!flags.contains(&"--version"), |w| matches!(*w, "help" | "-h")) || flags.contains(&"--help") {
        return print(HELP.into());
    }
    if matches!(words.first(), Some(&"version" | &"-V")) || flags.contains(&"--version") {
        return print(VERSION.into());
    }
    let allowed: &[&str] = match words[0] {
        "unlock" => &["--setup-screen", "--home", "--root", "--no-root", "--yes", "--older"],
        "finish" => &["--root"],
        // --keep-allowed: what a plain undo does since 0.7.2.
        "undo" => &["--as-shipped", "--keep-allowed", "--older"],
        "status" => &["--older"],
        "backup" => &["--startup", "--images"],
        "restore" => &["--calibration", "--in-use"],
        "log" | "report" => &["--save"],
        _ => &[],
    };
    if let Some(f) = flags.iter().find(|f| !allowed.contains(f)) {
        return Err(format!("unknown option {f}; see phydre help"));
    }
    let on = |f: &str| flags.contains(&f);
    let _turn = if LIVE.contains(&words[0]) { Some(me.turn()?) } else { None };
    #[cfg(windows)]
    if LIVE.contains(&words[0]) || matches!(words[0], "backup" | "restore" | "check-system" | "save-app" | "save-apps") {
        ask_for_driver(me);
    }
    let mut l = Cable;

    let goal = match words[..] {
        ["finish"] => {
            println!("Put the headset on and keep it awake at its home menu.");
            lumin::finish(&mut l, on("--root"), &mut |t| println!("{t}"), &|| false)?;
            return print(if on("--root") { "Everything works. Make a backup now: phydre backup" } else { "Everything works. Try: phydre first-app" }.into());
        }
        ["pair"] => {
            println!("Put the headset on, keep it awake at the home menu, and agree if it asks (up to 90 seconds).");
            l.pair()?;
            return print("Paired.".into());
        }
        ["new", folder] => {
            let id = lumin::new_app(Path::new(folder))?;
            return print(format!("{folder} is ready: {id}. Change bin/main.js, then: phydre run {}", quoted(folder)));
        }
        ["install", _] | ["first-app"] | ["run", _] => {
            let data = match words[..] {
                ["install", file] => lumin::read(Path::new(file))?,
                ["run", folder] => sign::pack(Path::new(folder)).map_err(text)?,
                _ => lumin::first_app()?,
            };
            println!("Wear the headset: it may ask you to trust the app's developer.");
            let mut last = 0;
            let r = lumin::install(&mut l, data, &mut |f| {
                let p = (f * 10.0) as u32;
                if p != last {
                    last = p;
                    println!("{} %", p * 10);
                }
            })?;
            println!("{} is installed ({}).", full_name(&r.title, &r.version), r.package);
            if words[0] == "run" {
                let _ = l.stop(&r.package);
                return print(lumin::start(&mut l, &r.package)?);
            }
            return Ok(());
        }
        ["apps"] => return print(l.packages()?),
        ["battery"] => return print(l.battery()?),
        ["log"] if on("--save") => return saved("headset-log", &l.log()?),
        ["log"] => return print(l.log()?),
        ["backup", ref to @ ..] if to.len() < 2 => {
            let to = to.first().map_or_else(backup::root, |f| Path::new(f).into());
            let extra = if on("--images") { Extra::All } else if on("--startup") { Extra::Startup } else { Extra::Nothing };
            return with_root(&mut l, me, |t, a| print(format!("\n{}", backup::take::take(t, &to, a, extra)?.1)));
        }
        ["backups", ref at @ ..] if at.len() < 2 => {
            let at = at.first().map_or_else(backup::root, |f| Path::new(f).into());
            let all = backup::list(&at);
            println!("{}: {} backups", at.display(), all.len());
            for b in all {
                println!("{}  headset {}  {}  {}\n    {}", backup::date(b.made), b.serial, backup::size(b.bytes()), b.what(), b.dir.display());
            }
            return Ok(());
        }
        ["delete-backup", dir] => {
            let b = Saved::load(Path::new(dir))?;
            println!("{}, headset {}: {} ({})\n{}", backup::date(b.made), b.serial, b.what(), backup::size(b.bytes()), b.dir.display());
            if !ask("\nType yes to delete it for good: ")?.eq_ignore_ascii_case("yes") {
                return print("Nothing was deleted.".into());
            }
            let _turn = me.turn()?;
            return print(b.delete(&files::records())?);
        }
        ["restore", from] => {
            let from = Saved::load(Path::new(from))?;
            let what = What { calibration: on("--calibration"), in_use: on("--in-use") };
            return with_root(&mut l, me, |t, a| print(format!("\n{}", backup::restore::restore(t, &from, what, a, &files::records(), &backup::root())?)));
        }
        ["check-system"] => {
            return with_root(&mut l, me, |t, _| {
                let a = backup::whole::look(t, &Table::load())?;
                println!("\n{}", a.text());
                if a.others.is_empty() { Ok(()) } else { Err("something besides the unlock changed this system".into()) }
            });
        }
        ["restart"] => {
            l.restart()?;
            return print("The headset restarts.".into());
        }
        ["start", a] => return print(lumin::start(&mut l, a)?),
        ["stop", a] => return print(l.stop(a)?),
        ["save-app", app, ref to @ ..] if to.len() < 2 => {
            let to = to.first().map_or_else(|| backup::app::place(&backup::root()), |f| Path::new(f).into());
            return with_root(&mut l, me, |t, _| print(format!("\n{}", backup::app::save(t, app, &to)?.1)));
        }
        ["save-apps", ref to @ ..] if to.len() < 2 => {
            let to = to.first().map_or_else(|| backup::app::place(&backup::root()), |f| Path::new(f).into());
            return with_root(&mut l, me, |t, _| {
                let run = backup::apps::save_all(t, &to)?;
                println!("\n{}", run.text(&to));
                if run.complete() { Ok(()) } else { Err("not every app is saved; the list above says why".into()) }
            });
        }
        ["uninstall", a] => return print(l.uninstall(a)?),
        ["root", c] => {
            let (out, code) = ended(l.root(c, 90)?);
            let _ = write!(std::io::stdout(), "{out}");
            return if code == 0 { Ok(()) } else { Err(format!("the command on the headset ended with code {code}")) };
        }
        ["agents"] => return print(AGENTS.into()),
        ["licenses"] => return print(format!("{}\n\n{}", words::LICENSE, words::THIRD_PARTY)),
        ["check", ref files @ ..] if !files.is_empty() => {
            let mut good = true;
            for name in files {
                match File::open(name).map_err(text).and_then(|f| check::check(&f, &lumin::known_roots()).map_err(text)) {
                    Ok(r) => {
                        show(name, &r);
                        good &= r.good();
                    }
                    Err(e) => {
                        println!("{name}\n  BAD   {e}");
                        good = false;
                    }
                }
            }
            return if good { Ok(()) } else { Err("not every file will work as it is".into()) };
        }
        ["sign", from, to] => {
            let f = File::open(from).map_err(|e| format!("{from}: {e}"))?;
            return write(to, &sign::sign(&f, &lumin::identity()?).map_err(text)?);
        }
        ["pack", folder, to] => {
            let plain = sign::pack(Path::new(folder)).map_err(text)?;
            return write(to, &sign::sign(&plain, &lumin::identity()?).map_err(text)?);
        }
        ["roots", image] => {
            let list = roots::from_boot_image(&lumin::read(Path::new(image))?).map_err(text)?;
            let path = files::config().join(roots::NAME);
            std::fs::create_dir_all(files::config()).and_then(|_| std::fs::write(&path, &list)).map_err(text)?;
            return print(format!("{} certificates saved in {}", x509::cert_list(&list).map_err(text)?.len(), path.display()));
        }
        #[cfg(not(windows))]
        [driver::WORD] => {
            driver::allow()?;
            return print("Done. If the headset is plugged in and still not usable, plug it in again.".into());
        }
        #[cfg(windows)]
        [driver::WORD, parent] => return driver::serve(parent.parse().ok()),
        #[cfg(windows)]
        [driver::WORD] => return allow_usb(),
        ["port", file, ref to @ ..] if to.len() < 2 => {
            let (table, have) = (Table::load(), collect::open(Path::new(file))?);
            print(format!("{}\n{}", collect::report(&table, &have), collect::draft(&table, &have)))?;
            if let Some(to) = to.first() {
                collect::image(&have, Path::new(to))?;
                println!("\n{to}: an image with only these {} blocks, zeros elsewhere", have.len());
            }
            return Ok(());
        }
        ["doctor"] => return doctor(),
        ["report"] if on("--save") => return saved("report", &files::report(&files::records(), &[])),
        ["report"] => return print(files::report(&files::records(), &[])),
        ["unlock"] => {
            println!("{}\n", words::RISK);
            if !on("--yes") && !ask("Type yes to go on: ")?.eq_ignore_ascii_case("yes") {
                return Err(STOPPED.into());
            }
            if on("--setup-screen") && on("--home") || on("--root") && on("--no-root") {
                return Err("these options contradict each other".into());
            }
            // Past the setup screen that change does nothing, so nobody has to be asked.
            worker::unlock_goal(!on("--home"), on("--root"))
        }
        ["status"] => Goal::AsShipped,
        ["collect", ref more @ ..] => {
            // Before the way in, which takes minutes.
            collect::asked(more)?;
            println!("{}\n", words::COLLECT);
            Goal::AsShipped
        }
        ["undo"] if on("--as-shipped") => {
            if on("--keep-allowed") {
                return Err("these options contradict each other".into());
            }
            println!("Only go on if \"phydre check-system\" said that nothing else was changed. If you are not sure, stop here with Ctrl-C\nand run \"phydre undo\" without --as-shipped.\n");
            Goal::AsShipped
        }
        ["undo"] => Goal::Undone,
        ["pairing-help", "on"] => Goal::On(vec!["pairing"]),
        ["pairing-help", "off"] => Goal::Off(vec!["pairing"]),
        _ => return Err("unknown command; see phydre help".into()),
    };

    let (table, home) = (Table::load(), files::records());
    let _turn = me.turn()?;
    let (mut usb, mut ui) = (Usb::default(), Terminal { goal: goal.clone(), line: false, offered: 0 });
    let mut e = Engine::new(&mut usb, &mut ui, &table, home);
    e.older = on("--older");
    if words[0] == "status" {
        let v = e.look()?;
        return print(format!("{}\n{}.", worker::status(&e, &v)?, e.advice().unwrap_or_default()));
    }
    if words[0] == "collect" {
        let c = e.collect(&collect::asked(&words[1..])?)?;
        let saved = collect::save(&c, &table, &collect::place(&backup::root()))?;
        let advice = e.advice().unwrap_or_default();
        for c in &c {
            println!("\n{}", c.text);
        }
        print(format!("{saved}\n{advice}."))?;
        return if c.iter().all(|c| c.missing.is_none()) { Ok(()) } else { Err("not everything could be read".into()) };
    }
    if !e.bring(&goal)? {
        return print(format!("\n{}", words::ALREADY));
    }
    print(match words[0] {
        "unlock" => format!("\n{}\nThen run: phydre finish{}", words::UNLOCKED, if on("--root") { " --root" } else { "" }),
        "undo" => words::UNDONE.into(),
        _ if words[1] == "on" => "The headset starts by itself now. Wait for the home menu, and run: phydre pair\nThen switch this off again: apps cannot be installed while it is on.".into(),
        _ => "The headset starts by itself now. The computer stays trusted.".into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A keyboard: every text is what one press of Enter sends.
    struct Typed(mpsc::Receiver<&'static str>);
    impl Read for Typed {
        fn read(&mut self, b: &mut [u8]) -> std::io::Result<usize> {
            let t = self.0.recv().unwrap_or("");
            b[..t.len()].copy_from_slice(t.as_bytes());
            Ok(t.len())
        }
    }

    #[test]
    fn a_question_that_settled_itself_takes_no_later_answer() {
        let (person, typed) = mpsc::channel();
        let mut k = Keys::new(Typed(typed), false);
        let yes = || Ok(Some("yes".to_string()));
        person.send("yes\n").unwrap();
        assert_eq!(k.ask("", &mut || true), yes(), "an answer in time counts");

        // The headset shows up. The late yes is there before the next question, or comes after it.
        assert_eq!(k.ask("", &mut || true), Ok(None));
        person.send("yes\n").unwrap();
        std::thread::sleep(Duration::from_millis(100));
        person.send("no\n").unwrap();
        assert_eq!(k.ask("", &mut || false), Ok(Some("no".into())));

        assert_eq!(k.ask("", &mut || true), Ok(None));
        let late = person.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            late.send("yes\n").unwrap();
            std::thread::sleep(Duration::from_millis(200));
            late.send("\n").unwrap();
        });
        assert_eq!(k.ask("", &mut || false), Ok(Some(String::new())), "that yes was for the question before");
        t.join().unwrap();

        // Two in a row still take one line each.
        person.send("yes\n").unwrap();
        person.send("no\n").unwrap();
        assert_eq!((k.ask("", &mut || false), k.ask("", &mut || false)), (yes(), Ok(Some("no".into()))));

        // Typed or pasted before the question was there: no answer to it, however many lines.
        k.person = true;
        for early in ["\n", "yes\n", "yes\n"] {
            person.send(early).unwrap();
        }
        let late = person.clone();
        let t = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(700));
            late.send("no\n").unwrap();
        });
        assert_eq!(k.ask("", &mut || false), Ok(Some("no".into())));
        t.join().unwrap();
        drop(person);
        assert!(k.ask("", &mut || false).unwrap_err().contains("for a person at the keyboard"));
    }

    #[test]
    fn a_root_command_tells_how_it_ended() {
        for (answer, out, code) in [("a\nb\nrc=0\n", "a\nb\n", 0), ("rc=1\n", "", 1), ("no\nrc=127\n", "no\n", 127), ("cut off", "cut off", 0), ("", "", 0)] {
            assert_eq!(ended(answer.into()), (out.to_string(), code), "{answer:?}");
        }
    }

    #[test]
    fn a_shown_command_can_be_copied() {
        assert_eq!((quoted("Test App"), quoted("demo")), ("\"Test App\"".into(), "demo".into()));
        assert!(files::not_made("Test App", std::io::ErrorKind::AlreadyExists.into()).starts_with("Test App exists already"));
    }

    #[test]
    fn an_agent_gives_its_name_anywhere() {
        let split = |t: &str| agent(&t.split('|').map(String::from).collect::<Vec<_>>());
        for t in ["--agent|Claude Code|root|id", "root|id|--agent|Claude Code", "root|--agent=Claude Code|id"] {
            assert_eq!(split(t).unwrap(), (vec!["root".into(), "id".into()], Some("Claude Code".into())), "{t}");
        }
        assert_eq!(split("root|echo --agent x").unwrap(), (vec!["root".into(), "echo --agent x".into()], None));
        assert!(split("apps|--agent").is_err());
        assert_eq!((doing(&[]), doing(&["nonsense"])), (Some("reading the help".into()), None), "`--help` is no command");
    }

    /// Every command that the help names is in the page for agents, and the other way round.
    #[test]
    fn agents_know_every_command() {
        let start = HELP.find("\nUnlocking").unwrap();
        for line in HELP[start..].lines().filter(|l| l.starts_with("  ") && !l.starts_with("   ")) {
            for word in line[2..].split("  ").next().unwrap().split(" | ") {
                let word = word.split(' ').next().unwrap();
                assert!(AGENTS.contains(&format!("`{word}")), "{word} is missing in AGENTS.md");
                assert!(word.starts_with('-') || doing(&[word]).is_some(), "nobody is told what {word} does");
            }
        }
        for part in AGENTS.split("`phydre ").skip(1) {
            let word = part.split([' ', '`']).next().unwrap();
            assert!(HELP.contains(&format!("  {word}")) || HELP.contains(&format!("| {word}")) || word == "help", "{word} is no command");
        }
    }
}
