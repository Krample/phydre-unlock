//! An app from the headset as an .mpk file on this computer. The headset keeps every file of an app
//! as it was in its package, but not the package's own signature. So the copy gets this computer's.
//! That is enough for script apps and for apps from the store, whose programs carry Magic Leap's
//! signature. Another developer's program needs a certificate that the headset does not keep there.
use super::{folder, set, sha1, size, take, text, way::Way, Talk};
use crate::{files, lumin, mldb, Res};
use ml1_mpk::{check::{self, App, Level}, manifest::full_name, sign};
use std::{collections::{BTreeMap, BTreeSet}, fs, io::{ErrorKind, Read, Write}, path::{Path, PathBuf}};

/// The packing happens in this computer's memory, takes some three times as much, and ends at 1 GiB.
const MOST: u64 = 900 << 20;

type Files = BTreeMap<String, Vec<u8>>;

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

/// A package that a headset takes, with its title and version in one.
fn package(app: &str, files: Files) -> Res<(Vec<u8>, String)> {
    let e = |e: ml1_mpk::Error| format!("no file can be made from {app}: {e}");
    let plain = sign::pack_files(files.into_iter().collect()).map_err(e)?;
    let data = sign::sign(&plain, &lumin::identity()?).map_err(e)?;
    drop(plain);
    let r = check::check(&data, &lumin::known_roots()).map_err(e)?;
    if r.manifest.package != app {
        return Err(format!("the headset sent {} instead of {app}", r.manifest.package));
    }
    if r.good() {
        return Ok((data, full_name(&r.manifest.title, &r.manifest.version)));
    }
    let why: Vec<_> = r.lines.into_iter().filter(|l| l.0 == Level::Bad).map(|l| l.1).collect();
    Err(match r.app {
        App::Native => format!("{} was not published in Magic Leap's store, but by a developer whose certificate the headset does not keep with the app. A copy could not be installed again, so nothing was saved. Keep the .mpk file that you installed it from. ({})", r.manifest.title, why.join("; ")),
        _ => format!("a headset would not take a copy of {}, so nothing was saved: {}", r.manifest.title, why.join("; ")),
    })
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

/// Never overwrites: the same copy is there already, or this one gets a number.
fn write(to: &Path, name: &str, data: &[u8]) -> Res<(PathBuf, bool)> {
    let stem = name.trim_end_matches(".mpk");
    for n in 1.. {
        let path = to.join(if n == 1 { name.into() } else { format!("{stem} ({n}).mpk") });
        // An empty file takes the name first, so that nobody else's file can be there in the end.
        match files::private(&path) {
            Ok(_) => {}
            // Left by a copy that was cut off just here. There is nothing in it to lose.
            Err(e) if e.kind() == ErrorKind::AlreadyExists && fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == 0) => {}
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                if fs::metadata(&path).is_ok_and(|m| m.len() == data.len() as u64) && fs::read(&path).is_ok_and(|d| d == data) {
                    return Ok((path, false));
                }
                continue;
            }
            Err(e) => return Err(text(&path)(e)),
        }
        // Whole or not at all: half an app must not pass for a copy.
        let part = to.join(format!("{}.part", super::token()));
        let r = files::private(&part).and_then(|mut f| f.write_all(data).and_then(|_| f.sync_all())).map_err(text(&part));
        let r = r.and_then(|_| fs::read(&part).map_err(text(&part))).and_then(|d| if d == data { Ok(()) } else { Err(format!("{} did not arrive whole on this disk", part.display())) });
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
    // It goes into commands for a root shell.
    let app = mldb::app_id(app)?;
    t.same()?;
    let inside = format!("data/app/{app}");
    let r = t.root(&format!("if [ -f /{inside}/manifest.xml ];then du -sk /{inside};else echo NONE;fi"))?;
    let used = match r.split_whitespace().next().map(str::parse::<u64>) {
        Some(Ok(k)) => k * 1024,
        _ if r.starts_with("NONE") => return Err(format!("{app} is not among the apps that were added to this headset")),
        _ => return Err(format!("unexpected answer: {}", r.trim())),
    };
    if used > MOST {
        let (free, all) = t.room()?;
        let backup = if free < all + take::SPARE { take::NO_ROOM } else { "A backup of the headset holds it too" };
        return Err(format!("{app} is too large to be saved as a file ({}, at most {}). {backup}", size(used), size(MOST)));
    }
    // The headset holds the archive while it is fetched.
    let (free, need) = (t.room()?.0, used + take::SPARE);
    if free < need {
        return Err(format!("the headset needs {} of free space to pack this app, but only {} is available", size(need), size(free)));
    }
    folder(to)?;
    if let Some(here) = super::free(to).filter(|f| *f < used + (50 << 20)) {
        return Err(format!("not enough free space on this computer: only {} available", size(here)));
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
    t.watch.now(super::now("Checking the copy", "Packing the app again and checking it like before an install.", None));
    let files = unpack(&archive, &sums, &lists[1], &inside)?;
    drop(archive);
    let (data, title) = package(app, files)?;
    let (path, new) = write(to, &name(app, &title), &data)?;
    let mut out = if new { format!("{title} saved ({}) to:\n{}", size(data.len() as u64), path.display()) } else { format!("The same copy of {title} is there already:\n{}", path.display()) };
    out += "\n\nThe file holds the app, but nothing that was saved in it. All its contents are the same as on the headset. If you also have the original file, keep that one too.";
    // The second list has everything but links, which no package holds.
    let links = lists[0].lines().count().saturating_sub(lists[1].lines().count());
    if links > 0 {
        out += &format!("\n\n{links} links in the app's folder are not in the file. That is unusual: try the copy before you remove the app.");
    }
    if !clean {
        out += "\n\nA folder of this copy is still on the headset. The next backup removes it.";
    }
    Ok((path, out))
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
            let (p, n) = write(&dir, "A 1.mpk", d.as_bytes()).unwrap();
            assert_eq!((n, fs::read_to_string(&p).unwrap()), (new, d.into()));
            names.push(p.file_name().unwrap().to_str().unwrap().to_string());
        }
        assert_eq!(names, ["A 1.mpk", "A 1.mpk", "A 1 (2).mpk", "A 1 (2).mpk"]);
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2, "no half file stays");
        // Somebody's own file with a name like ours stays as it is.
        fs::write(dir.join("B 1.part"), "mine").unwrap();
        write(&dir, "B 1.mpk", b"app").unwrap();
        assert_eq!(fs::read_to_string(dir.join("B 1.part")).unwrap(), "mine");
        // A copy that was cut off right after it took the name.
        fs::write(dir.join("C 1.mpk"), "").unwrap();
        assert_eq!(write(&dir, "C 1.mpk", b"app").unwrap(), (dir.join("C 1.mpk"), true));
        fs::remove_dir_all(&dir).unwrap();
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
                Ok((d, title)) => {
                    good += 1;
                    eprintln!("{app}: {n} files, {} bytes: {}", d.len(), name(app, &title));
                }
                Err(e) => {
                    assert!(e.contains("not published in Magic Leap's store"), "{app}: {e}");
                    eprintln!("{app}: {n} files: {e}");
                }
            }
        }
        assert!(good > 0);
    }
}
