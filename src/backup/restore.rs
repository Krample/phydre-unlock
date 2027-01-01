//! Puts files from a backup back into /data and /persist. It compares first and writes only what
//! differs, after a yes. Until the last step nothing is replaced: each new file waits next to its
//! place, checked; then `sync`; then only renames, because /data is mounted so that a power cut
//! would leave a freshly written file empty.
use super::{
    files_are, now, plan::{self, Action, Plan, Wish}, private, set::{self, Set, Tree}, sha1, size,
    take::{is_piece, published}, text, token, Saved, Talk, C1, CUT_OFF, DROP, PIECE,
};
use crate::{about::About, engine::STOPPED, Res};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{BufWriter, Read, Write},
    path::Path,
    time::Instant,
};

const SCRIPT: &str = include_str!("run.sh");
/// Our own folder on the headset, for root only.
const WORK: &str = "/data/local/ml1rs";
/// Files that go up before the headset is asked once to check them.
const BATCH: usize = 8;

/// What the person wants back.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct What {
    /// Only the factory's calibration, /persist.
    pub calibration: bool,
    /// Also files that a running program holds open.
    pub in_use: bool,
}

/// Copies files into our folder on the headset and checks them there.
fn put(t: &mut Talk, files: &[(&[u8], String)]) -> Res<()> {
    for batch in files.chunks(BATCH) {
        t.retry("the upload", |t| {
            let mut cmd = format!("umask 077;mkdir -p {WORK}/in;chmod 700 {WORK};n=0;");
            for (i, (data, name)) in batch.iter().enumerate() {
                t.push(data, &format!("ml1rs.{i}"))?;
                cmd += &format!("cat {DROP}/ml1rs.{i} >{WORK}/{name};rm -f {DROP}/ml1rs.{i};[ \"$(sha1sum <{WORK}/{name})\" = '{}  -' ]&&n=$((n+1));", sha1(data));
            }
            let r = t.root(&(cmd + "echo GOOD $n"))?;
            if r.contains(&format!("GOOD {}\n", batch.len())) { Ok(()) } else { Err(format!("the headset got something else: {}", r.trim())) }
        })?;
    }
    Ok(())
}

/// The script and its lists: the start of every look and every change.
fn put_lists(t: &mut Talk, items: &[(&str, &str)]) -> Res<()> {
    halt(t)?;
    let v: Vec<_> = items.iter().map(|(name, text)| (text.as_bytes(), name.to_string())).collect();
    put(t, &v)
}

/// Stops a step that still runs, for example one we lost sight of. It has a process group of its
/// own, so its child programs go too.
fn halt(t: &mut Talk) -> Res<()> {
    let r = t.root(&format!(
        "p=;[ -f {WORK}/pid ]&&read b p <{WORK}/pid;n=0;if [ \"$p\" ]&&[ \"$b\" = \"$(cat /proc/sys/kernel/random/boot_id)\" ];then \
while kill -9 -$p 2>/dev/null&&[ $n -lt 50 ];do n=$((n+1));sleep 0.2;done;fi;rm -f {WORK}/pid;[ $n -lt 50 ]&&echo HALTED"
    ))?;
    if r.contains("HALTED") { Ok(()) } else { Err(format!("an earlier step is still running on the headset: {}", r.trim())) }
}

