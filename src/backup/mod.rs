//! Copies of a headset on this computer, and the way back. Everything goes through the root shell of
//! a running Lumin. A backup holds the files of /data and of /persist (the factory's calibration)
//! and, if wanted, images of the partitions. Only files are ever put back, never a partition.
pub mod app;
pub mod apps;
pub mod images;
pub mod plan;
pub mod restore;
pub mod set;
pub mod take;
#[cfg(test)]
pub mod tests;
#[cfg(test)]
mod vm;
mod way;
pub mod whole;

use crate::{about::About, engine::STOPPED, files, lumin::Lumin, words::Now, Res};
use sha1::{Digest, Sha1};
use std::{fs, io, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime}};

/// Where the root shell leaves what this computer reads, as root sees it.
pub use crate::mldb::ROOT_HOME as C1;
/// Uploads arrive here. Every app can read this folder, so files leave it at once.
pub const DROP: &str = "/data/local/tmp";
/// Largest file that goes over the cable in one piece.
pub const PIECE: u64 = 8 << 20;
/// The headset gives no answer of the root shell after three minutes; longer work runs beside it.
const ROOT_SECONDS: u64 = 170;

/// Who watches: the window or the command line.
pub trait Watch {
    fn now(&mut self, n: Now);
    fn say(&mut self, text: String);
    /// Shows what would be written, in short and in full.
    fn agree(&mut self, short: &str, long: &str) -> bool;
    fn stopped(&mut self) -> bool;
}

pub fn sha1(d: &[u8]) -> String {
    crate::hex::to(&Sha1::digest(d))
}

fn text(p: &Path) -> impl Fn(io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

/// A new file for its owner only, in the place of an old one.
fn private(p: &Path) -> Res<fs::File> {
    match fs::remove_file(p) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(text(p)(e)),
        _ => files::private(p).map_err(text(p)),
    }
}

/// A folder for its owner only, with all that lead to it.
fn folder(p: &Path) -> Res<()> {
    let mut b = fs::DirBuilder::new();
    b.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut b, 0o700);
    b.create(p).map_err(text(p))
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(if cfg!(test) { ms / 1000 } else { ms }));
}

fn now(title: &str, text: impl Into<String>, done: Option<f32>) -> Now {
    Now { title: title.into(), text: text.into(), done, pace: None }
}

/// "1 file is", "3 files are"
pub fn files_are(n: usize) -> String {
    if n == 1 { "1 file is".into() } else { format!("{n} files are") }
}

/// "1.2 GB"
pub fn size(bytes: u64) -> String {
    match bytes {
        0..=999_999 => format!("{} kB", bytes.div_ceil(1000)),
        1_000_000..=999_999_999 => format!("{} MB", bytes / 1_000_000),
        _ => format!("{:.1} GB", bytes as f64 / 1e9),
    }
}

/// Holds the headset awake, though nobody wears it. It ends by itself after ten minutes, so nothing
/// has to be put back when the cable or this program goes away. No setting changes.
const HOLD: &str = "echo 'phydre_unlock 600000000000' >/sys/power/wake_lock&&echo HELD";
/// Renewed this often, in seconds.
const RENEW: u64 = 120;

/// The title while a job waits for the headset. The window makes it stand out.
pub const LOST: &str = "Headset disconnected";

/// How a person stops the headset's sleep.
pub const NO_SLEEP: &str = "On the headset, open Settings > Device > Sleep and turn sleep off. Turn it back on afterward.";

/// The headset during a long job: patient when the cable comes out or it falls asleep, and certain
/// that it is still the same one.
pub struct Talk<'a> {
    pub lumin: &'a mut dyn Lumin,
    pub watch: &'a mut dyn Watch,
    pub serial: String,
    /// When its sleep was last held off, and whether that works.
    held: Option<(Instant, bool)>,
    /// How often it went away, and for how long altogether.
    lost: usize,
    away: Duration,
}

