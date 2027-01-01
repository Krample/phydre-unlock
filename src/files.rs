//! Where this computer keeps the records and the key.
use crate::{backup, Res};
use std::{env, fs, io::{self, Write}, path::{Path, PathBuf}};

pub fn home() -> PathBuf {
    env::var_os("HOME").or_else(|| env::var_os("USERPROFILE")).unwrap_or_default().into()
}

fn folder(own: &str, windows: &str, usual: &str) -> PathBuf {
    if let Some(p) = env::var_os(own) {
        return p.into();
    }
    match env::var_os(windows) {
        Some(p) if cfg!(windows) => named(Path::new(&p)),
        _ => named(&home().join(usual)),
    }
}

/// Before 0.5.2 the program had another name. Its folder stays in use where there is one: it holds
/// the key that the headset trusts.
fn named(at: &Path) -> PathBuf {
    let (new, old) = (at.join("phydre"), at.join("ml1-unlock"));
    if !new.exists() && old.exists() { old } else { new }
}

/// One folder for each headset: what was read, what was changed. Holds its serial number.
pub fn records() -> PathBuf {
    folder("PHYDRE_RECORDS", "LOCALAPPDATA", ".local/share")
}
pub fn config() -> PathBuf {
    folder("PHYDRE_CONFIG", "APPDATA", ".config")
}

/// Backups are large and precious, so they lie where people look. A choice of theirs comes first.
pub fn backups() -> PathBuf {
    env::var_os("PHYDRE_BACKUPS").map_or_else(|| home().join("Magic Leap One backups"), PathBuf::from)
}

/// Why something new could not be made. Windows calls a folder in the way a file.
pub fn not_made(name: &str, e: io::Error) -> String {
    match e.kind() {
        io::ErrorKind::AlreadyExists => format!("{name} exists already; choose another name"),
        _ => format!("{name}: {e}"),
    }
}

/// A new file that only its owner can read.
pub fn private(path: &Path) -> io::Result<fs::File> {
    let mut o = fs::OpenOptions::new();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)
}

/// Whole or not at all. Makes the folder too.
pub fn replace(path: &Path, text: &str) -> io::Result<()> {
    fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
    let new = path.with_extension("new");
    fs::write(&new, text)?;
    fs::rename(new, path)
}

/// In a headset's folder from just before a change until its proof has come. So a warning outlives
/// a stop, an error, and this program.
pub const UNFINISHED: &str = "unfinished";

/// A headset with an open change. For the time when nobody knows yet which one is on the cable.
pub fn unfinished(home: &Path) -> Option<String> {
    let mut all: Vec<_> = fs::read_dir(home).into_iter().flatten().flatten().filter(|e| e.path().join(UNFINISHED).exists()).collect();
    all.sort_by_key(|e| e.file_name());
    all.first()?.file_name().into_string().ok()
}

/// "phydre-report-20261231-235744-UTC.txt". With the time in it, as in the names of backups, the
/// next one does not take the place of this one.
pub fn dated(what: &str) -> String {
    format!("phydre-{what}-{}-UTC.txt", backup::stamp(backup::seconds()))
}

/// Writes `text` into a new file of that kind in `folder`, never into one that is there.
pub fn save_new(folder: &Path, what: &str, text: &str) -> Res<PathBuf> {
    let name = dated(what);
    for n in 1..1000 {
        let path = folder.join(if n == 1 { name.clone() } else { name.replace(".txt", &format!("-{n}.txt")) });
        match private(&path) {
            Ok(mut f) => return f.write_all(text.as_bytes()).and_then(|_| f.sync_all()).map(|_| path.clone()).map_err(|e| format!("{}: {e}", path.display())),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(format!("{}: {e}", path.display())),
        }
    }
    Err(format!("too many files called {name}"))
}

/// The journal keeps seconds since 1970. For people: the date and time.
fn readable(journal: &str) -> String {
    journal.lines().map(|l| match l.split_once(' ').map(|(t, rest)| (t.parse::<u64>(), rest)) {
        // Since 2017, when there was no such headset yet.
        Some((Ok(t), rest)) if (1_500_000_000..100_000_000_000).contains(&t) => format!("[{}] {rest}\n", backup::moment(t)),
        _ => format!("{l}\n"),
    }).collect()
}

