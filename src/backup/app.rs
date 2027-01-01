//! An app from the headset as an .mpk file on this computer. The headset keeps every file of an app
//! as it was in its package, but not the package's own signature. So the copy gets this computer's.
//! That is enough for script apps and for apps from the store, whose programs carry Magic Leap's
//! signature. Another developer's program needs a certificate that the headset does not keep there.
use super::{folder, set, sha1, size, take, text, way::Way, Talk};
use crate::{files, lumin, mldb, Res};
use ml1_mpk::{check::{self, App, Level}, manifest::full_name, sign};
use std::{collections::{BTreeMap, BTreeSet}, fs, io::{self, ErrorKind, Read, Write}, path::{Path, PathBuf}};

/// The packing happens in this computer's memory, takes some three times as much, and ends at 1 GiB.
const MOST: u64 = 900 << 20;

type Files = BTreeMap<String, Vec<u8>>;

/// So much data of its own is worth a word: the app may have fetched parts of itself.
const OWN: u64 = 20 << 20;

/// Why there is no copy of an app.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Why {
    TooLarge,
    /// Another developer's native app.
    Foreign,
    /// Part of the system, like on every headset.
    Preinstalled,
    /// The headset or this computer is too full for it.
    NoRoom,
    Failed,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Trouble {
    pub why: Why,
    pub text: String,
    /// The next app would fare no better.
    pub end: bool,
}

impl From<String> for Trouble {
    fn from(text: String) -> Trouble {
        Trouble { why: Why::Failed, text, end: false }
    }
}

fn no<T>(why: Why, text: String) -> Result<T, Trouble> {
    Err(Trouble { why, text, end: false })
}

/// This computer could not keep it.
fn here(text: String) -> Trouble {
    Trouble { why: Why::Failed, text, end: true }
}

/// An app on this computer.
pub struct Kept {
    pub path: PathBuf,
    pub title: String,
    /// Not there before.
    pub new: bool,
    pub bytes: u64,
    /// So much data of its own it has on the headset.
    pub own: u64,
    /// Links in its folder, which no package holds.
    pub links: usize,
    /// A folder of the copy may still be on the headset.
    pub left: bool,
    /// What to tell about it.
    pub text: String,
}

/// An app of the system has no files among the added ones, and its folder looks empty over USB.
pub fn preinstalled(app: &str) -> String {
    let game = if app == "com.magicleap.invaders" {
        " It only announces Dr. Grordbort's Invaders. The game itself came from Magic Leap's store under the same name, and it is not on this headset."
    } else {
        ""
    };
    format!("{app} came with the headset as a part of its system, so there is nothing to save: every headset with this system has it.{game}")
}

/// A line of `du` for the app's own data, for each person who uses the headset.
pub fn own_cmd(app: &str) -> String {
    format!("for d in /data/user/*/apps/{app};do [ -d $d ]&&du -sk $d;done")
}

/// The sizes in lines of `du`, in bytes.
pub fn sizes(out: &str) -> impl Iterator<Item = u64> + '_ {
    out.lines().filter_map(|l| l.split_once('\t')?.0.parse::<u64>().ok()).map(|k| k * 1024)
}

/// What to say about an app with this much data of its own.
pub fn own_data(own: u64) -> Option<String> {
    (own > OWN).then(|| format!("The app has {} of data of its own on the headset, which is not in the file: what it saved, and perhaps parts of itself that it downloaded after its first start. Without such parts the file alone may not be enough. Only a backup of the headset holds that data", size(own)))
}

/// What to say about an app with so many links.
pub fn no_links(n: usize) -> String {
    format!("{n} links in the app's folder are not in the file. That is unusual: try the copy before you remove the app")
}

/// The folder for these files, beside the backups.
pub fn place(backups: &Path) -> PathBuf {
    backups.join("Apps")
}