impl<'a> Talk<'a> {
    pub fn new(lumin: &'a mut dyn Lumin, watch: &'a mut dyn Watch, serial: String) -> Self {
        Talk { lumin, watch, serial, held: None, lost: 0, away: Duration::ZERO }
    }

    /// Only a help: the work goes on without it.
    fn hold(&mut self) {
        if self.held.is_some_and(|(at, _)| at.elapsed().as_secs() < RENEW) {
            return;
        }
        let ok = self.lumin.root(HOLD, 30).is_ok_and(|r| r.contains("HELD"));
        if self.held.is_none_or(|(_, before)| before != ok) {
            self.watch.say(if ok { "Keeping the headset awake during this.".into() } else { format!("Could not keep the headset awake from here. {NO_SLEEP}") });
        }
        self.held = Some((Instant::now(), ok));
    }

    pub fn go_on(&mut self) -> Res<()> {
        if self.watch.stopped() { Err(STOPPED.into()) } else { Ok(()) }
    }

    pub fn same(&mut self) -> Res<()> {
        if self.lumin.serial()? == self.serial { Ok(()) } else { Err("this is another headset now".into()) }
    }

    /// Everything that goes through here may run twice: when the connection breaks nobody knows
    /// whether the headset had already acted.
    fn steady<R>(&mut self, mut f: impl FnMut(&mut dyn Lumin) -> Res<R>) -> Res<R> {
        let mut lost = 0;
        loop {
            // Each transfer opens a fresh connection. A swap between calls need not
            // produce a USB error, even if the previous transfer succeeded.
            match self.lumin.serial() {
                Ok(serial) if serial != self.serial => return Err("this is another headset now".into()),
                Ok(_) => self.hold(),
                Err(e) if lost < 6 => {
                    lost += 1;
                    self.wait_for_it(e)?;
                    continue;
                }
                Err(e) => return Err(e),
            }
            match f(self.lumin) {
                // What mldb::Error says about the cable.
                Err(e) if e.starts_with("USB: ") && lost < 6 => {
                    lost += 1;
                    self.wait_for_it(e)?;
                }
                r => return r,
            }
        }
    }

    fn wait_for_it(&mut self, why: String) -> Res<()> {
        self.watch.say(format!("Lost the headset ({why}). Waiting for it."));
        self.lost += 1;
        let again = if self.lost > 1 { format!("Disconnected {} times. ", self.lost) } else { String::new() };
        let shaky = if self.lost > 2 { format!("{}\n\n", crate::words::SHAKY) } else { String::new() };
        let text = format!("{again}{shaky}Check the cable. If the headset went to sleep, put it on briefly to wake it. The job will resume automatically and nothing is lost.\n\nTo prevent sleep: {NO_SLEEP}");
        let start = Instant::now();
        while start.elapsed().as_secs() < if cfg!(test) { 30 } else { 1800 } {
            self.go_on()?;
            match self.lumin.serial() {
                Ok(s) if s == self.serial => {
                    // Its bridge needs a moment after it shows up.
                    pause(5000);
                    self.watch.say("The headset is back.".into());
                    self.away += start.elapsed();
                    // It may have restarted, and then nothing holds it any more.
                    self.held = self.held.and_then(|(at, ok)| Some((at.checked_sub(Duration::from_secs(RENEW))?, ok)));
                    return Ok(());
                }
                Ok(_) => return Err("this is another headset now".into()),
                Err(_) => self.watch.now(now(LOST, &text[..], None)),
            }
            pause(2000);
        }
        Err(why)
    }

    pub fn root(&mut self, command: &str) -> Res<String> {
        self.steady(|l| l.root(command, ROOT_SECONDS))
    }
    /// Reads a file below [`C1`].
    pub fn pull(&mut self, name: &str) -> Res<Vec<u8>> {
        self.steady(|l| l.pull(name))
    }
    /// Puts a file into [`DROP`].
    pub fn push(&mut self, data: &[u8], name: &str) -> Res<()> {
        self.steady(|l| l.push(data, name))
    }

