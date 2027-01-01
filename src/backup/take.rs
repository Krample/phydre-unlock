//! The files of /data and /persist, read through the running system: on the storage they are
//! encrypted with keys that never leave the headset.
use super::{folder, images::Extra, private, set, size, text, token, way::Way, Saved, Talk, C1, PIECE};
use crate::{about::About, Res};
use sha1::{Digest, Sha1};
use std::{collections::BTreeMap, fs::{self, File}, io::{BufReader, Read, Write}, path::Path, time::Instant};

const SCRIPT: &str = include_str!("take.sh");

/// What has to stay free on the headset beside the archive.
pub const SPARE: u64 = 200 << 20;

/// The headset packs all its data at once, so the archive needs as much room as the data itself.
pub const NO_ROOM: &str = "A backup is not possible while the headset is more than about half full, because it first packs everything on the headset itself. \
Do not remove an app that you cannot get again. Most apps up to about 940 MB can be saved one by one, with \"Save a copy\" under Manage apps or with \"phydre save-app\"; what was saved in them is not in that copy";

/// What a backup holds.
const ALL: &str = "data persist";

/// Starts the packing beside the root shell; asked twice with the same word it starts once. `what`:
/// folders on the headset; they go to its shell as they are.
fn start_cmd(id: &str, what: &str) -> String {
    format!(
        "u={C1}/ud;if [ \"$(cat $u.id 2>/dev/null)\" != {id} ];then\n{}\nrm -rf {OLD}/ud {OLD}/bk\nmkdir $u&&chmod 700 $u||exit 1\ncat >$u.sh <<'END'\n{SCRIPT}END\necho {id} >$u.id\n\
         d={C1} w='{what}' setsid sh $u.sh </dev/null >/dev/null 2>&1 &\nfi\necho STARTED",
        CLEAN
    )
}

/// Ends a packing that still runs, with its child programs, and removes what it made. A process
/// number only counts since the same start of the headset.
const CLEAN: &str = "u=/data/user/1/apps/com.magicleap.dcapairing/documents/C1/ud;p=;[ -f $u.pid ]&&read b p <$u.pid;\
if [ \"$p\" ]&&[ \"$b\" = \"$(cat /proc/sys/kernel/random/boot_id)\" ];then n=0;while kill -9 -$p 2>/dev/null&&[ $n -lt 50 ];do n=$((n+1));sleep 0.2;done;fi;\
rm -rf $u $u.pid $u.id $u.sh $u.s";

/// Where versions up to 0.6.1 packed. A backup that was cut off there must not end up in this one.
const OLD: &str = "/data/user/1/apps/com.magicleap.invaders/documents/C1";

/// Free and used room for /data, once nothing of an earlier copy that was cut off lies there any more.
/// It would count twice: as data to pack, and as room that is missing for it. Only before a new copy.
pub fn room(t: &mut Talk) -> Res<(u64, u64)> {
    t.room_after(&format!("{CLEAN};rm -rf {OLD}/ud {OLD}/bk {C1}/bk;"))
}

fn poll_cmd() -> String {
    format!(
        "u={C1}/ud;p=;[ -f $u.pid ]&&read b p <$u.pid;if [ -f $u/ready ];then echo READY;cat $u/sums;\
elif [ \"$p\" ]&&[ \"$b\" = \"$(cat /proc/sys/kernel/random/boot_id)\" ]&&kill -0 $p 2>/dev/null;then echo \"WAIT $(ls $u|wc -l)\";else echo GONE;fi"
    )
}

/// The files that a step has published for us: name, size, sum.
pub fn published(out: &str) -> Res<Vec<(String, u64, String)>> {
    let mut v = vec![];
    for l in out.lines().filter(|l| l.starts_with("F ")) {
        let f: Vec<&str> = l.split(' ').collect();
        let n = f.get(2).and_then(|n| n.parse().ok());
        match (f.len(), n) {
            (4, Some(n)) if !f[1].is_empty() && f[1].bytes().all(|b| b.is_ascii_alphanumeric()) && f[3].len() == 40 => v.push((f[1].into(), n, f[3].into())),
            _ => return Err(format!("unexpected line from the headset: {l}")),
        }
    }
    Ok(v)
}

/// The archive's pieces are called xaaa, xaab, ... and come in this order.
pub fn is_piece(name: &str) -> bool {
    name.len() == 4 && name.starts_with('x')
}

/// Reads the whole archive: how many entries, and the sum of each file.
fn read_cpio(mut r: impl Read) -> Res<(usize, BTreeMap<String, String>)> {
    let (mut n, mut files, mut buf) = (0, BTreeMap::new(), vec![0u8; 1 << 16]);
    let e = |e: std::io::Error| format!("the archive is cut short: {e}");
    loop {
        let h = set::Head::read(&mut r)?;
        if h.name == "TRAILER!!!" {
            return Ok((n, files));
        }
        let (mut left, mut s) = (h.size, Sha1::new());
        while left > 0 {
            let k = left.min(buf.len() as u64) as usize;
            r.read_exact(&mut buf[..k]).map_err(e)?;
            s.update(&buf[..k]);
            left -= k as u64;
        }
        r.read_exact(&mut buf[..((4 - h.size % 4) % 4) as usize]).map_err(e)?;
        if h.is_file {
            files.insert(h.name, crate::hex::to(&s.finalize()));
        }
        n += 1;
    }
}