/// Runs one step of run.sh beside the root shell and waits for its result.
fn step(t: &mut Talk, name: &str, stoppable: bool) -> Res<()> {
    let id = token();
    // Asked twice with the same word it starts once.
    let r = t.root(&format!(
        "[ \"$(cat {WORK}/go 2>/dev/null)\" = {id} ]||{{ echo {id} >{WORK}/go;rm -f {WORK}/st.{name};\
(R=/ W={WORK} O={C1}/rs setsid sh {WORK}/run.sh {name} </dev/null >{WORK}/out.{name} 2>&1;[ -f {WORK}/st.{name} ]||echo FAIL stopped early >{WORK}/st.{name}) & }};echo STARTED"
    ))?;
    if !r.contains("STARTED") {
        return Err(format!("{name} did not start: {}", r.trim()));
    }
    let start = Instant::now();
    while start.elapsed().as_secs() < 3 * 3600 {
        super::pause(5000);
        if stoppable {
            t.go_on()?;
        }
        // After a restart nothing runs any more, and no result will come.
        let r = t.root(&format!("cat {WORK}/st.{name} 2>/dev/null||{{ read b p <{WORK}/pid;[ \"$b\" = \"$(cat /proc/sys/kernel/random/boot_id)\" ]&&echo WAIT||echo LOST; }}"))?;
        match r.lines().next().unwrap_or("") {
            "OK" => return Ok(()),
            "WAIT" => {}
            // The first look can come before the script has said who it is.
            "LOST" if start.elapsed().as_secs() < 30 => {}
            "LOST" => return Err(format!("the headset restarted during the step \"{name}\"")),
            l => {
                let log = t.root(&format!("tail -n 5 {WORK}/out.{name}")).unwrap_or_default();
                return Err(format!("{}\n{}", l.trim_start_matches("FAIL "), log.trim_end_matches("rc=0\n").trim()).trim().to_string());
            }
        }
    }
    Err(format!("the step \"{name}\" takes too long"))
}

/// What a step published: lists, and an archive of old files.
struct Got {
    texts: BTreeMap<String, String>,
}

impl Got {
    fn text(&self, name: &str) -> Res<&str> {
        self.texts.get(name).map(|s| &s[..]).ok_or(format!("the headset did not make \"{name}\""))
    }
}

fn collect(t: &mut Talk, archive: Option<&Path>) -> Res<Got> {
    let list = published(&t.root(&format!("cat {WORK}/sums"))?)?;
    let mut got = Got { texts: BTreeMap::new() };
    let mut joined = archive.map(|p| private(p).map(|f| (p, f))).transpose()?;
    for (name, len, sum) in &list {
        let d = t.proven(&format!("rs/{name}"), *len, sum)?;
        match (&mut joined, is_piece(name)) {
            (Some((p, f)), true) => f.write_all(&d).map_err(text(p))?,
            _ => drop(got.texts.insert(name.clone(), String::from_utf8_lossy(&d).into_owned())),
        }
    }
    Ok(got)
}

/// Files that some process has open or mapped.
fn busy(open: &str, ino: &str) -> Res<BTreeSet<String>> {
    let (mut held, mut mapped) = (BTreeSet::new(), BTreeSet::new());
    for l in open.lines() {
        if let Some(p) = l.strip_prefix("F ") {
            held.insert(p.to_string());
        } else if let Some((dev, i)) = l.strip_prefix("M ").and_then(|r| r.split_once(' ')) {
            // /proc/PID/maps has hexadecimal major:minor; stat prints the kernel's packed number.
            if let Some((a, b)) = dev.split_once(':').and_then(|(a, b)| Some((u64::from_str_radix(a, 16).ok()?, u64::from_str_radix(b, 16).ok()?))) {
                mapped.insert(format!("{}:{i}", (b & 0xff) | (a << 8) | ((b & !0xff) << 12)));
            }
        }
    }
    let by_map: BTreeSet<String> = ino.lines().filter_map(|l| l.split_once(' ')).filter(|(id, _)| mapped.contains(*id)).map(|(_, p)| p.to_string()).collect();
    // The script holds one file open and is itself a running program: both must show up.
    if !held.iter().any(|p| p.ends_with("/control")) || !by_map.contains("/system/bin/sh") {
        return Err("the check for files in use does not work on this headset, so nothing is safe to replace".into());
    }
    held.extend(by_map);
    Ok(held)
}

struct Scope {
    scope: String,
    above: String,
}