    pub fn retry<T>(&mut self, what: &str, mut f: impl FnMut(&mut Self) -> Res<T>) -> Res<T> {
        let mut last = String::new();
        for _ in 0..3 {
            match f(self) {
                Err(e) if e != STOPPED => last = e,
                r => return r,
            }
            self.go_on()?;
        }
        Err(format!("{what}: {last}"))
    }

    /// Reads a file and compares it with the size and sum that the headset gave.
    pub fn proven(&mut self, name: &str, len: u64, sum: &str) -> Res<Vec<u8>> {
        self.retry(name, |t| {
            let d = t.pull(name)?;
            if d.len() as u64 == len && sha1(&d) == sum { Ok(d) } else { Err("a piece arrived damaged".into()) }
        })
    }

    /// Removes what is ours from the headset, after work that ended well or not. Only after good
    /// work is it worth waiting for a cable.
    pub fn clean_up(&mut self, command: &str, well: bool) -> Res<String> {
        if well {
            self.root(command)
        } else {
            self.same()?;
            self.lumin.root(command, 60)
        }
    }

    /// Free room for /data on the headset, and how much is used: bytes.
    pub fn room(&mut self) -> Res<(u64, u64)> {
        self.room_after("")
    }

    /// The same, after these commands, which may run twice.
    fn room_after(&mut self, first: &str) -> Res<(u64, u64)> {
        let r = self.root(&format!("{first}df -k /data|tail -n 1"))?;
        let n = |i: usize| r.split_whitespace().nth(i).and_then(|w| w.parse::<u64>().ok()).map(|k| k * 1024);
        n(3).zip(n(2)).ok_or(format!("cannot read the headset's free room: {}", r.trim()))
    }
}

/// A word that marks one start of a job in the background, so that asking twice starts it once.
fn token() -> String {
    format!("{:016x}", rand::random::<u64>())
}

/// Free bytes for files in this folder of this computer.
pub fn free(p: &Path) -> Option<u64> {
    #[cfg(unix)]
    return rustix::fs::statvfs(p).ok().map(|s| s.f_bavail * s.f_frsize);
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        let mut n = 0u64;
        let ok = unsafe { windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW(wide.as_ptr(), &mut n, std::ptr::null_mut(), std::ptr::null_mut()) };
        return (ok != 0).then_some(n);
    }
}

pub fn seconds() -> u64 {
    SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |t| t.as_secs())
}

/// Year, month, day, hour, minute, second in UTC. The usual sum for the Gregorian calendar.
fn calendar(s: u64) -> [u64; 6] {
    let z = s / 86400 + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    [yoe + era * 400 + (month <= 2) as u64, month, doy - (153 * mp + 2) / 5 + 1, s / 3600 % 24, s / 60 % 60, s % 60]
}