/// The app's files from the archive, each compared with the headset's own sum. `list`: what the
/// headset meant to put into it, one name in each line.
fn unpack(archive: &[u8], sums: &str, list: &str, inside: &str) -> Res<Files> {
    let (mut r, mut want, mut files) = (archive, set::parse_sha1(sums), Files::new());
    let inside = format!("{inside}/");
    let mut missing: BTreeSet<&str> = list.lines().collect();
    loop {
        let h = set::Head::read(&mut r)?;
        if h.name == "TRAILER!!!" {
            break;
        }
        let mut d = vec![];
        r.by_ref().take(h.size.next_multiple_of(4)).read_to_end(&mut d).map_err(|e| e.to_string())?;
        if (d.len() as u64) < h.size {
            return Err("the archive is cut short".into());
        }
        d.truncate(h.size as usize);
        missing.remove(&h.name[..]);
        if !h.is_file {
            continue;
        }
        if want.remove(&h.name) != Some(sha1(&d)) {
            return Err(format!("{} changed while it was copied. Try again", h.name));
        }
        files.insert(h.name.strip_prefix(&inside).ok_or("the headset sent another folder")?.into(), d);
    }
    let lost = want.keys().next().cloned().or(missing.first().map(|n| n.to_string()));
    match lost {
        Some(n) => Err(format!("{n} could not be read")),
        None => Ok(files),
    }
}

/// A package that a headset takes, its sum from before the check, and its title and version in one.
fn package(app: &str, files: Files) -> Result<(Vec<u8>, String, String), Trouble> {
    let e = |e: ml1_mpk::Error| format!("no file can be made from {app}: {e}");
    let plain = sign::pack_files(files.into_iter().collect()).map_err(e)?;
    let data = sign::sign(&plain, &lumin::identity()?).map_err(e)?;
    drop(plain);
    let sum = sha1(&data);
    let r = check::check(&data, &lumin::known_roots()).map_err(e)?;
    if r.manifest.package != app {
        return no(Why::Failed, format!("the headset sent {} instead of {app}", r.manifest.package));
    }
    if r.good() {
        return Ok((data, sum, full_name(&r.manifest.title, &r.manifest.version)));
    }
    let why: Vec<_> = r.lines.into_iter().filter(|l| l.0 == Level::Bad).map(|l| l.1).collect();
    match r.app {
        App::Native => no(Why::Foreign, format!("{} was not published in Magic Leap's store, but by a developer whose certificate the headset does not keep with the app. A copy could not be installed again, so nothing was saved. Keep the .mpk file that you installed it from. ({})", r.manifest.title, why.join("; "))),
        _ => no(Why::Failed, format!("a headset would not take a copy of {}, so nothing was saved: {}", r.manifest.title, why.join("; "))),
    }
}

/// "Angry Birds FPS 1.0.3.mpk", with nothing in it that a file system or a shell could misread.
fn name(app: &str, title: &str) -> String {
    let clean = |t: &str| t.chars().map(|c| if c.is_alphanumeric() || " .-_".contains(c) { c } else { ' ' }).collect::<String>().split_whitespace().collect::<Vec<_>>().join(" ");
    let title = clean(title);
    let title = title.trim_start_matches(['.', '-', ' ']);
    // Windows keeps some names for devices, whatever comes after the first dot.
    let first = title.split('.').next().unwrap_or("").trim().to_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL", "COM", "LPT"].iter().any(|d| first.strip_prefix(d).is_some_and(|r| r.chars().count() < 2));
    if title.is_empty() || device { app } else { title }.chars().take(100).collect::<String>().trim_end_matches(['.', ' ']).to_string() + ".mpk"
}

/// How many bytes of this file are not those of `data`, and where the first one is. In pieces: these
/// files are large, and the package is in memory already.
fn differs(path: &Path, data: &[u8]) -> io::Result<Option<(u64, u64)>> {
    let (mut f, mut buf) = (fs::File::open(path)?, vec![0; 1 << 20]);
    let (mut at, mut first, mut n) = (0, None, 0);
    loop {
        let k = f.read(&mut buf)?;
        if k == 0 {
            break;
        }
        let want = &data[at.min(data.len())..(at + k).min(data.len())];
        if buf[..k] != *want {
            for i in (0..k).filter(|i| want.get(*i) != Some(&buf[*i])) {
                first.get_or_insert((at + i) as u64);
                n += 1;
            }
        }
        at += k;
    }
    if at < data.len() {
        first.get_or_insert(at as u64);
        n += (data.len() - at) as u64;
    }
    Ok(first.map(|first| (n, first)))
}

/// After a copy that this computer spoiled. People remove an app once they have saved it.
const SPOILED: &str = "The copy was not kept, and the app on the headset is as it was: do not remove it. Restart this computer and check its memory and its disk before you save more, \
or choose a backup folder on another drive. \"phydre check FILE.mpk\" tells whether a copy that you saved before is still whole";