/// The folders to compare, and those they are in.
fn scope(set: &Set, only: &[String]) -> Scope {
    let tops: Vec<String> = if only.is_empty() {
        // Everything whose folder is not in the backup itself; one of old files has no "data" entry.
        set.tree.keys().filter(|p| !p.rsplit_once('/').is_some_and(|(up, _)| set.tree.contains_key(up))).cloned().collect()
    } else {
        only.to_vec()
    };
    let mut above = BTreeSet::new();
    for t in &tops {
        let mut p = t.as_str();
        while let Some((up, _)) = p.rsplit_once('/') {
            above.insert(up.to_string());
            p = up;
        }
    }
    let above: Vec<_> = above.into_iter().filter(|a| !tops.iter().any(|t| plan::under(a, t))).collect();
    let lines = |v: &[String]| v.iter().map(|s| s.clone() + "\n").collect();
    Scope { scope: lines(&tops), above: lines(&above) }
}

/// What is on the headset now.
fn survey(t: &mut Talk, s: &Scope, stoppable: bool) -> Res<(Tree, Got)> {
    put_lists(t, &[("run.sh", SCRIPT), ("scope", &s.scope), ("above", &s.above)])?;
    step(t, "survey", stoppable)?;
    let got = collect(t, None)?;
    let (mut tree, _) = set::tree(got.text("meta")?, got.text("sha1")?)?;
    let ours = [WORK.to_string(), format!("{C1}/rs")];
    tree.retain(|p, _| !ours.iter().any(|o| plan::under(p, o.trim_start_matches('/'))));
    Ok((tree, got))
}

fn clean(t: &mut Talk) -> Res<()> {
    let r = t.root(&format!("rm -rf {WORK} {C1}/rs {DROP}/ml1rs.*;ls -d {WORK} {C1}/rs 2>/dev/null||echo CLEAN"))?;
    if r.contains("CLEAN") { Ok(()) } else { Err("temporary files are still on the headset".into()) }
}

/// Takes back what a restore left that was broken off. Files that it had exchanged already stay.
fn tidy(t: &mut Talk) -> Res<()> {
    halt(t)?;
    if t.root(&format!("[ -f {WORK}/man ]&&[ -f {WORK}/run.sh ]&&echo LEFT"))?.contains("LEFT") {
        step(t, "abort", false)?;
    }
    clean(t)
}

/// Every new folder and prepared file must have the planned owner, mode and label.
fn check_staged(acts: &[Action], meta: &str) -> Res<()> {
    let (got, _) = set::parse_meta(meta)?;
    for (i, a) in acts.iter().enumerate().filter(|(_, a)| a.act != 'A') {
        let m = got.get(&if a.act == 'D' { a.path.clone() } else { plan::beside(i, a) }).ok_or_else(|| format!("not prepared: {}", a.path))?;
        if (m.mode, m.uid, m.gid, &m.label) != (a.meta.mode, a.meta.uid, a.meta.gid, &a.meta.label) {
            return Err(format!("prepared with a wrong owner, mode or label: {}", a.path));
        }
    }
    Ok(())
}

/// The backup's files for this plan, in one archive for the headset.
fn write_archive(set: &Set, acts: &[Action], to: &Path) -> Res<()> {
    let mut c = set::CpioWriter::new(BufWriter::new(private(to)?));
    for (i, a) in acts.iter().enumerate().filter(|(_, a)| "FO".contains(a.act)) {
        if set.body_sha1(&a.path)? != a.want {
            return Err(format!("the backup's copy of {} does not match its own sum", a.path));
        }
        let (mut f, len, mtime) = set.body(&a.path)?;
        c.file(&plan::beside(i, a), mtime, len, &mut f)?;
    }
    c.finish()
}