/// "5 minutes ago", for a date that is only a number in UTC to most people.
pub fn ago(then: u64, now: u64) -> String {
    let s = now.saturating_sub(then);
    let (n, unit) = match s {
        0..=59 => return "just now".into(),
        60..=3599 => (s / 60, "minute"),
        3600..=86_399 => (s / 3600, "hour"),
        _ => (s / 86_400, "day"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
}

/// "2026-12-26 14:05 UTC"
pub fn date(s: u64) -> String {
    let [y, m, d, h, min, _] = calendar(s);
    format!("{y}-{m:02}-{d:02} {h:02}:{min:02} UTC")
}

/// "2026-12-26 14:05:09 UTC"
pub fn moment(s: u64) -> String {
    let [y, m, d, h, min, sec] = calendar(s);
    format!("{y}-{m:02}-{d:02} {h:02}:{min:02}:{sec:02} UTC")
}

/// "20261226-140509", for the name of a file or folder. In UTC.
pub fn stamp(s: u64) -> String {
    let [y, m, d, h, min, sec] = calendar(s);
    format!("{y}{m:02}{d:02}-{h:02}{min:02}{sec:02}")
}

const CARD: &str = "backup.txt";
/// In the headset's records while files are being exchanged. Outlives a stop and this program.
pub const CUT_OFF: &str = "restore-open";

/// One backup on this computer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Saved {
    pub dir: PathBuf,
    pub serial: String,
    pub name: String,
    pub release: String,
    pub made: u64,
    /// The files are complete.
    pub files: bool,
    /// Images of the partitions, see [`images::Extra::word`].
    pub images: String,
    /// The old files that a restore replaced.
    pub before: bool,
}

impl Saved {
    fn new(root: &Path, a: &About, release: &str, before: bool) -> Res<Saved> {
        let root = headset_dir(root, &a.serial)?;
        let mut made = seconds();
        let end = if before { "-before-restore" } else { "" };
        let dir = loop {
            let dir = root.join(format!("ml1-{}-{}{end}", a.serial, stamp(made)));
            if !dir.exists() {
                break dir;
            }
            made += 1;
        };
        folder(&dir)?;
        let s = Saved { dir, serial: a.serial.clone(), name: a.name.clone(), release: release.into(), made, before, ..Default::default() };
        // From the start: what a power cut leaves behind can then be seen and deleted here.
        s.save()?;
        Ok(s)
    }

    pub fn load(dir: &Path) -> Res<Saved> {
        let t = fs::read_to_string(dir.join(CARD)).map_err(|_| format!("{} is not a backup of this program", dir.display()))?;
        let mut s = Saved { dir: dir.into(), ..Default::default() };
        for (k, v) in t.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "serial" => s.serial = v.into(),
                "name" => s.name = v.into(),
                "release" => s.release = v.into(),
                "made" => s.made = v.parse().unwrap_or(0),
                "files" => s.files = v == "yes",
                "images" => s.images = v.into(),
                "before" => s.before = v == "yes",
                _ => {}
            }
        }
        if crate::about::usable(&s.serial) { Ok(s) } else { Err(format!("{}: the card of this backup is damaged", dir.display())) }
    }

    fn save(&self) -> Res<()> {
        let yes = |b| if b { "yes" } else { "no" };
        let line = |t: &str| t.replace(['\n', '\r'], " ");
        let t = format!(
            "A backup of a Magic Leap One, made with Phydre Unlock {}. It holds private data.\nserial={}\nname={}\nrelease={}\nmade={}\ndate={}\nfiles={}\nimages={}\nbefore={}\n",
            env!("CARGO_PKG_VERSION"), self.serial, line(&self.name), line(&self.release), self.made, date(self.made), yes(self.files), self.images, yes(self.before)
        );
        files::replace(&self.dir.join(CARD), &t).map_err(text(&self.dir))
    }

    pub fn files_dir(&self) -> PathBuf {
        self.dir.join("files")
    }
    pub fn images_dir(&self) -> PathBuf {
        self.dir.join("images")
    }

    pub fn bytes(&self) -> u64 {
        [self.files_dir(), self.images_dir()].iter().flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten()).filter_map(|e| e.metadata().ok()).map(|m| m.len()).sum()
    }

    /// It has everything that was asked for.
    pub fn complete(&self) -> bool {
        self.files && !self.before && !self.images.ends_with("part")
    }

    /// Deletes this backup from this computer, for good. Only what this program made in it; what
    /// somebody else put there stays. The caller holds a [`crate::turn::Turn`], so that nobody is just
    /// writing or reading it. `home`: the records, which know of a restore that was cut off.
    pub fn delete(&self, home: &Path) -> Res<String> {
        if Saved::load(&self.dir).ok().as_ref() != Some(self) {
            return Err("this backup has changed or is not there any more. Look at the list again".into());
        }
        if home.join(&self.serial).join(CUT_OFF).exists() {
            return Err(format!("a restore on headset {} was cut off and may still need this backup. Finish that restore first", self.serial));
        }
        let real = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir());
        if !real(&self.dir) {
            return Err(format!("{} is only a link. Delete it where it really is", self.dir.display()));
        }
        let size = size(self.bytes());
        // If this is cut off, the rest must not pass for a backup, and can be deleted again.
        Saved { files: false, images: String::new(), ..self.clone() }.save()?;
        for d in [self.files_dir(), self.images_dir()].iter().filter(|d| real(d)) {
            fs::remove_dir_all(d).map_err(text(d))?;
        }
        fs::remove_file(self.dir.join(CARD)).map_err(text(&self.dir))?;
        if fs::remove_dir(&self.dir).is_err() {
            return Ok(format!("Backup deleted ({size} freed). Other files in its folder were kept: {}", self.dir.display()));
        }
        // The headset's own folder too, but only an empty one goes.
        if let Some(up) = self.dir.parent().filter(|p| p.file_name().is_some_and(|n| n.to_str() == Some(&format!("ml1-{}", self.serial)))) {
            let _ = fs::remove_dir(up);
        }
        Ok(format!("Backup deleted ({size} freed)."))
    }

    /// In a few words.
    pub fn what(&self) -> &'static str {
        match (self.before, self.files, &self.images[..]) {
            (true, ..) => "previous files replaced by restore",
            (_, false, _) => "incomplete backup",
            (_, _, "yes") => "data, calibration, and all partitions",
            (_, _, "startup") => "data, calibration, kernel, and startup files",
            (_, _, "part" | "startup-part") => "data and calibration (partitions incomplete)",
            _ => "data and calibration",
        }
    }
}