/// Is the file what was packed and checked? The headset's own sums were right before, so what goes
/// wrong here is this computer's (seen once, a user's Windows laptop, 2026-12-31).
fn proven(part: &Path, data: &[u8], sum: &str) -> Res<()> {
    let look = || differs(part, data).map_err(text(part));
    let bad = look()?;
    if sha1(data) != sum {
        return Err(format!("the copy changed in this computer's memory before it was saved. {SPOILED}"));
    }
    let Some((n, first)) = bad else { return Ok(()) };
    let again = if look()? == bad { "" } else { ", and a second look found something else" };
    Err(format!("this computer's disk did not give back what was written to it: {n} of {} bytes were wrong, the first at {first}{again}. {SPOILED}", data.len()))
}

/// Never overwrites: the same copy is there already, or this one gets a number. `sum`: of the data,
/// from when it was packed.
fn write(to: &Path, name: &str, data: &[u8], sum: &str) -> Res<(PathBuf, bool)> {
    let stem = name.trim_end_matches(".mpk");
    for n in 1.. {
        let path = to.join(if n == 1 { name.into() } else { format!("{stem} ({n}).mpk") });
        // An empty file takes the name first, so that nobody else's file can be there in the end.
        match files::private(&path) {
            Ok(_) => {}
            // Left by a copy that was cut off just here. There is nothing in it to lose.
            Err(e) if e.kind() == ErrorKind::AlreadyExists && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == 0) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if fs::metadata(&path).is_ok_and(|m| m.len() == data.len() as u64) && differs(&path, data).is_ok_and(|d| d.is_none()) && sha1(data) == sum {
                    return Ok((path, false));
                }
                continue;
            }
            Err(e) => return Err(text(&path)(e)),
        }
        // Whole or not at all: half an app must not pass for a copy.
        let part = to.join(format!("{}.part", super::token()));
        let r = files::private(&part).and_then(|mut f| f.write_all(data).and_then(|_| f.sync_all())).map_err(text(&part));
        let r = r.and_then(|_| proven(&part, data, sum));
        if let Err(e) = r.and_then(|_| fs::rename(&part, &path).map_err(text(&path))) {
            let _ = fs::remove_file(&part);
            // Ours, and still empty.
            let _ = fs::remove_file(&path);
            return Err(e);
        }
        return Ok((path, true));
    }
    unreachable!()
}

/// Saves the installed app `app` as a file in the folder `to`. Changes nothing on the headset. Needs
/// the root shell: no app may read another one's files.
pub fn save(t: &mut Talk, app: &str, to: &Path) -> Res<(PathBuf, String)> {
    one(t, app, to).map(|k| (k.path, k.text)).map_err(|e| e.text)
}