fn upload(t: &mut Talk, archive: &Path) -> Res<()> {
    let mut f = File::open(archive).map_err(text(archive))?;
    let all = f.metadata().map_err(text(archive))?.len();
    let (free, _) = t.room()?;
    // For a moment: the pieces, the files next to their places, and the old ones.
    if free < all * 3 + (4 << 20) {
        return Err(format!("the headset only has {} free, and needs {} of temporary space", size(free), size(all * 3 + (4 << 20))));
    }
    let (mut n, mut done) = (0, 0u64);
    loop {
        t.go_on()?;
        let mut batch = vec![];
        while batch.len() < BATCH {
            let mut b = vec![];
            (&mut f).take(PIECE).read_to_end(&mut b).map_err(text(archive))?;
            if b.is_empty() {
                break;
            }
            batch.push((b, format!("in/p.{n:05}")));
            n += 1;
        }
        if batch.is_empty() {
            return Ok(());
        }
        done += batch.iter().map(|b| b.0.len() as u64).sum::<u64>();
        put(t, &batch.iter().map(|(b, n)| (&b[..], n.clone())).collect::<Vec<_>>())?;
        t.watch.now(now("Sending the files", format!("{} of {}. Nothing is replaced yet.", size(done), size(all)), Some(done as f32 / all.max(1) as f32)));
    }
}

/// Keeps what the last step will replace as a backup of its own, so this can be taken back.
fn keep_old(mut kept: Saved, acts: &[Action], survey: &Got) -> Res<Saved> {
    let dir = kept.files_dir();
    let touched: BTreeSet<&str> = acts.iter().map(|a| a.path.as_str()).collect();
    let pick = |t: &str, name: &dyn Fn(&str) -> Option<String>| -> String {
        // Folders above the compared ones can stand in the list twice.
        let mut seen = BTreeSet::new();
        t.lines().filter(|l| name(l).is_some_and(|n| touched.contains(&n[..]) && seen.insert(n))).map(|l| format!("{l}\n")).collect()
    };
    let write = |f: &str, t: String| private(&dir.join(f))?.write_all(t.as_bytes()).map_err(text(&dir));
    write("data.meta", pick(survey.text("meta")?, &|l| set::parse_meta(l).ok()?.0.into_keys().next()))?;
    write("data.sha1", pick(survey.text("sha1")?, &|l| Some(l.split_once("  ")?.1.to_string())))?;
    let cpio = dir.join("data.cpio");
    if fs::metadata(&cpio).map_or(0, |m| m.len()) == 0 {
        set::CpioWriter::new(private(&cpio)?).finish()?;
    }
    set::write_sums(&dir, &["data.cpio", "data.meta", "data.sha1"])?;
    let set = Set::open(&dir)?;
    for a in acts.iter().filter(|a| "FO".contains(a.act) && a.before != "-") {
        if set.body_sha1(&a.path)? != a.before {
            return Err(format!("{} changed while it was copied. A running app probably writes to it. Close all apps and try again", a.path));
        }
    }
    kept.files = true;
    kept.save()?;
    Ok(kept)
}

fn files_count(n: usize) -> String {
    if n == 1 { "1 file".into() } else { format!("{n} files") }
}

fn short(p: &Plan, set: &Set, from: &Saved) -> String {
    let mut s = format!("Headset {} · Backup from {}\n\n", from.serial, super::date(from.made));
    match (p.count("FO"), p.replaced()) {
        (0, _) if from.before => s += "Only file ownership and permissions go back; what is in the files now stays.",
        (0, _) => s += "Only file ownership and permissions will be updated; file contents already match the backup.",
        (n, 0) => s += &format!("{} will be written ({}).", files_count(n), size(p.bytes(set))),
        (n, old) => s += &format!("{} will be written ({}), replacing {} existing {}.", files_count(n), size(p.bytes(set)), old, if old == 1 { "file" } else { "files" }),
    }
    s += &format!(" {} files and folders already match the backup.", p.same);
    if let Some(v) = p.skipped.get(&plan::Skip::Open) {
        s += &format!(" {} in use and will not be touched.", files_are(v.len()));
    }
    s + "\n\nNothing will be deleted. Current files are backed up to this computer first so you can undo this restore."
}

/// Compares, asks, and writes. `home`: the headset's records; `root`: where the old files go.
pub fn restore(t: &mut Talk, from: &Saved, what: What, about: &About, home: &Path, root: &Path) -> Res<String> {
    run(t, from, what, about, home, root).map(|(_, text)| text)
}

