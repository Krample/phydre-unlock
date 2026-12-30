//! Images of the partitions, all or only the small ones, read through the root shell. The headset copies a few hundred
//! megabytes at a time into files that this computer can fetch, and already copies the next ones
//! meanwhile. Each piece is compared with the headset's sum, and at the end each whole partition.
//!
//! Commands are built only from the templates here and from checked names. They read partitions
//! and never write to one.
use super::{private, sha1, size, text, token, way::Way, Saved, Talk, C1, PIECE};
use crate::Res;
use sha1::{Digest, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Seek, SeekFrom, Write},
    path::Path,
};

const BLOCK: u64 = 4096;

/// What a backup holds besides the files.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub enum Extra {
    #[default]
    Nothing,
    /// The kernel, what starts it, and everything else that is small.
    Startup,
    All,
}

impl Extra {
    /// The word on the backup's card.
    pub fn word(self, complete: bool) -> &'static str {
        match (self, complete) {
            (Extra::Nothing, _) => "",
            (Extra::Startup, false) => "startup-part",
            (Extra::Startup, true) => "startup",
            (Extra::All, false) => "part",
            (Extra::All, true) => "yes",
        }
    }
    fn wants(self, name: &str) -> bool {
        // An image of the user data would only hold encrypted files, which the backup has in
        // readable form.
        name != "UDA" && (self == Extra::All || !LARGE.contains(&name))
    }
}

/// Lumin itself: 18 of the 18.5 GB. Between two headsets of a release only the signed table and
/// one file for developers differ, so another one's copy helps, but is not quite the same.
const LARGE: [&str; 6] = ["APP", "APP_b", "vendor", "vendor_b", "system", "system_b"];

/// What a headset with 0.98.35 has. Whatever is not found is named: a short list must not pass for
/// a complete backup.
pub const EXPECTED: [&str; 43] = [
    "APP", "APP_b", "BMP", "BMP_b", "MDA", "MSC", "NCT", "SOS", "SOS_b", "adsp-fw", "adsp-fw_b", "bootloader-dtb", "bootloader-dtb_b", "bootlog", "bpmp-fw", "bpmp-fw-dtb", "bpmp-fw-dtb_b", "bpmp-fw_b",
    "cpu-bootloader", "cpu-bootloader_b", "eks", "gpt-first", "gpt-last", "kernel", "kernel-dtb", "kernel-dtb_b", "kernel_b", "mlconfig", "mtdblock0", "persist", "sce-fw", "sce-fw_b", "sdb", "sdc",
    "secure-os", "secure-os_b", "utags", "vendor", "vendor_b", "wearable", "wearable_b", "xusb-fw", "xusb-fw_b",
];

/// The partition table lies outside of all partitions: at the start of the disk, and again at its
/// end. Blocks: one for old systems, the header, four with the entries.
const TABLE: (u64, u64) = (6, 5);

#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub name: String,
    pub dev: String,
    /// First block on the device. Only the partition table's two parts do not begin at 0.
    pub start: u64,
    pub size: u64,
}

const DISK: &str = "/dev/block/sda";