/// Keep the serial in each dated folder's name too, so a copy is identifiable on its own.
pub fn headset_dir(root: &Path, serial: &str) -> Res<PathBuf> {
    if !crate::about::usable(serial) {
        return Err("cannot identify the headset by serial number".into());
    }
    Ok(root.join(format!("ml1-{serial}")))
}

/// The command line can list the whole library even with no headset connected.
pub fn list(root: &Path) -> Vec<Saved> {
    scan(root, None)
}

pub fn list_for(root: &Path, serial: &str) -> Vec<Saved> {
    scan(root, Some(serial))
}

/// Read older backups directly under the chosen folder and new ones one level deeper.
/// A folder name alone never establishes which headset a backup belongs to.
fn scan(root: &Path, serial: Option<&str>) -> Vec<Saved> {
    let mut v = Vec::new();
    for entry in fs::read_dir(root).into_iter().flatten().flatten() {
        let path = entry.path();
        if let Ok(b) = Saved::load(&path) {
            if serial.is_none_or(|s| s == b.serial) {
                v.push(b);
            }
            continue;
        }
        let name = entry.file_name();
        let Some(owner) = name.to_str().and_then(|n| n.strip_prefix("ml1-")) else { continue };
        if !crate::about::usable(owner) || serial.is_some_and(|s| s != owner) {
            continue;
        }
        for child in fs::read_dir(path).into_iter().flatten().flatten() {
            if let Ok(b) = Saved::load(&child.path()) {
                if b.serial == owner {
                    v.push(b);
                }
            }
        }
    }
    v.sort_by(|a, b| (b.made, &b.dir).cmp(&(a.made, &a.dir)));
    v
}

/// Where backups go: the last choice, or a folder that is easy to find.
pub fn root() -> PathBuf {
    let kept = fs::read_to_string(files::config().join("backups.txt")).ok().map(|t| PathBuf::from(t.trim()));
    kept.filter(|p| p.is_absolute()).unwrap_or_else(files::backups)
}

/// Is the folder for backups there, and how much room does it have? Only the usual one is made
/// when it is missing: any other one lies on a disk that is not plugged in, or was removed.
pub fn place(p: &Path) -> (bool, Option<u64>) {
    if p.is_dir() {
        return (true, free(p));
    }
    match p.parent() {
        Some(up) if p == files::backups() && up.is_dir() => (true, free(up)),
        _ => (false, None),
    }
}

pub fn set_root(p: &Path) -> Res<()> {
    files::replace(&files::config().join("backups.txt"), &p.to_string_lossy()).map_err(text(p))
}