/// Like [`restore`], also returning whether files were actually written (so callers do not parse text).
pub fn run(t: &mut Talk, from: &Saved, what: What, about: &About, home: &Path, root: &Path) -> Res<(bool, String)> {
    // Calibration of another headset would spoil this one's picture and tracking.
    if from.serial != t.serial {
        return Err(format!("this backup belongs to the headset {}, and {} is connected. Every headset has its own calibration and keys, so nothing is written", from.serial, t.serial));
    }
    if !from.files {
        return Err("this backup is not complete".into());
    }
    t.same()?;
    let release = t.lumin.release()?;
    if release != from.release {
        return Err(format!("this backup was made with another version of the system ({}), so nothing is written", from.release));
    }
    if about.serial != t.serial || Saved::load(&from.dir)? != *from {
        return Err("the headset or backup has changed. Select the backup again".into());
    }
    t.watch.now(now("Checking the backup", "Is every file in it as it was saved?", None));
    let set = Set::open(&from.files_dir())?;
    let only = if what.calibration { vec!["persist".to_string()] } else { vec![] };
    t.watch.now(now("Comparing with the headset", "Nothing is changed. With many files this takes a few minutes.\n\nLeave the cable in and keep the headset awake.", None));
    tidy(t)?;
    let sc = scope(&set, &only);
    let seen = survey(t, &sc, true).and_then(|(tree, got)| Ok((tree, busy(got.text("open")?, got.text("ino")?)?, got)));
    // Also after a stop. The error of the look says more than that of the cleaning.
    let cleaned = clean(t);
    let (tree, open, before) = seen?;
    cleaned?;
    let p = plan::make(&set, &tree, &open, &Wish { only: &only, replace_open: what.in_use, before: from.before });
    if !p.problems.is_empty() {
        return Err(format!("this backup does not fit the headset as it is now, so nothing was written:\n{}", p.problems.iter().take(8).cloned().collect::<Vec<_>>().join("\n")));
    }
    let in_use = p.skipped.get(&plan::Skip::Open).map_or(0, Vec::len);
    let left = if in_use > 0 { format!("\n\n{} in use and skipped. To replace those too, select \"Also replace files currently in use\".", files_are(in_use)) } else { String::new() };
    let mark = home.join(&t.serial).join(CUT_OFF);
    // Only what is still open after this one.
    let open_still = || match (mark.exists(), in_use) {
        (false, _) => "",
        (true, 0) => "\n\nAn earlier restore was cut off and is still not finished. Restore that whole backup again.",
        _ => "\n\nAn earlier restore was cut off and is still not finished. Close all apps, or select \"Also replace files currently in use\", and restore that whole backup again.",
    };
    if p.actions.is_empty() {
        if mark.exists() && finishes(&mark, from, what, in_use) {
            fs::remove_file(&mark).map_err(text(&mark))?;
        }
        return Ok((false, format!("Nothing to restore: {} files and folders already match the backup.{left}{}", p.same, open_still())));
    }
    if !t.watch.agree(&short(&p, &set, from), &plan::describe(&p, &set)) {
        return Err(STOPPED.into());
    }
    // The user may have switched headsets while reviewing the comparison.
    t.same()?;
    let kept = change(t, &set, &p, &before, &sc, about, &release, home, root, from, what)?;
    let done = match p.count("FO") {
        0 => "Ownership and permissions".into(),
        n => files_count(n),
    };
    Ok((true, format!("{done} restored and verified against the backup. Previous files were saved to:\n{}{left}{}\n\nRestart the headset now so running apps load the restored files.", kept.dir.display(), open_still())))
}

/// What the marker says about the restore that was cut off.
struct Mark {
    /// Empty if it was more than one: then no backup alone is "the same" any more.
    dir: String,
    calibration: bool,
    in_use: bool,
}