/// Files whose copy differs from the headset's sum, or that only one side has. Lumin goes on
/// writing its logs and lists meanwhile, so a few are normal.
fn compare(files: &BTreeMap<String, String>, sums: &str) -> Vec<String> {
    let want = set::parse_sha1(sums);
    let mut bad: Vec<String> = files
        .iter()
        .filter_map(|(n, h)| match want.get(n) {
            Some(w) if w == h => None,
            Some(_) => Some(format!("changed\t{n}")),
            None => Some(format!("no-hash\t{n}")),
        })
        .collect();
    bad.extend(want.keys().filter(|n| !files.contains_key(*n)).map(|n| format!("not-archived\t{n}")));
    bad
}

/// Packs these folders on the headset and fetches the archive's pieces and the lists. The caller has
/// looked for room, and cleans up with [`clean`].
pub fn fetch(t: &mut Talk, what: &str, way: &mut Way, words: [&str; 3], keep: &mut dyn FnMut(&str, Vec<u8>) -> Res<()>) -> Res<()> {
    if !t.root(&start_cmd(&token(), what))?.contains("STARTED") {
        return Err("the headset did not start the copy".into());
    }
    let (start, mut gone) = (Instant::now(), 0);
    let list = loop {
        t.go_on()?;
        let r = t.root(&poll_cmd())?;
        let word = r.split_whitespace().next().unwrap_or("");
        match word {
            "READY" => break published(&r)?,
            // It can finish between the two questions of one look.
            "GONE" if gone > 0 => return Err("the headset broke off the copy. Did it restart? Try again".into()),
            "GONE" => gone += 1,
            "WAIT" => gone = 0,
            _ => return Err(format!("unexpected answer: {}", r.trim())),
        }
        let packed = r.split_whitespace().nth(1).and_then(|n| n.parse::<u64>().ok()).unwrap_or(0) * PIECE;
        way.packed(packed);
        way.show(t, words[0], format!("Packing {} on the headset ({} so far). Keep it awake and connected.", words[1], size(packed)));
        if start.elapsed().as_secs() > 3 * 3600 {
            return Err("the headset did not finish the copy".into());
        }
        super::pause(5000);
    };
    for need in ["xaaa", "list", "clist", "sha1", "meta", "err"] {
        if !list.iter().any(|f| f.0 == need) {
            return Err(format!("the headset did not make \"{need}\""));
        }
    }
    way.ready(t, list.iter().map(|f| f.1).sum());
    for (name, len, sum) in &list {
        t.go_on()?;
        keep(name, t.proven(&format!("ud/{name}"), *len, sum)?)?;
        way.add(t, *len);
        way.show(t, words[2], "Keep the headset awake and connected.");
    }
    Ok(())
}

/// Nothing of ours stays on the headset, also after a stop. Whether that worked.
pub fn clean(t: &mut Talk, well: bool) -> bool {
    t.clean_up(&format!("{CLEAN};[ -e $u ]||echo CLEAN"), well).is_ok_and(|c| c.contains("CLEAN"))
}

const NAMES: [&str; 7] = ["cpio", "list", "clist", "sha1", "meta", "err", "differences"];

fn pack(t: &mut Talk, dir: &Path, rest: u64) -> Res<Way> {
    let (free, used) = room(t)?;
    let mut way = Way::new(used, rest);
    let need = used + SPARE;
    if free < need {
        return Err(format!("the headset needs {} of temporary free space to pack its data, but only {} is available. {NO_ROOM}", size(need), size(free)));
    }
    if let Some(here) = super::free(dir).filter(|f| *f < need) {
        return Err(format!("not enough free space on this computer: needs up to {}, only {} available. Choose another folder", size(need), size(here)));
    }
    let path = dir.join("data.cpio");
    let mut joined = private(&path)?;
    fetch(t, ALL, &mut way, ["Preparing backup", "your data", "Copying your data"], &mut |name, d| {
        if is_piece(name) {
            joined.write_all(&d).map_err(text(&path))
        } else {
            private(&dir.join(format!("data.{name}")))?.write_all(&d).map_err(text(dir))
        }
    })?;
    joined.sync_all().map_err(text(&path))?;
    Ok(way)
}