/// The same for one of many.
pub fn one(t: &mut Talk, app: &str, to: &Path) -> Result<Kept, Trouble> {
    // It goes into commands for a root shell.
    let app = mldb::app_id(app).map_err(|e| e.to_string())?;
    t.same()?;
    let inside = format!("data/app/{app}");
    // An added app goes before one of the system with the same name, which it replaces.
    let r = t.root(&format!(
        "if [ -f /{inside}/manifest.xml ];then grep -q ' /{inside}[/ ]' /proc/mounts&&echo MOUNT;du -sk /{inside};{};elif [ -d /system/ml-app/{app} ];then echo SYSTEM;else echo NONE;fi",
        own_cmd(app)
    ))?;
    let mut sizes = sizes(&r);
    let used = match (r.split_whitespace().next(), sizes.next()) {
        (Some("SYSTEM"), _) => return no(Why::Preinstalled, preinstalled(app)),
        // The copy would leave that out without a word.
        (Some("MOUNT"), _) => return no(Why::Failed, format!("a part of {app} lies on another disk of the headset, which this program does not know. Nothing was saved")),
        (Some("NONE"), _) => return no(Why::Failed, format!("{app} is not among the apps that were added to this headset")),
        (_, Some(n)) => n,
        _ => return no(Why::Failed, format!("unexpected answer: {}", r.trim())),
    };
    let own = sizes.sum();
    let (free, all) = take::room(t)?;
    if used > MOST {
        let backup = if free < all + take::SPARE { take::NO_ROOM } else { "A backup of the headset holds it too" };
        return no(Why::TooLarge, format!("{app} is too large to be saved as a file ({}, at most {}). {backup}", size(used), size(MOST)));
    }
    // The headset holds the archive while it is fetched.
    let need = used + take::SPARE;
    if free < need {
        return no(Why::NoRoom, format!("the headset needs {} of free space to pack this app, but only {} is available", size(need), size(free)));
    }
    folder(to).map_err(here)?;
    if let Some(here) = super::free(to).filter(|f| *f < used + (50 << 20)) {
        return no(Why::NoRoom, format!("not enough free space on this computer: only {} available", size(here)));
    }
    let (mut archive, mut sums, mut lists) = (vec![], String::new(), [String::new(), String::new()]);
    let r = take::fetch(t, &inside, &mut Way::new(used, 0), ["Preparing the copy", "the app", "Copying the app"], &mut |name, d| {
        if take::is_piece(name) {
            // The headset said how large the app is. The archive's own lines come on top.
            if archive.len() as u64 + d.len() as u64 > used + (64 << 20) {
                return Err("the headset sent much more than this app holds".into());
            }
            archive.extend(d);
        } else if name == "sha1" {
            sums = String::from_utf8_lossy(&d).into_owned();
        } else if let Some(i) = ["list", "clist"].iter().position(|n| *n == name) {
            lists[i] = String::from_utf8_lossy(&d).into_owned();
        }
        Ok(())
    });
    let clean = take::clean(t, r.is_ok());
    r?;
    t.go_on()?;
    t.watch.now(super::now("Checking the copy", "Packing the app again and checking it like before an install.", None));
    let files = unpack(&archive, &sums, &lists[1], &inside)?;
    drop(archive);
    t.go_on()?;
    let (data, sum, title) = package(app, files)?;
    t.go_on()?;
    let (path, new) = write(to, &name(app, &title), &data, &sum).map_err(here)?;
    let mut out = if new { format!("{title} saved ({}) to:\n{}", size(data.len() as u64), path.display()) } else { format!("The same copy of {title} is there already:\n{}", path.display()) };
    out += "\n\nThe file holds the app, but nothing that was saved in it. All its contents are the same as on the headset. If you also have the original file, keep that one too.";
    if let Some(note) = own_data(own) {
        out += &format!("\n\n{note}.");
    }
    // The second list has everything but links.
    let links = lists[0].lines().count().saturating_sub(lists[1].lines().count());
    if links > 0 {
        out += &format!("\n\n{}.", no_links(links));
    }
    if !clean {
        out += "\n\nA folder of this copy is still on the headset. The next backup removes it.";
    }
    Ok(Kept { path, title, new, bytes: data.len() as u64, own, links, left: !clean, text: out })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_for_files() {
        assert_eq!(name("com.a.b", "Angry Birds FPS 1.0.3"), "Angry Birds FPS 1.0.3.mpk");
        assert_eq!(name("com.a.b", "../a/b:\"c\" 1\n2"), "a b c 1 2.mpk");
        assert_eq!((name("com.a.b", "…"), name("com.a.b", "A.")), ("com.a.b.mpk".into(), "A.mpk".into()));
        assert_eq!(["CON", "nul.a 1.0", "Com1", "COM1.0", "lpt9 .txt", "Console 1", "Comet 1.0"].map(|t| name("com.a.b", t)), ["com.a.b.mpk", "com.a.b.mpk", "com.a.b.mpk", "com.a.b.mpk", "com.a.b.mpk", "Console 1.mpk", "Comet 1.0.mpk"]);
    }

    #[test]
    fn a_missing_file_is_noticed() {
        let mut a = vec![];
        let mut c = set::CpioWriter::new(&mut a);
        c.header("data/app/x", 0o40755, 1, 0).unwrap();
        c.file("data/app/x/f", 1, 2, &mut &b"hi"[..]).unwrap();
        c.finish().unwrap();
        let (sums, list) = (format!("{}  data/app/x/f\n", sha1(b"hi")), "data/app/x\ndata/app/x/f\n");
        assert_eq!(unpack(&a, &sums, list, "data/app/x").unwrap()["f"], b"hi");
        assert!(unpack(&a, &sums, &format!("{list}data/app/x/g\n"), "data/app/x").unwrap_err().contains("g could not be read"));
        assert!(unpack(&a, "", list, "data/app/x").is_err() && unpack(&a[..a.len() - 200], &sums, list, "data/app/x").is_err());
    }

    #[test]
    fn a_copy_never_replaces_another_file() {
        let dir = std::env::temp_dir().join(format!("ml1-app-write-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        folder(&dir).unwrap();
        let mut names = vec![];
        for (d, new) in [("one", true), ("one", false), ("two", true), ("two", false)] {
            let (p, n) = write(&dir, "A 1.mpk", d.as_bytes(), &sha1(d.as_bytes())).unwrap();
            assert_eq!((n, fs::read_to_string(&p).unwrap()), (new, d.into()));
            names.push(p.file_name().unwrap().to_str().unwrap().to_string());
        }
        assert_eq!(names, ["A 1.mpk", "A 1.mpk", "A 1 (2).mpk", "A 1 (2).mpk"]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no half file stays");
        // Somebody's own file with a name like ours stays as it is.
        fs::write(dir.join("B 1.part"), "mine").unwrap();
        write(&dir, "B 1.mpk", b"app", &sha1(b"app")).unwrap();
        assert_eq!(fs::read_to_string(dir.join("B 1.part")).unwrap(), "mine");
        // A copy that was cut off right after it took the name.
        fs::write(dir.join("C 1.mpk"), "").unwrap();
        assert_eq!(write(&dir, "C 1.mpk", b"app", &sha1(b"app")).unwrap(), (dir.join("C 1.mpk"), true));
        // Spoiled in memory after it was packed: nothing of it stays, not even the name.
        let e = write(&dir, "D 1.mpk", b"app", &sha1(b"apq")).unwrap_err();
        assert!(e.contains("memory") && e.contains("do not remove it") && !dir.join("D 1.mpk").exists(), "{e}");
        fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_disk_that_does_not_give_back_what_it_got() {
        let part = std::env::temp_dir().join(format!("ml1-app-disk-{}", std::process::id()));
        let good: Vec<u8> = (0..(2 << 20) + 5).map(|i| (i % 251) as u8).collect();
        let look = |on_disk: &[u8]| {
            fs::write(&part, on_disk).unwrap();
            (differs(&part, &good).unwrap(), proven(&part, &good, &sha1(&good)))
        };
        assert_eq!(look(&good), (None, Ok(())));
        let mut bad = good.clone();
        (bad[1_500_000], bad[2_000_000]) = (!bad[1_500_000], !bad[2_000_000]);
        let (d, r) = look(&bad);
        let e = r.unwrap_err();
        assert_eq!(d, Some((2, 1_500_000)));
        assert!(e.contains("2 of 2097157 bytes were wrong, the first at 1500000. ") && e.contains("do not remove it"), "{e}");
        assert_eq!(look(&good[..good.len() - 3]).0, Some((3, good.len() as u64 - 3)));
        assert_eq!(look(&[&good[..], b"xy"].concat()).0, Some((2, good.len() as u64)));
        assert_eq!(look(b"").0, Some((good.len() as u64, 0)));
        fs::remove_file(&part).unwrap();
    }

    /// Apps from a real backup: ML1_APPS=<folder with data.cpio and data.sha1>. Skipped without it.
    #[test]
    fn apps_of_a_real_backup() {
        let Some(dir) = std::env::var_os("ML1_APPS").map(PathBuf::from) else { return eprintln!("skipped: ML1_APPS is not set") };
        crate::tests::own_home();
        let set = set::Set::open(&dir).unwrap();
        let cpio = fs::read(dir.join("data.cpio")).unwrap();
        let mut good = 0;
        for app in set.tree.keys().filter_map(|p| p.strip_prefix("data/app/")).filter(|p| !p.contains('/')) {
            let inside = format!("data/app/{app}/");
            let files = set.content.iter().filter_map(|(p, c)| Some((p.strip_prefix(&inside)?.to_string(), cpio[c.0 as usize..][..c.1 as usize].to_vec()))).collect::<Files>();
            let n = files.len();
            match package(app, files) {
                Ok((d, _, title)) => {
                    good += 1;
                    eprintln!("{app}: {n} files, {} bytes: {}", d.len(), name(app, &title));
                }
                Err(e) => {
                    assert!(e.why == Why::Foreign && e.text.contains("not published in Magic Leap's store"), "{app}: {e:?}");
                    eprintln!("{app}: {n} files: {}", e.text);
                }
            }
        }
        assert!(good > 0);
    }
}