impl Mark {
    fn of(from: &Saved, what: What) -> Mark {
        Mark { dir: from.dir.file_name().and_then(|n| n.to_str()).unwrap_or("").into(), calibration: what.calibration, in_use: what.in_use }
    }

    /// What an old marker does not say counts as wanted.
    fn read(raw: &str) -> Mark {
        let value = |key: &str| raw.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim());
        Mark { dir: value("dir").unwrap_or("").into(), calibration: value("calibration") == Some("true"), in_use: value("in_use") != Some("false") }
    }

    /// Both are open: nothing that one of them wanted may be forgotten.
    fn and(self, other: Mark) -> Mark {
        let dir = if self.dir == other.dir { self.dir } else { String::new() };
        Mark { dir, calibration: self.calibration && other.calibration, in_use: self.in_use || other.in_use }
    }

    fn text(&self) -> String {
        format!("dir={}\ncalibration={}\nin_use={}\n", self.dir, self.calibration, self.in_use)
    }
}

/// Is the restore that was cut off finished once this one is? Any backup that holds everything can do
/// that, so that nobody is stuck without the first one. But not while files are left out that the first
/// one wanted to replace although they were in use.
fn finishes(mark: &Path, from: &Saved, what: What, in_use: usize) -> bool {
    let (open, this) = (Mark::read(&fs::read_to_string(mark).unwrap_or_default()), Mark::of(from, what));
    (!this.calibration || open.calibration) && (!from.before || !open.dir.is_empty() && open.dir == this.dir) && (in_use == 0 || !open.in_use)
}