/// Compares the archive with the headset's sums. Says what is worth knowing.
fn check(dir: &Path) -> Res<Vec<String>> {
    let read = |f: &str| set::read_text(&dir.join(f));
    let cpio = dir.join("data.cpio");
    let (n, files) = read_cpio(BufReader::new(File::open(&cpio).map_err(text(&cpio))?))?;
    let bad = compare(&files, &read("data.sha1")?);
    private(&dir.join("data.differences"))?.write_all((bad.join("\n") + "\n").as_bytes()).map_err(text(dir))?;
    set::write_sums(dir, &NAMES.map(|n| format!("data.{n}")).each_ref().map(|s| &s[..]))?;
    let set = set::Set::open(dir)?;
    let mut notes = vec![];
    if !set.tree.contains_key("persist") || !set.tree.keys().any(|p| p.starts_with("persist/")) {
        return Err("the headset's calibration is missing in the copy".into());
    }
    if bad.iter().any(|l| l.contains("\tpersist/")) {
        notes.push("A file of the calibration changed while it was copied. Make another backup.".to_string());
    }
    let listed = read("data.clist")?.lines().count();
    if n < listed {
        notes.push(format!("{} files could not be read; data.err names them.", listed - n));
    }
    if !set.odd.is_empty() {
        notes.push(format!("{} files have names that this program cannot put back.", set.odd.len()));
    }
    if !bad.is_empty() {
        notes.push(format!("{} changed while being copied, such as logs. That is normal.", if bad.len() == 1 { "1 file".into() } else { format!("{} files", bad.len()) }));
    }
    Ok(notes)
}

/// How long a stopped backup of the partitions can be continued.
const WEEK: u64 = 7 * 24 * 3600;

/// Makes a backup in a new folder below `root`, or goes on with one that was stopped while it copied
/// the partitions.
pub fn take(t: &mut Talk, root: &Path, about: &About, extra: Extra) -> Res<(Saved, String)> {
    if about.serial != t.serial || !crate::about::usable(&t.serial) {
        return Err("cannot confirm the headset serial number".into());
    }
    t.same()?;
    let release = t.lumin.release()?;
    let old = super::list_for(root, &t.serial).into_iter().find(|b| b.files && !b.before);
    let old = old.filter(|b| extra != Extra::Nothing && b.images == extra.word(false) && b.release == release && super::seconds().saturating_sub(b.made) < WEEK);
    let mut notes = vec![];
    // Known before the start: how much it will be altogether, and whether this computer has room.
    let rest = if extra == Extra::Nothing || old.is_some() { 0 } else { super::images::room_for(t, extra, root)? };
    let mut way = Way::new(0, 0);
    let mut b = match old {
        Some(b) => {
            t.watch.say(format!("Going on with the backup of {}.", super::date(b.made)));
            b
        }
        None => {
            folder(root)?;
            let mut b = Saved::new(root, about, &release, false)?;
            let dir = b.files_dir();
            let r = folder(&dir).and_then(|_| pack(t, &dir, rest)).map(|w| way = w);
            let clean = clean(t, r.is_ok());
            let checked = r.and_then(|_| {
                way.show(t, "Checking the copy", "Comparing every file with what the headset said.");
                check(&dir)
            });
            match checked {
                Ok(n) => notes = n,
                Err(e) => {
                    // Half a backup only gives false hope. The folder was made a moment ago, by us.
                    let _ = fs::remove_dir_all(&b.dir);
                    // Remove the headset folder only if it is now empty.
                    if let Some(parent) = b.dir.parent() {
                        let _ = fs::remove_dir(parent);
                    }
                    return Err(e);
                }
            }
            b.files = true;
            b.save()?;
            if !clean {
                notes.push("A folder of this copy is still on the headset. The next backup removes it.".into());
            }
            b
        }
    };
    if extra != Extra::Nothing {
        let stopped = |e: String| if e == crate::engine::STOPPED { e } else { format!("your data and calibration are saved in {}, but not the partitions: {e}. The next backup with this choice goes on there", b.dir.display()) };
        let mut c = b.clone();
        let more = super::images::take(t, &mut c, extra, &mut way).map_err(stopped)?;
        b = c;
        notes.extend(more);
    }
    let mut out = format!("Backup saved ({}) to:\n{}\n\nThis backup contains private data, including passwords. Keep a second copy in another safe location.", size(b.bytes()), b.dir.display());
    if !notes.is_empty() {
        out += &format!("\n\n{}", notes.join("\n"));
    }
    Ok((b, out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_fit_and_touch_no_partition() {
        for c in [start_cmd(&token(), ALL), poll_cmd(), CLEAN.into()] {
            assert!(c.len() < 7000 && !c.contains("/dev/block"), "{c}");
        }
        assert!(CLEAN.starts_with(&format!("u={C1}/ud;")));
        assert!(published("F xaaa 1 00\n").is_err() && published("F ../x 1 0123456789012345678901234567890123456789\n").is_err());
    }

    #[test]
    fn finds_what_changed() {
        let f = BTreeMap::from([("data/a".to_string(), "a".repeat(40)), ("data/e".to_string(), "e".repeat(40))]);
        let sums = format!("{}  data/a\n{}  data/z\n", "b".repeat(40), "c".repeat(40));
        assert_eq!(compare(&f, &sums), ["changed\tdata/a", "no-hash\tdata/e", "not-archived\tdata/z"]);
    }
}
