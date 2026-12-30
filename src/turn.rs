//! Whose turn it is with the headset: one at a time, whoever it is. And what AI agents did, so that
//! the person beside them can see it in the window.
//!
//! Three files in the folder of the records: `in-use` is only locked, `turn` says who has the lock
//! and what for, `agents` is the list. None of them goes into a report.
use crate::{backup::seconds, engine::STOPPED, files, Res};
use std::{env, fs, io::{self, Write}, path::{Path, PathBuf}, thread::sleep, time::{Duration, Instant}};

/// Longer than the window needs when it asks a headset how it is, about 25 seconds at most.
pub const PATIENCE: Duration = Duration::from_secs(45);
/// So long after its last command an agent still counts as somebody who is around.
const AROUND: u64 = 60 * 60;
/// The list is shortened to so many lines when it has grown to so many bytes.
const KEEP: usize = 100;
const LARGE: u64 = 64 << 10;

/// It was killed, or it crashed.
pub const BROKEN: &str = "interrupted before finishing";
/// An agent whose name nobody knows.
pub const UNNAMED: &str = "AI agent";

#[derive(Clone, Debug, PartialEq)]
pub enum Who {
    Window,
    Terminal,
    Agent(String),
}

impl Who {
    fn name(&self) -> &str {
        match self {
            Who::Window => "The window",
            Who::Terminal => "A terminal",
            Who::Agent(n) => n,
        }
    }

    /// Who runs this command. `said`: the name after `--agent`. Without it some agents can be told
    /// by what they set for the programs that they start.
    pub fn runs(said: Option<&str>) -> Who {
        Self::from(said, |k| env::var(k).ok())
    }

    fn from(said: Option<&str>, var: impl Fn(&str) -> Option<String>) -> Who {
        let own = var("PHYDRE_AGENT");
        if let Some(n) = said.or(own.as_deref()).map(name).filter(|n| !n.is_empty()) {
            return Who::Agent(n);
        }
        // Where one agent started another, both are set. Then a name given with the command helps.
        let known = [
            ("OPENCODE", "OpenCode"),
            ("CODEX_THREAD_ID", "Codex"),
            ("CODEX_SANDBOX", "Codex"),
            ("GEMINI_CLI", "Gemini CLI"),
            ("CURSOR_AGENT", "Cursor"),
            ("CLAUDECODE", "Claude Code"),
        ];
        if let Some((_, n)) = known.iter().find(|(k, _)| var(k).is_some_and(|v| !v.is_empty())) {
            return Who::Agent(n.to_string());
        }
        // Such as "name_1-2-3_agent", or only "1".
        match var("AI_AGENT").map(|v| name(v.split('_').next().unwrap_or_default())) {
            Some(n) if n == "1" || n == "true" => Who::Agent(UNNAMED.into()),
            Some(n) if !n.is_empty() => Who::Agent(n),
            _ => Who::Terminal,
        }
    }
}

/// A name that can only be a name, however it came here.
fn name(t: &str) -> String {
    let good: String = t.chars().filter(|c| c.is_alphanumeric() || " .-+/()".contains(*c)).take(40).collect();
    good.trim().to_string()
}

/// On one line, and not too long.
fn line(t: &str) -> String {
    let words: Vec<&str> = t.split(|c: char| c.is_control() || c.is_whitespace()).filter(|w| !w.is_empty()).collect();
    short(&words.join(" "), 200)
}

pub fn short(t: &str, most: usize) -> String {
    if t.chars().count() <= most {
        return t.into();
    }
    t.chars().take(most - 1).chain(['…']).collect()
}

/// What somebody does right now.
#[derive(Clone, Debug, PartialEq)]
pub struct Work {
    pub since: u64,
    pub agent: bool,
    pub name: String,
    pub what: String,
}

impl Work {
    fn read(home: &Path) -> Option<Work> {
        let text = fs::read_to_string(home.join("turn")).ok()?;
        let mut f = text.trim_end_matches('\n').splitn(4, '\t');
        Some(Work { since: f.next()?.parse().ok()?, agent: f.next()? == "agent", name: f.next()?.into(), what: f.next()?.into() })
    }
    fn text(&self) -> String {
        format!("{}\t{}\t{}\t{}\n", self.since, if self.agent { "agent" } else { "person" }, self.name, self.what)
    }
}