/// What happened, for a request for help: every headset's journal, without the serial number.
pub fn report(home: &Path, log: &[String]) -> String {
    let mut out = format!("Phydre Unlock {} on {}, {}\n\n{}\n", env!("CARGO_PKG_VERSION"), env::consts::OS, backup::moment(backup::seconds()), log.join("\n"));
    if let Some(t) = crate::driver::state() {
        out += &format!("\n--- Windows\n{t}");
    }
    let mut names: Vec<String> = fs::read_dir(home).into_iter().flatten().flatten().filter_map(|e| e.file_name().into_string().ok()).collect();
    names.sort();
    let mut count = 0;
    for n in &names {
        let dir = home.join(n);
        if !dir.is_dir() {
            continue;
        }
        let about = fs::read_to_string(dir.join("about.txt")).ok();
        let journal = fs::read_to_string(dir.join("journal.txt")).ok();
        if about.is_none() && journal.is_none() {
            continue;
        }
        count += 1;
        out += &format!("\n--- headset {count}\n");
        if let Some(a) = about {
            for l in a.lines().filter(|l| l.starts_with("name=") || l.starts_with("release=")) {
                out += &format!("{l}\n");
            }
        }
        if let Some(t) = journal {
            out += &readable(&t);
        }
    }
    if let Some(t) = crate::driver::notes() {
        out += &format!("\n--- Windows driver\n{t}");
    }
    redact(out, &names)
}

/// Export this session only. A support report additionally includes past journals.
pub fn session_log(home: &Path, lines: &[String]) -> String {
    let names: Vec<_> = fs::read_dir(home).into_iter().flatten().flatten()
        .filter_map(|entry| entry.file_name().into_string().ok()).collect();
    redact(lines.join("\n"), &names)
}

fn redact(mut out: String, names: &[String]) -> String {
    // Only redact 8+ char names (Magic Leap serials are 12 chars) so short non-serial files
    // in `home` like `agents` or `in-use` do not corrupt report text.
    for n in names.iter().filter(|n| n.len() >= 8) {
        out = out.replace(n.as_str(), "(serial number)");
    }
    let me = self::home();
    if me.as_os_str().len() > 1 {
        out = out.replace(&*me.to_string_lossy(), "~");
    }
    out
}

#[cfg(test)]
mod tests {
    /// Each report and log keeps its own file, also two within one second.
    #[test]
    fn a_report_never_replaces_another_one() {
        let name = super::dated("log");
        let (day, rest) = name.strip_prefix("phydre-log-").unwrap().split_at(8);
        assert!(day.starts_with("20") && rest.len() == "-235744-UTC.txt".len() && rest.ends_with("-UTC.txt"), "{name}");
        let at = std::env::temp_dir().join(format!("phydre-dated-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        std::fs::create_dir(&at).unwrap();
        let all: Vec<_> = ["one", "two", "three"].map(|t| (super::save_new(&at, "report", t).unwrap(), t)).into();
        assert!(all.iter().all(|(p, t)| std::fs::read_to_string(p).unwrap() == *t));
        assert_eq!(std::fs::read_dir(&at).unwrap().count(), 3);
        std::fs::remove_dir_all(&at).unwrap();
        assert!(super::save_new(&at, "report", "x").is_err(), "no folder");
    }

    #[test]
    fn the_journal_gets_dates_in_a_report() {
        assert_eq!(super::readable("1798743764 017 read: missed\n12 apples\nplain\n"), "[2026-12-31 19:02:44 UTC] 017 read: missed\n12 apples\nplain\n");
    }

    #[test]
    fn the_old_folder_stays_in_use() {
        let at = std::env::temp_dir().join(format!("phydre-names-{}", std::process::id()));
        assert_eq!(super::named(&at), at.join("phydre"));
        std::fs::create_dir_all(at.join("ml1-unlock")).unwrap();
        assert_eq!(super::named(&at), at.join("ml1-unlock"));
        std::fs::create_dir(at.join("phydre")).unwrap();
        assert_eq!(super::named(&at), at.join("phydre"));
        std::fs::remove_dir_all(at).unwrap();
    }

    #[test]
    fn report_includes_about_without_journal_and_redacts_serial() {
        let at = std::env::temp_dir().join(format!("phydre-report-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&at);
        let serial = "G0000M000000";
        std::fs::create_dir_all(at.join(serial)).unwrap();
        std::fs::write(
            at.join(serial).join("about.txt"),
            "name=Magic Leap One Creator Edition\nrelease=ml/phaedra_full/phaedra:0.98.20/A4C.220101.01/1:user/release-keys\ntrusts=yes\n",
        )
        .unwrap();
        let text = super::report(&at, &[format!("connected {serial}")]);
        assert!(text.contains("--- headset 1"), "{text}");
        assert!(text.contains("name=Magic Leap One Creator Edition"), "{text}");
        assert!(text.contains("release=ml/phaedra_full/phaedra:0.98.20/"), "{text}");
        assert!(!text.contains("trusts=yes"), "{text}");
        assert!(!text.contains(serial), "serial leaked: {text}");
        std::fs::remove_dir_all(at).unwrap();
    }
}