#[allow(clippy::too_many_arguments)]
fn change(t: &mut Talk, set: &Set, p: &Plan, before: &Got, sc: &Scope, about: &About, release: &str, home: &Path, root: &Path, from: &Saved, what: What) -> Res<Saved> {
    let acts = &p.actions;
    t.watch.now(now("Preparing the files", "Nothing is replaced yet.", None));
    super::folder(root)?;
    let kept = Saved::new(root, about, release, true)?;
    super::folder(&kept.files_dir())?;
    let archive = kept.dir.join("new.cpio");
    let prepared = (|| -> Res<Saved> {
        write_archive(set, acts, &archive)?;
        put_lists(t, &[("run.sh", SCRIPT), ("man", &plan::manifest(acts)), ("att", &plan::attributes(acts, false)), ("att2", &plan::attributes(acts, true))])?;
        if acts.iter().any(|a| "FO".contains(a.act)) {
            upload(t, &archive)?;
        }
        t.watch.now(now("Preparing the files", "Every new file is written next to its place and checked. Nothing is replaced yet.", None));
        step(t, "stage", true)?;
        let got = collect(t, Some(&kept.files_dir().join("data.cpio")))?;
        check_staged(acts, got.text("meta")?)?;
        let open = busy(got.text("open")?, got.text("ino")?)?;
        if let Some(a) = acts.iter().find(|a| a.act == 'F' && open.contains(&a.path)) {
            return Err(format!("a program has opened {} meanwhile", a.path));
        }
        let kept = keep_old(kept.clone(), acts, before)?;
        t.go_on()?;
        t.same()?;
        Ok(kept)
    })();
    let _ = fs::remove_file(&archive);
    let kept = match prepared {
        Ok(k) => k,
        Err(e) => {
            let _ = fs::remove_dir_all(&kept.dir);
            return Err(match (tidy(t), e == STOPPED) {
                (Ok(()), true) => e,
                (Ok(()), _) => format!("{e}\nNo file was replaced"),
                (Err(two), _) => format!("{e}\nNo file was replaced, but some temporary files are still on the headset ({two}). The next restore removes them"),
            });
        }
    };
    // From here on it goes through to the end.
    let mark = home.join(&t.serial).join(CUT_OFF);
    let finishes = !mark.exists() || finishes(&mark, from, what, p.skipped.get(&plan::Skip::Open).map_or(0, Vec::len));
    // If this one is cut off as well, both are open.
    let earlier = if mark.exists() { Some(fs::read_to_string(&mark).map_err(text(&mark))?) } else { None };
    let both = match &earlier {
        Some(raw) => Mark::read(raw).and(Mark::of(from, what)),
        None => Mark::of(from, what),
    };
    crate::files::replace(&mark, &both.text()).map_err(text(&mark))?;
    t.watch.now(now("Putting the files in their places", "Do not unplug the headset or switch it off now. This takes a moment.", None));
    let half = |e: String| format!("{e}\nSome files may be exchanged already, others not. Restore the same backup once more: it goes on with what is missing. The old files are in {}", kept.dir.display());
    step(t, "commit", false).map_err(half)?;
    t.watch.now(now("Comparing once more", "Is every file as in the backup?", None));
    let (now_there, _) = survey(t, sc, false).map_err(half)?;
    let good = |a: &Action| {
        now_there.get(&a.path).is_some_and(|n| {
            let m = &n.meta;
            (m.mode, m.uid, m.gid, &m.label) == (a.meta.mode, a.meta.uid, a.meta.gid, &a.meta.label) && (a.want == "-" || n.sha1.as_deref() == Some(&a.want))
        })
    };
    let bad: Vec<&str> = acts.iter().filter(|a| !good(a)).map(|a| &a.path[..]).chain(now_there.keys().filter(|p| p.contains("/.ml1rs-")).map(|p| &p[..])).collect();
    clean(t).map_err(half)?;
    if !bad.is_empty() {
        return Err(half(format!("{} files are not as in the backup, the first is {}", bad.len(), bad[0])));
    }
    match earlier {
        // This one is done. What the earlier one still needs stays as it was.
        Some(raw) if !finishes => crate::files::replace(&mark, &raw).map_err(text(&mark))?,
        _ => fs::remove_file(&mark).map_err(text(&mark))?,
    }
    Ok(kept)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staged_files_are_compared() {
        let meta = set::Meta { kind: '?', mode: 0o700, uid: 1, gid: 2, label: "u:o:x:s0".into() };
        let act = |act, path: &str, mode| Action { act, path: path.into(), meta: set::Meta { mode, ..meta.clone() }, want: "-".into(), before: "-".into() };
        let acts = [act('D', "data/a", 0o700), act('F', "data/a/f", 0o600)];
        let (d, f) = ("drwx------ 2 1 2 u:o:x:s0 4096 1970-01-01 00:00 data/a\n", "-rw------- 1 1 2 u:o:x:s0 5 1970-01-01 00:00 data/a/.ml1rs-000001\n");
        assert!(check_staged(&acts, &format!("{d}{f}")).is_ok());
        assert!(check_staged(&acts, d).is_err() && check_staged(&acts, f).is_err());
        assert!(check_staged(&acts, &format!("{d}{}", f.replace("x:s0", "y:s0"))).is_err());
        assert!(check_staged(&acts, &format!("{d}{}", f.replace("-rw-", "-r--"))).is_err());
    }

    #[test]
    fn files_in_use_need_their_controls() {
        // Device 259:7 is 103:07 in maps and 66311 in stat; 8:39 is 08:27 and 2087.
        let ino = "66311:12 data/a\n2087:12 data/b\n2087:13 data/c d\n1:5 /data/local/ml1rs/control\n1:6 /system/bin/sh\n";
        let ctl = "F /data/local/ml1rs/control\nM 00:01 6\n";
        assert_eq!(busy(&format!("{ctl}M 08:27 12\nF data/c d\n"), ino).unwrap().into_iter().filter(|p| p.starts_with("data")).collect::<Vec<_>>(), ["data/b", "data/c d"]);
        assert!(busy(&format!("{ctl}M 103:07 12\n"), ino).unwrap().contains("data/a"));
        for broken in ["", "F /data/local/ml1rs/control\n", "M 00:01 6\n", "F data/a\nM 00:01 6\n"] {
            assert!(busy(broken, ino).is_err(), "{broken}");
        }
    }
}