fn valid_name(n: &str) -> bool {
    !n.is_empty() && n.len() <= 40 && n.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Only partitions and units of the storage chip, and the boot flash.
fn valid_dev(d: &str) -> bool {
    let Some(rest) = d.strip_prefix("/dev/block/") else { return false };
    let number = |n: &str, max| n.len() <= max && n.bytes().all(|b| b.is_ascii_digit());
    match rest.strip_prefix("mtdblock") {
        Some(n) => !n.is_empty() && number(n, 2),
        None => ["sda", "sdb", "sdc"].iter().any(|u| rest.strip_prefix(u).is_some_and(|n| number(n, 3))),
    }
}

const PROBE: &str = "b=/dev/block/platform/2450000.ufshci/by-name;for n in $(ls $b);do d=$(readlink -f $b/$n);\
echo \"P $n $d $(blockdev --getsize64 $d)\";done;\
for x in sda sdb sdc mtdblock0;do [ -b /dev/block/$x ]&&echo \"P $x /dev/block/$x $(blockdev --getsize64 /dev/block/$x)\";done";

/// One name for each partition that is wanted, the small ones first.
fn parse_probe(out: &str, extra: Extra) -> Res<Vec<Part>> {
    let mut parts = vec![];
    for line in out.lines().filter(|l| l.starts_with("P ")) {
        let f: Vec<&str> = line.split_whitespace().collect();
        let size = f.get(3).and_then(|s| s.parse().ok()).filter(|s| *s > 0 && s % BLOCK == 0);
        let (4, Some(size), true) = (f.len(), size, f.len() > 2 && valid_name(f[1]) && valid_dev(f[2])) else {
            return Err(format!("unexpected partition: {line}"));
        };
        let (name, dev) = (f[1].to_string(), f[2].to_string());
        if dev != DISK {
            parts.push(Part { name, dev, start: 0, size });
        } else if let Some(end) = (size / BLOCK).checked_sub(TABLE.1).filter(|e| *e >= TABLE.0) {
            // The numbers are worked out here: the headset's shell counts only to 2^31.
            parts.push(Part { name: "gpt-first".into(), dev: dev.clone(), start: 0, size: TABLE.0 * BLOCK });
            parts.push(Part { name: "gpt-last".into(), dev, start: end, size: TABLE.1 * BLOCK });
        }
    }
    // Some have two names.
    let second = |n: &str| matches!(n, "system" | "system_b" | "boot" | "boot_b" | "recovery" | "recovery_b");
    parts.retain(|p| extra.wants(&p.name));
    parts.sort_by_key(|p| (second(&p.name), p.name.clone()));
    let mut seen = BTreeSet::new();
    parts.retain(|p| seen.insert((p.dev.clone(), p.start)));
    parts.sort_by_key(|p| p.size);
    if parts.is_empty() { Err("the headset shows no partitions".into()) } else { Ok(parts) }
}

type Window = (u64, u64);

/// Begins every command here: an empty folder for the pieces, which this computer may read. The same
/// word again keeps it, so a command can be repeated. `piece FILE DEVICE BLOCK COUNT` copies one
/// piece; its sum appears only when it is complete.
fn head(id: &str) -> String {
    format!(
        "d={C1};if [ \"$(cat $d/bk/id 2>/dev/null)\" != {id} ];then rm -rf $d/bk;fi;\
o=$(stat -c %u:%g $d/rS);c=$(ls -Z $d/rS|cut -d' ' -f1);mkdir -p $d/bk;chown $o $d/bk;chcon $c $d/bk;chmod 700 $d/bk;echo {id} >$d/bk/id;\
piece(){{ dd if=$2 of=$1 bs=4096 skip=$3 count=$4 2>/dev/null||echo \"E dd $1\";\
chown $o $1;chcon $c $1;chmod 600 $1;sha1sum $1|cut -d' ' -f1 >$1.t;mv $1.t $1.s; }};"
    )
}

/// Many small partitions in one go, because every command waits up to ten seconds for the headset's
/// root shell. Says `C <name>.<piece> <bytes> <sum>` for each piece, and `H <name> <sum>` of the
/// whole partition, read once more after its copy: so a change in between shows.
fn batch_cmd(parts: &[&Part], id: &str) -> String {
    let per = PIECE / BLOCK;
    let mut s = head(id);
    s += &format!(
        "one(){{ i=0;while [ $((i*{per})) -lt $4 ];do f=$d/bk/$1.$i;k=$(($4-i*{per}));[ $k -gt {per} ]&&k={per};\
[ -f $f.s ]||piece $f $2 $(($3+i*{per})) $k;echo \"C $1.$i $(stat -c %s $f) $(cat $f.s)\";i=$((i+1));done;\
echo \"H $1 $(dd if=$2 bs=4096 skip=$3 count=$4 2>/dev/null|sha1sum|cut -d' ' -f1)\"; }}"
    );
    for p in parts {
        assert!(valid_name(&p.name) && valid_dev(&p.dev));
        s += &format!(";one {} {} {} {}", p.name, p.dev, p.start, p.size / BLOCK);
    }
    s
}

/// The pieces with their sizes and sums, and the sum of each whole partition.
type Told = (BTreeMap<String, (u64, String)>, BTreeMap<String, String>);

fn parse_batch(out: &str) -> Res<Told> {
    let (mut pieces, mut whole) = (BTreeMap::new(), BTreeMap::new());
    for line in out.lines().filter(|l| ["C ", "E ", "H "].iter().any(|k| l.starts_with(k))) {
        let f: Vec<&str> = line.split_whitespace().collect();
        match (&f[..], f.get(2).and_then(|n| n.parse().ok())) {
            (["C", n, _, sum], Some(len)) if sum_word(sum) => drop(pieces.insert(n.to_string(), (len, sum.to_ascii_lowercase()))),
            (["H", n, sum], _) if sum_word(sum) => drop(whole.insert(n.to_string(), sum.to_ascii_lowercase())),
            _ => return Err(format!("the headset could not copy a piece: {line}")),
        }
    }
    Ok((pieces, whole))
}

/// Says `C <piece> <bytes> <sum>` for the pieces of `cur`, which are then below C1/bk. Deletes those
/// of `prev`, waits for a copy that still runs, and begins with `next` in the background. A sum
/// appears only when its piece is complete, so the command can be repeated.
fn window_cmd(p: &Part, id: &str, prev: Option<Window>, cur: Window, next: Option<Window>) -> String {
    assert!(valid_name(&p.name) && valid_dev(&p.dev));
    let per = PIECE / BLOCK;
    // The table's parts end before the disk does.
    let count = per.min(p.size / BLOCK);
    let mut s = head(id);
    s += &format!("b=$d/bk/{};mk(){{ piece $b.$1 {} $(({}+$1*{per})) {count}; }};job(){{ [ -f $b.$1.s ]||mk $1; }};{SPREAD}", p.name, p.dev, p.start);
    if let Some((lo, hi)) = prev {
        s += &format!("for j in $(seq {lo} {hi});do rm -f $b.$j $b.$j.s;done;");
    }
    s += "w=0;while [ -f $b.pf ]&&kill -0 $(cat $b.pf) 2>/dev/null&&[ $w -lt 120 ];do sleep 1;w=$((w+1));done;rm -f $b.pf;";
    s += &format!("spread {0} {1};for i in $(seq {0} {1});do echo \"C $i $(stat -c %s $b.$i) $(cat $b.$i.s)\";done", cur.0, cur.1);
    if let Some((lo, hi)) = next {
        s += &format!(";(spread {lo} {hi};rm -f $b.pf)</dev/null >/dev/null 2>&1 & echo $! >$b.pf");
    }
    s
}

fn sum_word(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn parse_window(out: &str) -> Res<BTreeMap<u64, (u64, String)>> {
    let mut v = BTreeMap::new();
    for line in out.lines().filter(|l| l.starts_with("C ") || l.starts_with("E ")) {
        let f: Vec<&str> = line.split_whitespace().collect();
        match (&f[..], f.get(1).and_then(|n| n.parse().ok()), f.get(2).and_then(|n| n.parse().ok())) {
            (["C", _, _, sum], Some(i), Some(n)) if sum_word(sum) => drop(v.insert(i, (n, sum.to_ascii_lowercase()))),
            _ => return Err(format!("the headset could not copy a piece: {line}")),
        }
    }
    Ok(v)
}

/// Work for three of the headset's processors at once; one alone needs seven minutes to compare
/// the system partition. `job N` is done for each number from $1 to $2.
const SPREAD: &str = "spread(){ w=;for k in 0 1 2;do (i=$(($1+k));while [ $i -le $2 ];do job $i;i=$((i+3));done)& w=\"$w $!\";done;wait $w; };";

/// Says `S <piece> <sum>` for pieces that are read from the partition once more.
fn compare_cmd(p: &Part, (lo, hi): Window) -> String {
    assert!(valid_name(&p.name) && valid_dev(&p.dev));
    let per = PIECE / BLOCK;
    format!(
        "job(){{ echo \"S $1 $(dd if={} bs=4096 skip=$(({}+$1*{per})) count={} 2>/dev/null|sha1sum|cut -d' ' -f1)\"; }};{SPREAD}spread {lo} {hi}",
        p.dev, p.start, per.min(p.size / BLOCK)
    )
}

fn parse_compare(out: &str, (lo, hi): Window) -> Res<BTreeMap<u64, String>> {
    let v: BTreeMap<u64, String> = out.lines().filter_map(|l| l.strip_prefix("S ")?.trim().split_once(' ')).filter(|(_, s)| sum_word(s)).filter_map(|(i, s)| Some((i.parse().ok()?, s.to_ascii_lowercase()))).collect();
    if (lo..=hi).all(|i| v.contains_key(&i)) { Ok(v) } else { Err("the headset did not say all sums".into()) }
}

const TITLE: &str = "Copying the partitions";
const CARE: &str = "Leave the cable in and keep the headset awake. You can stop at any time and go on later.";

/// Reads a finished copy again: SHA-1 of each piece and of the whole, and its SHA-256.
fn sums(path: &Path) -> Res<(Vec<String>, String, String)> {
    let mut f = File::open(path).map_err(text(path))?;
    let (mut each, mut a, mut b, mut buf) = (vec![], Sha1::new(), sha2::Sha256::new(), vec![0u8; PIECE as usize]);
    loop {
        let mut n = 0;
        while n < buf.len() {
            match f.read(&mut buf[n..]).map_err(text(path))? {
                0 => break,
                k => n += k,
            }
        }
        if n == 0 {
            return Ok((each, crate::hex::to(&a.finalize()), crate::hex::to(&b.finalize())));
        }
        each.push(sha1(&buf[..n]));
        a.update(&buf[..n]);
        b.update(&buf[..n]);
    }
}

/// Fetches one piece. Half of the partitions are empty; nothing has to be fetched for that.
fn fetch(t: &mut Talk, p: &Part, i: u64, told: Option<&(u64, String)>) -> Res<Vec<u8>> {
    static EMPTY: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let len = PIECE.min(p.size - i * PIECE);
    let (n, sum) = told.filter(|x| x.0 == len).ok_or(format!("{}: piece {i} is missing or short", p.name))?;
    if len == PIECE && sum == EMPTY.get_or_init(|| sha1(&vec![0; PIECE as usize])) {
        return Ok(vec![0; PIECE as usize]);
    }
    t.proven(&format!("bk/{}.{i}", p.name), *n, sum)
}

/// NAME.part becomes NAME.img, with `sum` in the list.
fn finish(p: &Part, dir: &Path, sum: &str) -> Res<()> {
    // The sum first: an image that is there always has one, whenever this is cut off.
    let mut list = OpenOptions::new().create(true).append(true).open(dir.join(SUMS)).map_err(text(dir))?;
    writeln!(list, "{sum}  {}.img", p.name).and_then(|_| list.sync_all()).map_err(text(dir))?;
    let part = dir.join(format!("{}.part", p.name));
    fs::rename(&part, dir.join(format!("{}.img", p.name))).map_err(text(&part))
}

/// Copies several small partitions. Those that changed meanwhile are left for [`copy`].
fn together(t: &mut Talk, parts: &[&Part], dir: &Path, way: &mut Way) -> Res<()> {
    way.show(t, TITLE, format!("The headset prepares {} small partitions at once.\n\n{CARE}", parts.len()));
    t.go_on()?;
    let cmd = batch_cmd(parts, &token());
    let (pieces, whole) = t.retry("the small partitions", |t| parse_batch(&t.root(&cmd)?))?;
    for p in parts {
        let (part, state) = (dir.join(format!("{}.part", p.name)), dir.join(format!("{}.state", p.name)));
        // An older try may have begun with it.
        let _ = fs::remove_file(&state);
        let mut img = private(&part)?;
        for i in 0..p.size.div_ceil(PIECE) {
            t.go_on()?;
            let data = fetch(t, p, i, pieces.get(&format!("{}.{i}", p.name)))?;
            img.write_all(&data).map_err(text(&part))?;
            way.add(t, data.len() as u64);
            way.show(t, TITLE, format!("Now \"{}\".\n\n{CARE}", p.name));
        }
        img.sync_all().map_err(text(&part))?;
        drop(img);
        let (_, one, two) = sums(&part)?;
        if whole.get(&p.name) == Some(&one) {
            finish(p, dir, &two)?;
        } else {
            let _ = fs::remove_file(&part);
            way.again(p.size);
        }
    }
    Ok(())
}

/// Copies one partition into NAME.img. NAME.state remembers the finished pieces, for the next try.
/// `false`: the headset changed the partition while it was read.
fn copy(t: &mut Talk, p: &Part, dir: &Path, pieces: u64, way: &mut Way) -> Res<bool> {
    let (part, state) = (dir.join(format!("{}.part", p.name)), dir.join(format!("{}.state", p.name)));
    let mut have: BTreeSet<u64> = fs::read_to_string(&state).unwrap_or_default().split_inclusive('\n').filter_map(|l| l.strip_suffix('\n')?.parse().ok()).collect();
    if !part.exists() {
        have.clear();
        drop(private(&part)?);
        drop(private(&state)?);
    }
    let mut img = OpenOptions::new().write(true).open(&part).map_err(text(&part))?;
    img.set_len(p.size).map_err(text(&part))?;
    let mut log = OpenOptions::new().create(true).append(true).open(&state).map_err(text(&state))?;
    let count = p.size.div_ceil(PIECE);
    have.retain(|i| *i < count);
    way.skip(have.iter().map(|i| PIECE.min(p.size - i * PIECE)).sum());
    let todo: Vec<Window> = (0..count.div_ceil(pieces)).map(|w| (w * pieces, ((w + 1) * pieces).min(count) - 1)).filter(|(lo, hi)| (*lo..=*hi).any(|i| !have.contains(&i))).collect();
    let (id, note) = (token(), format!("Now \"{}\".\n\n{CARE}", p.name));
    for (k, &cur) in todo.iter().enumerate() {
        way.show(t, TITLE, &note[..]);
        t.go_on()?;
        let cmd = window_cmd(p, &id, k.checked_sub(1).map(|j| todo[j]), cur, todo.get(k + 1).copied());
        let told = t.retry(&p.name, |t| parse_window(&t.root(&cmd)?))?;
        for i in (cur.0..=cur.1).filter(|i| !have.contains(i)).collect::<Vec<_>>() {
            t.go_on()?;
            let data = fetch(t, p, i, told.get(&i))?;
            img.seek(SeekFrom::Start(i * PIECE)).and_then(|_| img.write_all(&data)).and_then(|_| img.sync_data()).map_err(text(&part))?;
            writeln!(log, "{i}").and_then(|_| log.sync_data()).map_err(text(&state))?;
            way.add(t, data.len() as u64);
            way.show(t, TITLE, &note[..]);
        }
    }
    drop((img, log));
    let say = |t: &mut Talk, way: &mut Way, n: u64| {
        way.show(t, TITLE, format!("Comparing \"{}\" with the headset once more: {} of {}.\n\n{CARE}", p.name, size(n), size(p.size)));
    };
    say(t, way, 0);
    let (each, _, two) = sums(&part)?;
    let mut good = BTreeSet::new();
    for lo in (0..count).step_by(COMPARED) {
        t.go_on()?;
        let w = (lo, (lo + COMPARED as u64).min(count) - 1);
        let there = t.retry(&p.name, |t| parse_compare(&t.root(&compare_cmd(p, w))?, w))?;
        good.extend((w.0..=w.1).filter(|i| there.get(i) == each.get(*i as usize)));
        let end = p.size.min((w.1 + 1) * PIECE);
        way.compared(t, end - lo * PIECE);
        say(t, way, end);
    }
    let same = good.len() as u64 == count;
    if same {
        finish(p, dir, &two)?;
        let _ = fs::remove_file(&state);
    } else {
        // Only what changed comes again. Then everything is compared once more.
        files_replace(&state, &good.iter().map(|i| format!("{i}\n")).collect::<String>())?;
        way.again(p.size);
    }
    Ok(same)
}

/// Pieces that one command compares: a gigabyte.
const COMPARED: usize = 128;

const SUMS: &str = "SHA256SUMS";

/// After a cut there may be a sum without its image, or, from 0.4.0, an image without its sum. Both
/// are taken again.
fn only_pairs(dir: &Path) -> Res<()> {
    let list = fs::read_to_string(dir.join(SUMS)).unwrap_or_default();
    let whole: BTreeMap<&str, &str> = list.split_inclusive('\n').filter_map(|l| l.strip_suffix('\n')?.split_once("  ")).filter(|(h, n)| h.len() == 64 && dir.join(n).exists()).map(|(h, n)| (n, h)).collect();
    for f in fs::read_dir(dir).map_err(text(dir))?.flatten() {
        let name = f.file_name().to_string_lossy().into_owned();
        if name.ends_with(".img") && !whole.contains_key(&name[..]) {
            fs::remove_file(f.path()).map_err(text(dir))?;
        }
    }
    files_replace(&dir.join(SUMS), &whole.iter().map(|(n, h)| format!("{h}  {n}\n")).collect::<String>())
}

/// Both copies of the partition table must look like one.
fn table_is_good(dir: &Path) -> bool {
    let read = |n: &str| fs::read(dir.join(format!("{n}.img"))).unwrap_or_default();
    let (first, last) = (read("gpt-first"), read("gpt-last"));
    let mark = |d: &[u8], at: usize| d.get(at..at + 8) == Some(b"EFI PART");
    mark(&first, BLOCK as usize) && mark(&last, last.len().saturating_sub(BLOCK as usize))
}

/// Partitions up to this size go together. Less in tests, so that they see both ways.
fn small() -> u64 {
    if cfg!(test) && std::env::var_os("ML1_TOGETHER").is_none() { 2 * PIECE } else { 16 * PIECE }
}

fn enough(dir: &Path, all: u64) -> Res<()> {
    match super::free(dir) {
        Some(free) if free < all + (1 << 30) => Err(format!("not enough room on this computer: the partitions need {}, and {} are free there. Choose another folder", size(all + (1 << 30)), size(free))),
        _ => Ok(()),
    }
}

/// How much the wanted partitions are, if there is room for them in `root`.
pub fn room_for(t: &mut Talk, extra: Extra, root: &Path) -> Res<u64> {
    let all = parse_probe(&t.root(PROBE)?, extra)?.iter().map(|p| p.size).sum();
    super::folder(root)?;
    enough(root, all).map(|_| all)
}

/// The wanted partitions that this backup does not have yet. Says what is not in it after all.
pub fn take(t: &mut Talk, b: &mut Saved, extra: Extra, way: &mut Way) -> Res<Vec<String>> {
    let dir = b.images_dir();
    super::folder(&dir)?;
    only_pairs(&dir)?;
    // An earlier round may have left pieces of an older state.
    let probe = t.root(&format!("rm -rf {C1}/bk;{PROBE}"))?;
    let parts = parse_probe(&probe, extra)?;
    let mut table = String::from("name\tdevice\tbytes\n");
    parts.iter().for_each(|p| table += &format!("{}\t{}\t{}\n", p.name, p.dev, p.size));
    files_replace(&dir.join("partitions.tsv"), &table)?;
    let missing: Vec<&Part> = parts.iter().filter(|p| !dir.join(format!("{}.img", p.name)).exists()).collect();
    let need: u64 = missing.iter().map(|p| p.size).sum();
    enough(&dir, need)?;
    let all = parts.iter().map(|p| p.size).sum();
    let compare = missing.iter().map(|p| p.size).filter(|n| *n > small()).sum();
    way.partitions(t, all, all - need, compare);
    b.images = extra.word(false).into();
    b.save()?;
    // Two rounds of pieces lie on the headset at the same time.
    let pieces = (t.room()?.0 / 3 / PIECE).min(64);
    if pieces == 0 {
        return Err("the headset has no free room for the copy. Remove an app first".into());
    }
    let mut restless = vec![];
    let r: Res<()> = (|| {
        let mut small: Vec<&Part> = missing.iter().copied().filter(|p| p.size <= small().min(pieces * PIECE)).collect();
        while !small.is_empty() {
            // Not more than one command can do in its time.
            let mut room = pieces.min(32) * PIECE;
            let n = small.iter().take(40).take_while(|p| { let fits = p.size <= room; room = room.saturating_sub(p.size.next_multiple_of(PIECE)); fits }).count();
            let rest = small.split_off(n.max(1));
            together(t, &small, &dir, way)?;
            small = rest;
        }
        for p in missing.iter().filter(|p| !dir.join(format!("{}.img", p.name)).exists()) {
            // Lumin writes to a few small ones now and then.
            let mut same = false;
            for _ in 0..3 {
                same = copy(t, p, &dir, pieces, way)?;
                if same {
                    break;
                }
                t.watch.say(format!("\"{}\" changed while it was read. Once more.", p.name));
            }
            if !same {
                for end in ["part", "state"] {
                    let _ = fs::remove_file(dir.join(format!("{}.{end}", p.name)));
                }
                way.skip(p.size);
                restless.push(p.name.clone());
            }
        }
        Ok(())
    })();
    // On a stop too; the finished pieces are on this computer.
    let clean = t.clean_up(&format!("rm -rf {C1}/bk"), r.is_ok());
    r?;
    clean?;
    let mut notes = vec![];
    if !restless.is_empty() {
        notes.push(format!("Lumin kept changing these partitions, so they are not in it: {}.", restless.join(", ")));
    }
    let absent: Vec<&str> = EXPECTED.into_iter().filter(|n| extra.wants(n) && !parts.iter().any(|p| p.name == *n)).collect();
    if !absent.is_empty() {
        notes.push(format!("This headset did not show these partitions, so they are not in it: {}.", absent.join(", ")));
    } else if !table_is_good(&dir) {
        notes.push("The headset's partition table does not look as expected.".into());
    }
    if notes.is_empty() {
        b.images = extra.word(true).into();
        b.save()?;
    }
    Ok(notes)
}

fn files_replace(p: &Path, t: &str) -> Res<()> {
    crate::files::replace(p, t).map_err(text(p))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_places() {
        for ok in ["/dev/block/sda30", "/dev/block/sdb", "/dev/block/mtdblock0"] {
            assert!(valid_dev(ok), "{ok}");
        }
        for bad in ["/dev/block/dm-0", "/dev/block/loop0", "/dev/sda30", "/dev/block/sda30;rm", "/dev/block/sdd1", "/dev/block/../sda1", "/dev/block/mtdblock"] {
            assert!(!valid_dev(bad), "{bad}");
        }
        let p = "P system /dev/block/sda30 8192\nP APP /dev/block/sda30 8192\nP UDA /dev/block/sda39 4096\nP eks /dev/block/sda11 4096\nP sda /dev/block/sda 127968215040\nrc=0\n";
        let names = |e| parse_probe(p, e).unwrap().into_iter().map(|p| p.name).collect::<Vec<_>>();
        assert_eq!(names(Extra::All), ["eks", "APP", "gpt-last", "gpt-first"]);
        assert_eq!(names(Extra::Startup), ["eks", "gpt-last", "gpt-first"]);
        // As on the owner's headset: 31,242,240 blocks.
        let last = parse_probe(p, Extra::All).unwrap().remove(2);
        assert_eq!((last.start, last.size), (31_242_235, 20480));
        assert!(window_cmd(&last, "x", None, (0, 0), None).contains("piece $b.$1 /dev/block/sda $((31242235+$1*2048)) 5;"));
        assert!(compare_cmd(&last, (0, 0)).contains("$(dd if=/dev/block/sda bs=4096 skip=$((31242235+$1*2048)) count=5 2>/dev/null|sha1sum"));
        assert!(parse_compare("S 0 abc\n", (0, 0)).is_err());
        for bad in ["P x /dev/block/dm-0 4096", "P x /dev/block/sda1 4097", "P x /dev/block/sda1 0", "P x;y /dev/block/sda1 4096", "P x", "rc=0"] {
            assert!(parse_probe(bad, Extra::All).is_err(), "{bad}");
        }
    }

    #[test]
    fn commands_never_write_to_a_partition() {
        let p = Part { name: "persist".into(), dev: "/dev/block/sda21".into(), start: 0, size: 20 << 20 };
        let many = vec![&p; 40];
        for c in [PROBE.to_string(), window_cmd(&p, "x", Some((0, 0)), (1, 1), Some((2, 2))), batch_cmd(&many, "x"), compare_cmd(&p, (0, 2))] {
            // The only file that is ever written is the one in our own folder.
            assert!(c.len() < 7000 && c.matches("of=").count() == c.matches("of=$1 ").count() && !c.contains("piece /dev") && !c.contains(">/dev/block"), "{c}");
        }
        assert!(parse_batch("E dd x\n").is_err() && parse_batch("C a.0 1 abc\n").is_err() && parse_batch("H a\n").is_err());
        assert!(parse_window("E dd 3\n").is_err() && parse_window("C 0 1 abc\n").is_err());
    }
}