/// What an agent did.
#[derive(Clone, Debug, PartialEq)]
pub struct Done {
    pub at: u64,
    pub name: String,
    pub what: String,
    /// Why not, if it was not done.
    pub trouble: Option<String>,
}

impl Done {
    fn read(line: &str) -> Option<Done> {
        let mut f = line.splitn(4, '\t');
        let (at, name, what, end) = (f.next()?.parse().ok()?, f.next()?, f.next()?, f.next()?);
        Some(Done { at, name: name.into(), what: what.into(), trouble: (!end.is_empty()).then(|| end.into()) })
    }
}

/// A new file for this user only, whole or not at all.
fn put(path: &Path, text: &str) -> io::Result<()> {
    let new = path.with_extension("new");
    let _ = fs::remove_file(&new);
    files::private(&new)?.write_all(text.as_bytes())?;
    fs::rename(new, path)
}

/// Adds to the list. Nothing depends on it, so trouble with it stops nobody.
pub fn note(home: &Path, agent: &str, what: &str, end: Result<(), &str>) {
    let trouble = match end {
        Ok(()) => String::new(),
        Err(e) => Some(line(e)).filter(|e| !e.is_empty()).unwrap_or("failed".into()),
    };
    let text = format!("{}\t{}\t{}\t{trouble}\n", seconds(), name(agent), line(what));
    let path = home.join("agents");
    let mut o = fs::OpenOptions::new();
    o.append(true).create(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    // In one piece: two agents may write at the same time.
    let _ = fs::create_dir_all(home).and_then(|_| o.open(&path)).and_then(|mut f| f.write_all(text.as_bytes()));
    if fs::metadata(&path).is_ok_and(|m| m.len() > LARGE) {
        let all = fs::read_to_string(&path).unwrap_or_default();
        let lines: Vec<&str> = all.lines().collect();
        let _ = put(&path, &(lines[lines.len().saturating_sub(KEEP)..].join("\n") + "\n"));
    }
}

/// The lock, if nobody has it.
fn lock(home: &Path) -> Res<Option<fs::File>> {
    let text = |e: io::Error| format!("cannot keep the records: {e}");
    fs::create_dir_all(home).map_err(text)?;
    let f = fs::File::create(home.join("in-use")).map_err(text)?;
    match f.try_lock() {
        Ok(()) => Ok(Some(f)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(fs::TryLockError::Error(e)) => Err(text(e)),
    }
}

/// Only with the lock: whoever wrote `turn` is gone without a word, killed or crashed.
fn settle(home: &Path) {
    if let Some(w) = Work::read(home).filter(|w| w.agent) {
        note(home, &w.name, &w.what, Err(BROKEN));
    }
    let _ = fs::remove_file(home.join("turn"));
}

/// Nobody else works with the headset while this is there.
#[derive(Debug)]
pub struct Turn {
    home: PathBuf,
    // Let go after `drop` below has run.
    _lock: fs::File,
}

impl Drop for Turn {
    fn drop(&mut self) {
        let _ = fs::remove_file(self.home.join("turn"));
    }
}

fn busy(w: Option<&Work>) -> String {
    let who = w.map_or("another window or command".into(), |w| format!("{} is busy ({}), started {}", w.name, short(&w.what, 60), ago(w.since)));
    format!("the headset is busy: {who}. Wait until it finishes, then try again")
}

/// Waits until the headset is free, for at most `patience`. `on` hears about each look meanwhile,
/// and says whether to go on waiting.
pub fn take(home: &Path, who: &Who, what: &str, patience: Duration, on: &mut dyn FnMut(&str) -> bool) -> Res<Turn> {
    let begin = Instant::now();
    loop {
        if let Some(l) = lock(home)? {
            settle(home);
            let w = Work { since: seconds(), agent: matches!(who, Who::Agent(_)), name: who.name().into(), what: line(what) };
            let _ = put(&home.join("turn"), &w.text());
            return Ok(Turn { home: home.into(), _lock: l });
        }
        let why = busy(Work::read(home).as_ref());
        if begin.elapsed() >= patience {
            return Err(why);
        }
        if !on(&why) {
            return Err(STOPPED.into());
        }
        sleep(Duration::from_millis(200));
    }
}

/// What the window shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    /// Somebody else has the headset, agent or not.
    pub now: Option<Work>,
    /// What agents did, the last one at the end.
    pub done: Vec<Done>,
}

/// Not for somebody who has the turn: it would see itself.
pub fn look(home: &Path) -> Look {
    let mut now = Work::read(home);
    if now.is_some() {
        if let Ok(Some(_lock)) = lock(home) {
            settle(home);
            now = None;
        }
    }
    let done = fs::read_to_string(home.join("agents")).unwrap_or_default().lines().filter_map(Done::read).collect();
    Look { now, done }
}

impl Look {
    /// One line for the main window, and whether somebody works right now. Nothing if no agent was
    /// here lately: most people never have one.
    pub fn sign(&self) -> Option<(String, bool)> {
        if let Some(w) = &self.now {
            return Some((format!("{}: {}", w.name, short(&w.what, 44)), true));
        }
        let d = self.done.last().filter(|d| seconds().saturating_sub(d.at) < AROUND)?;
        Some((format!("{}: last active {}", d.name, ago(d.at)), false))
    }
}

pub fn ago(at: u64) -> String {
    let s = seconds().saturating_sub(at);
    match s {
        0..60 => "just now".into(),
        60..3600 => format!("{} min ago", s / 60),
        3600..86400 => format!("{} h ago", s / 3600),
        86400..172800 => "yesterday".into(),
        _ => format!("{} days ago", s / 86400),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Home(PathBuf);
    impl Home {
        fn new(name: &str) -> Home {
            let p = env::temp_dir().join(format!("phydre-turn-{}-{name}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Home(p)
        }
    }
    impl Drop for Home {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn claude() -> Who {
        Who::Agent("Claude Code".into())
    }
    fn now(h: &Home, who: &Who, what: &str) -> Res<Turn> {
        take(&h.0, who, what, Duration::ZERO, &mut |_| panic!("no patience, no waiting"))
    }

    #[test]
    fn one_at_a_time_and_everybody_sees_who() {
        let h = Home::new("one");
        assert_eq!(look(&h.0), Look::default());
        let t = now(&h, &claude(), "backing up").unwrap();
        let seen = look(&h.0);
        assert_eq!(seen.sign(), Some(("Claude Code: backing up".into(), true)));
        let no = now(&h, &Who::Window, "app list").unwrap_err();
        assert!(no.contains("Claude Code is busy (backing up), started just now"), "{no}");
        // Being refused and looking change nothing for the one who works.
        assert_eq!(look(&h.0), seen);
        drop(t);
        assert_eq!(look(&h.0), Look::default());
        // A person in a terminal is seen while it lasts, and not kept.
        let t = now(&h, &Who::Terminal, "unlocking").unwrap();
        assert_eq!(look(&h.0).sign(), Some(("A terminal: unlocking".into(), true)));
        drop(t);
        assert_eq!(look(&h.0), Look::default());
    }

    #[test]
    fn waits_for_its_turn() {
        let h = Home::new("wait");
        let t = now(&h, &Who::Window, "app list").unwrap();
        let (home, mut told) = (h.0.clone(), 0);
        let end = std::thread::spawn(move || {
            sleep(Duration::from_millis(500));
            drop(t);
        });
        let t = take(&home, &claude(), "listing apps", Duration::from_secs(20), &mut |why| {
            told += 1;
            why.contains("The window")
        });
        end.join().unwrap();
        assert!(t.is_ok() && told > 0);
        // The person closes the window, or presses Stop.
        assert_eq!(take(&home, &Who::Window, "x", Duration::from_secs(20), &mut |_| false).unwrap_err(), STOPPED);
    }

    #[test]
    fn a_killed_agent_does_not_work_for_ever() {
        let h = Home::new("killed");
        for next_command in [false, true] {
            // As a killed process leaves it: the system let go of its lock, the file stayed.
            let mut t = std::mem::ManuallyDrop::new(now(&h, &claude(), "root command: id").unwrap());
            unsafe { std::ptr::drop_in_place(&mut t._lock) };
            if next_command {
                drop(now(&h, &claude(), "listing apps").unwrap());
            }
            let l = look(&h.0);
            assert_eq!((l.now, l.done.len()), (None, 1));
            assert_eq!((&l.done[0].what[..], l.done[0].trouble.as_deref()), ("root command: id", Some("interrupted before finishing")));
            fs::remove_file(h.0.join("agents")).unwrap();
        }
    }

    #[test]
    fn the_list_keeps_its_form_and_size() {
        let h = Home::new("list");
        note(&h.0, "Codex\t\u{1b}[31m", "root command: a\n\tb", Err("no\nanswer\tthere"));
        note(&h.0, "Codex", "listing apps", Ok(()));
        note(&h.0, "Codex", "listing apps", Err(""));
        fs::OpenOptions::new().append(true).open(h.0.join("agents")).unwrap().write_all(b"rubbish\n").unwrap();
        let l = look(&h.0);
        assert_eq!(l.done.len(), 3);
        assert_eq!((&l.done[0].name[..], &l.done[0].what[..], l.done[0].trouble.as_deref()), ("Codex31m", "root command: a b", Some("no answer there")));
        assert_eq!((l.done[1].trouble.as_deref(), l.done[2].trouble.as_deref()), (None, Some("failed")));
        assert_eq!(l.sign(), Some(("Codex: last active just now".into(), false)));
        #[cfg(unix)]
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(h.0.join("agents")).unwrap().permissions()) & 0o777, 0o600);
        for i in 0..600 {
            note(&h.0, "Codex", &format!("root command: {i} {}", "x".repeat(300)), Ok(()));
        }
        let l = look(&h.0);
        assert!(l.done.len() >= KEEP && fs::metadata(h.0.join("agents")).unwrap().len() <= LARGE);
        assert!(l.done.last().unwrap().what.starts_with("root command: 599 x") && l.done.last().unwrap().what.ends_with('…'));
    }

    #[test]
    fn an_agent_of_yesterday_is_not_around() {
        let old = Done { at: seconds() - AROUND - 1, name: "Codex".into(), what: "x".into(), trouble: None };
        assert_eq!(Look { now: None, done: vec![old.clone()] }.sign(), None);
        assert_eq!(ago(old.at), "1 h ago");
        assert_eq!((ago(seconds() - 125), ago(seconds() + 9), ago(seconds() - 90_000)), ("2 min ago".into(), "just now".into(), "yesterday".into()));
    }

    #[test]
    fn knows_agents_by_name() {
        let with = |said: Option<&str>, vars: &[(&str, &str)]| Who::from(said, |k| vars.iter().find(|v| v.0 == k).map(|v| v.1.to_string()));
        let agent = |n: &str| Who::Agent(n.into());
        assert_eq!(with(None, &[]), Who::Terminal);
        assert_eq!(with(Some("My helper"), &[("CLAUDECODE", "1")]), agent("My helper"));
        assert_eq!(with(None, &[("PHYDRE_AGENT", "Aider"), ("CLAUDECODE", "1")]), agent("Aider"));
        assert_eq!(with(None, &[("CLAUDECODE", "1"), ("AI_AGENT", "claude-code_2-1_agent")]), agent("Claude Code"));
        assert_eq!(with(None, &[("AI_AGENT", "goose_1-2_agent")]), agent("goose"));
        for (var, n) in [("OPENCODE", "OpenCode"), ("CODEX_THREAD_ID", "Codex"), ("GEMINI_CLI", "Gemini CLI"), ("CURSOR_AGENT", "Cursor"), ("AI_AGENT", "AI agent")] {
            assert_eq!(with(None, &[(var, "1")]), agent(n));
        }
        assert_eq!(with(Some("\t\n"), &[("CLAUDECODE", ""), ("AI_AGENT", "")]), Who::Terminal);
    }
}
