//! Backup and restore against an imitation headset in memory. It knows our commands by their marks
//! and does what the real shell would do; the real shell itself is tried in vm.rs.
use super::{
    images::{Extra, EXPECTED},
    restore::{restore, What},
    set::{parse_meta, CpioWriter, Head},
    take::take,
    *,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

pub const SERIAL: &str = "G0000M000000";
const RELEASE: &str = "ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys";

#[derive(Clone, PartialEq, Debug)]
pub struct Entry {
    /// "-rw-------", owner, group, label
    pub rights: (String, u32, u32, String),
    pub body: Option<Vec<u8>>,
}

pub struct Fake {
    pub files: BTreeMap<String, Entry>,
    pub parts: Vec<(&'static str, String, Vec<u8>)>,
    pub serial: String,
    pub open: BTreeSet<String>,
    /// What the next calls meet instead of an answer.
    pub trouble: VecDeque<&'static str>,
    /// The next piece that is read arrives damaged.
    pub damage: bool,
    /// Fail in this step.
    pub fail: Option<&'static str>,
    /// Lumin writes to this partition at each look, so many times.
    pub restless: (&'static str, usize),
    pub pulls: Vec<String>,
    /// How often its sleep was held off. It can refuse that.
    pub holds: usize,
    /// How often it was asked for many partitions at once.
    pub batches: usize,
    pub sleepy: bool,
    /// Used and free kB on /data, and the kB of each app.
    pub room: (u64, u64, u64),
    /// kB of single apps, and of what they have saved themselves.
    pub sizes: BTreeMap<String, u64>,
    pub own: BTreeMap<String, u64>,
    /// Apps of the system, and what the headset's list of apps has.
    pub system: Vec<&'static str>,
    pub listed: String,
    /// kB on /data that an earlier copy left there when it was cut off.
    pub left: u64,
    out: BTreeMap<String, Vec<u8>>,
    drop: BTreeMap<String, Vec<u8>>,
    work: BTreeMap<String, Vec<u8>>,
    staged: BTreeMap<String, Entry>,
    polls: usize,
    /// A file that it cannot read, and whether what it packed cannot be removed.
    pub unread: Option<String>,
    pub stays: bool,
    /// How many copies it began.
    packed: usize,
    result: String,
}

fn entry(rights: &str, body: Option<&[u8]>) -> Entry {
    Entry { rights: (rights.into(), 1000, 1000, "u:object_r:system_data_file:s0".into()), body: body.map(Into::into) }
}

fn line(p: &str, e: &Entry) -> String {
    let (m, u, g, l) = &e.rights;
    format!("{m} 1 {u} {g} {l} {} 1999-12-31 22:59 {p}\n", e.body.as_ref().map_or(0, Vec::len))
}

fn between<'a>(t: &'a str, a: &str, b: &str) -> Option<&'a str> {
    t.split_once(a)?.1.split_once(b).map(|x| x.0)
}

impl Default for Fake {
    fn default() -> Fake {
        let mut files: BTreeMap<String, Entry> = ["data", "data/misc", "data/misc/vold", "data/app", "data/mlog", "persist", "persist/wearable_cal"].map(|d| (d.to_string(), entry("drwxr-x--x", None))).into();
        for (n, b) in [("data/misc/wifi.conf", "net"), ("data/misc/vold/key", "secret"), ("data/app/state", "level 7"), ("data/app/list", ""), ("data/mlog/log", "one"), ("persist/wearable_cal/left", "0.123"), ("persist/wearable_cal/right", "0.456")] {
            files.insert(n.into(), entry("-rw-r-----", Some(b.as_bytes())));
        }
        let noise = |n: usize| (0..n).map(|i| (i * 7 + i / 4096 + 1) as u8).collect::<Vec<u8>>();
        let mut parts = vec![("eks", "/dev/block/sda11".to_string(), noise(8192)), ("APP", "/dev/block/sda30".into(), noise((2 * PIECE) as usize + 4096)), ("APP_b", "/dev/block/sda31".into(), vec![0; (2 * PIECE) as usize]), ("UDA", "/dev/block/sda39".into(), vec![1; 4096])];
        for (i, n) in EXPECTED.into_iter().enumerate().filter(|(_, n)| !["eks", "APP", "APP_b", "gpt-first", "gpt-last"].contains(n)) {
            parts.push((n, format!("/dev/block/sda{}", 100 + i), vec![i as u8; 4096]));
        }
        // The disk itself, with both copies of its table.
        let mut disk = noise(20 * 4096);
        for at in [4096, 19 * 4096] {
            disk[at..at + 8].copy_from_slice(b"EFI PART");
        }
        parts.push(("sda", "/dev/block/sda".into(), disk));
        Fake {
            files,
            parts,
            serial: SERIAL.into(),
            open: BTreeSet::new(),
            trouble: VecDeque::new(),
            damage: false,
            fail: None,
            restless: ("", 0),
            pulls: vec![],
            holds: 0,
            packed: 0,
            unread: None,
            stays: false,
            batches: 0,
            sleepy: false,
            room: (1000, 90_000_000, 8),
            sizes: BTreeMap::new(),
            own: BTreeMap::new(),
            system: vec![],
            listed: String::new(),
            left: 0,
            out: BTreeMap::new(),
            drop: BTreeMap::new(),
            work: BTreeMap::new(),
            staged: BTreeMap::new(),
            polls: 0,
            result: String::new(),
        }
    }
}

impl Fake {
    pub fn body(&self, p: &str) -> &[u8] {
        self.files[p].body.as_deref().unwrap()
    }
    pub fn set(&mut self, p: &str, b: &str) {
        self.files.get_mut(p).unwrap().body = Some(b.into());
    }
    /// Nothing of ours is left.
    pub fn is_clean(&self) -> bool {
        self.out.is_empty() && self.drop.is_empty() && self.work.is_empty() && self.staged.is_empty()
    }

    fn archive<'a>(files: impl Iterator<Item = (&'a String, &'a Entry)>) -> Vec<u8> {
        let mut v = vec![];
        let mut c = CpioWriter::new(&mut v);
        for (n, b) in files.filter_map(|(n, e)| Some((n, e.body.as_ref()?))) {
            c.file(n, 1, b.len() as u64, &mut &b[..]).unwrap();
        }
        c.finish().unwrap();
        v
    }

    fn sums_of(files: &BTreeMap<String, Entry>) -> String {
        files.iter().filter_map(|(n, e)| Some(format!("{}  {n}\n", sha1(e.body.as_ref()?)))).collect()
    }

    fn publish(&mut self, dir: &str, all: Vec<(&str, Vec<u8>)>) -> String {
        let mut s = String::new();
        for (n, d) in all {
            s += &format!("F {n} {} {}\n", d.len(), sha1(&d));
            self.out.insert(format!("{dir}/{n}"), d);
        }
        s
    }

    /// An installed app, as the headset keeps it.
    pub fn add_app(&mut self, app: &str, package: &[u8]) {
        let data = package.to_vec();
        let z = ml1_mpk::zip::Archive::open(&data, data.len() as u64 - ml1_mpk::tail::read(&data[data.len() - ml1_mpk::tail::LONGEST.min(data.len())..]).unwrap().map_or(0, |t| t.length as u64)).unwrap();
        self.files.insert(format!("data/app/{app}"), entry("drwxr-xr-x", None));
        for e in &z.entries {
            self.files.insert(format!("data/app/{app}/{}", e.name), entry("-rw-r--r--", Some(&z.read(e, 1 << 30).unwrap())));
        }
    }

    /// The same app under another name.
    pub fn add_named(&mut self, app: &str, package: &[u8]) {
        self.add_app(app, package);
        let m = format!("data/app/{app}/manifest.xml");
        let new = String::from_utf8_lossy(self.body(&m)).replace(crate::lumin::FIRST, app);
        self.set(&m, &new);
    }
    fn size_of(&self, app: &str) -> u64 {
        self.sizes.get(app).copied().unwrap_or(self.room.2)
    }
    fn own_of(&self, app: &str) -> String {
        self.own.get(app).map_or(String::new(), |k| format!("{k}\t/data/user/1/apps/{app}\n"))
    }

    /// `what`: the folders that the command names.
    fn pack(&mut self, what: &str) {
        self.packed += 1;
        let all = std::mem::take(&mut self.files);
        self.files = all.iter().filter(|(p, _)| what.split(' ').any(|w| plan::under(p, w) || *p == w)).map(|(p, e)| (p.clone(), e.clone())).collect();
        assert!(!self.files.is_empty(), "no such folder: {what}");
        self.pack_here();
        self.files = all;
    }

    fn pack_here(&mut self) {
        let list: String = self.files.keys().map(|k| k.clone() + "\n").collect();
        let packed: String = self.files.iter().filter(|(_, e)| !e.rights.0.starts_with('l')).map(|(k, _)| k.clone() + "\n").collect();
        // The archive has the folders too, but no links.
        let mut cpio = vec![];
        let mut c = CpioWriter::new(&mut cpio);
        for (n, e) in self.files.iter().filter(|(_, e)| !e.rights.0.starts_with('l')) {
            match &e.body {
                Some(b) => c.file(n, 1, b.len() as u64, &mut &b[..]).unwrap(),
                None => c.header(n, 0o40755, 1, 0).unwrap(),
            }
        }
        c.finish().unwrap();
        let meta = self.files.iter().map(|(p, e)| line(p, e)).collect::<String>();
        let (a, b) = cpio.split_at(1000);
        let all = vec![("clist", packed.into()), ("err", vec![]), ("list", list.into()), ("meta", meta.into()), ("sha1", Self::sums_of(&self.files).into()), ("xaaa", a.to_vec()), ("xaab", b.to_vec())];
        self.result = self.publish("ud", all);
        self.polls = 0;
    }

    fn lists(&mut self, meta: String, sums: String, old: Vec<u8>) {
        let open: String = self.open.iter().map(|p| format!("F {p}\n")).collect::<String>() + "F /data/local/ml1rs/control\nM 00:01 6\n";
        let mut all = vec![("ino", b"1:6 /system/bin/sh\n".to_vec()), ("meta", meta.into()), ("open", open.into()), ("sha1", sums.into())];
        if !old.is_empty() {
            all.push(("xaaa", old));
        }
        let s = self.publish("rs", all);
        self.work.insert("sums".into(), s.into());
    }

    fn text(&self, name: &str) -> String {
        String::from_utf8(self.work[name].clone()).unwrap()
    }

    fn step(&mut self, name: &str) -> String {
        assert!(self.work["run.sh"] == include_bytes!("run.sh"));
        if self.fail == Some(name) {
            self.fail = None;
            return "FAIL on purpose\n".into();
        }
        let man = |s: &Self| s.text("man").lines().map(|l| l.split('\t').map(String::from).collect::<Vec<_>>()).collect::<Vec<_>>();
        match name {
            "survey" => {
                let (scope, above) = (self.text("scope"), self.text("above"));
                let seen: BTreeMap<_, _> = self.files.iter().filter(|(p, _)| scope.lines().any(|s| plan::under(p, s)) || above.lines().any(|s| s == *p)).map(|(p, e)| (p.clone(), e.clone())).collect();
                self.lists(seen.iter().map(|(p, e)| line(p, e)).collect(), Self::sums_of(&seen), vec![]);
            }
            "stage" => {
                let cpio: Vec<u8> = self.work.iter().filter(|(n, _)| n.starts_with("in/p.")).flat_map(|(_, d)| d.clone()).collect();
                let (mut r, mut bodies) = (&cpio[..], BTreeMap::new());
                while !r.is_empty() {
                    let h = Head::read(&mut r).unwrap();
                    if h.name == "TRAILER!!!" {
                        break;
                    }
                    let (b, rest) = r.split_at((h.size as usize).next_multiple_of(4));
                    bodies.insert(h.name, b[..h.size as usize].to_vec());
                    r = rest;
                }
                let mut old = BTreeMap::new();
                for m in man(self) {
                    let e = |b| Entry { rights: (set::mode_text(if m[0] == "D" { 'd' } else { '-' }, u32::from_str_radix(&m[2], 8).unwrap()), m[3].parse().unwrap(), m[4].parse().unwrap(), m[5].clone()), body: b };
                    match &m[0][..] {
                        "D" => drop(self.staged.insert(m[8].clone(), e(None))),
                        "F" | "O" => {
                            let there = self.files.get(&m[8]);
                            assert_eq!(there.map_or("-".into(), |t| sha1(t.body.as_ref().unwrap())), m[7]);
                            old.extend(there.map(|t| (m[8].clone(), t.clone())));
                            let n = format!("{}/.ml1rs-{}", m[8].rsplit_once('/').unwrap().0, m[1]);
                            self.staged.insert(n.clone(), e(Some(bodies.remove(&n).unwrap())));
                        }
                        _ => {}
                    }
                }
                assert!(bodies.is_empty());
                let old = if old.is_empty() { vec![] } else { Self::archive(old.iter()) };
                self.lists(self.staged.iter().map(|(p, e)| line(p, e)).collect(), String::new(), old);
            }
            "commit" => {
                for m in man(self) {
                    let n = format!("{}/.ml1rs-{}", m[8].rsplit_once('/').map_or("", |x| x.0), m[1]);
                    if let Some(e) = self.staged.remove(if m[0] == "D" { &m[8] } else { &n }) {
                        self.files.insert(m[8].clone(), e);
                    } else if m[0] == "A" {
                        let e = self.files.get_mut(&m[8]).unwrap();
                        let kind = e.rights.0.chars().next().unwrap();
                        e.rights = (set::mode_text(kind, u32::from_str_radix(&m[2], 8).unwrap()), m[3].parse().unwrap(), m[4].parse().unwrap(), m[5].clone());
                    }
                }
            }
            "abort" => self.staged.clear(),
            _ => panic!("{name}"),
        }
        "OK\n".into()
    }

    pub fn trouble(&mut self) -> Res<()> {
        match self.trouble.pop_front() {
            Some("") | None => Ok(()),
            Some(e) => Err(e.into()),
        }
    }

    pub fn root(&mut self, c: &str) -> Res<String> {
        assert!(c.len() <= 8192);
        let work = "/data/local/ml1rs";
        let r = if c == "id" {
            "uid=0(root)\n".into()
        } else if c == HOLD {
            self.holds += 1;
            if self.sleepy { String::new() } else { "HELD\n".into() }
        } else if let Some(app) = between(c, "if [ -f /", "/manifest.xml ]") {
            let name = app.trim_start_matches("data/app/");
            if self.files.contains_key(&format!("{app}/manifest.xml")) {
                format!("{}\t/{app}\n{}", self.size_of(name), self.own_of(name))
            } else if self.system.contains(&name) {
                "SYSTEM\n".into()
            } else {
                "NONE\n".into()
            }
        } else if c.ends_with("echo END") {
            let added = self.files.keys().filter_map(|p| p.strip_prefix("data/app/")?.strip_suffix("/manifest.xml")).map(|a| format!("A {} {a}\n", self.size_of(a)));
            added.chain(self.system.iter().map(|s| format!("S 0 {s}\n"))).collect::<String>() + "END\n"
        } else if let Some(app) = between(c, "cd /data/app/", "&&{ f()") {
            let at = format!("data/app/{app}/");
            let list = c.contains("|grep -vxF ./digest.sha512.signed;}");
            let mut l: Vec<_> = self.files.iter().filter_map(|(p, e)| Some(format!("{}  ./{}\n", sha1(e.body.as_ref()?), p.strip_prefix(&at).filter(|f| self.unread.as_ref() != Some(p) && (!list || *f != "digest.sha512.signed"))?))).collect();
            let n = l.len() + self.unread.iter().filter(|p| p.starts_with(&at)).count();
            l.sort();
            let links = self.files.iter().filter(|(p, e)| p.starts_with(&at) && e.rights.0.starts_with('l')).count();
            format!("{}  -\nN {n}\nL {links}\n{}", sha1(l.concat().as_bytes()), self.own_of(app))
        } else if c.ends_with("df -k /data|tail -n 1") {
            if c.contains("rm -rf $u $u.pid") {
                self.left = 0;
                self.out.retain(|n, _| !n.starts_with("ud/"));
            }
            format!("/dev/block/dm-0 100000000 {} {} 1% /data\n", self.room.0 + self.left, self.room.1 - self.left)
        } else if c.contains("echo STARTED") && c.contains("ud.sh") || c.contains(">$u.sh <<'END'") {
            self.pack(between(c, " w='", "'").unwrap());
            "STARTED\n".into()
        } else if c.contains("echo READY") {
            self.polls += 1;
            if self.polls < 3 { "WAIT 1\n".into() } else { format!("READY\n{}", self.result) }
        } else if c.contains("rm -rf $u $u.pid") && self.stays {
            String::new()
        } else if c.contains("rm -rf $u $u.pid") {
            self.out.retain(|n, _| !n.starts_with("ud/"));
            "CLEAN\n".into()
        } else if c.contains("/by-name") {
            self.out.retain(|n, _| !n.starts_with("bk/"));
            self.parts.iter().map(|(n, d, b)| format!("P {n} {d} {}\n", b.len())).collect()
        } else if c.contains("one(){") {
            self.batches += 1;
            let mut told = String::new();
            for l in c.split(";one ").skip(1) {
                let w: Vec<&str> = l.split_whitespace().collect();
                let n = |i: usize| w[i].parse::<usize>().unwrap() * 4096;
                let p = self.parts.iter_mut().find(|p| p.1 == w[1]).unwrap();
                for (i, d) in p.2[n(2)..][..n(3)].chunks(PIECE as usize).enumerate() {
                    told += &format!("C {}.{i} {} {}\n", w[0], d.len(), sha1(d));
                    self.out.insert(format!("bk/{}.{i}", w[0]), d.to_vec());
                }
                if p.0 == self.restless.0 && self.restless.1 > 0 {
                    self.restless.1 -= 1;
                    p.2[0] ^= 1;
                }
                told += &format!("H {} {}\n", w[0], sha1(&p.2[n(2)..][..n(3)]));
            }
            told
        } else if let Some(seq) = between(c, "for i in $(seq ", ")") {
            let (lo, hi) = seq.split_once(' ').map(|(a, b)| (a.parse::<usize>().unwrap(), b.parse::<usize>().unwrap())).unwrap();
            let dev = between(c, "piece $b.$1 ", " ").unwrap();
            let n = between(c, "b=$d/bk/", ";").unwrap();
            let start = between(c, &format!("{dev} $(("), "+").unwrap().parse::<usize>().unwrap() * 4096;
            let count = between(c, "*2048)) ", ";").unwrap().parse::<usize>().unwrap() * 4096;
            let d = &self.parts.iter().find(|p| p.1 == dev).unwrap().2[start..];
            // Only a part that fits into one piece says a smaller count.
            let d = if count < PIECE as usize { &d[..count] } else { d };
            let pieces: Vec<_> = d.chunks(PIECE as usize).enumerate().filter(|(i, _)| (lo..=hi).contains(i)).map(|(i, d)| (format!("bk/{n}.{i}"), i, d.to_vec())).collect();
            pieces.into_iter().map(|(name, i, d)| {
                let l = format!("C {i} {} {}\n", d.len(), sha1(&d));
                self.out.insert(name, d);
                l
            }).collect()
        } else if c.contains("echo \"S $1 ") {
            let dev = between(c, "(dd if=", " ").unwrap();
            let start = between(c, "skip=$((", "+").unwrap().parse::<usize>().unwrap() * 4096;
            let count = between(c, "count=", " ").unwrap().parse::<usize>().unwrap() * 4096;
            let (lo, hi) = c.rsplit_once("spread ").unwrap().1.split_once(' ').map(|(a, b)| (a.parse::<usize>().unwrap(), b.trim().parse::<usize>().unwrap())).unwrap();
            let p = self.parts.iter_mut().find(|p| p.1 == dev).unwrap();
            if p.0 == self.restless.0 && self.restless.1 > 0 {
                self.restless.1 -= 1;
                p.2[0] ^= 1;
            }
            let at = |i: usize| start + i * PIECE as usize;
            (lo..=hi).rev().map(|i| format!("S {i} {}\n", sha1(&p.2[at(i)..(at(i) + count).min(p.2.len())]))).collect()
        } else if c.starts_with("rm -rf") && c.ends_with("/bk") {
            self.out.retain(|n, _| !n.starts_with("bk/"));
            String::new()
        } else if c.contains("echo HALTED") {
            "HALTED\n".into()
        } else if c.contains("echo GOOD $n") {
            let mut n = 0;
            for part in c.split(&format!("cat {DROP}/")).skip(1) {
                let (from, to) = (part.split(' ').next().unwrap(), between(part, &format!(">{work}/"), ";").unwrap());
                if let Some(d) = self.drop.remove(from) {
                    n += (between(part, "= '", "  -'").unwrap() == sha1(&d)) as usize;
                    self.work.insert(to.into(), d);
                }
            }
            format!("GOOD {n}\n")
        } else if let Some(name) = between(c, "/run.sh ", " <") {
            self.result = self.step(name);
            "STARTED\n".into()
        } else if c.contains("/st.") {
            self.result.clone()
        } else if c == format!("cat {work}/sums") {
            self.text("sums")
        } else if c.contains("echo LEFT") {
            if self.work.contains_key("man") { "LEFT\n".into() } else { String::new() }
        } else if c.contains("ml1rs.*") {
            (self.work, self.drop) = Default::default();
            self.out.retain(|n, _| !n.starts_with("rs/"));
            "CLEAN\n".into()
        } else if c.starts_with("tail") {
            "something\n".into()
        } else {
            panic!("unknown command: {c}")
        };
        Ok(r + "rc=0\n")
    }

    pub fn pull(&mut self, name: &str) -> Res<Vec<u8>> {
        self.pulls.push(name.into());
        let mut d = self.out.get(name).ok_or("No such file")?.clone();
        if std::mem::take(&mut self.damage) {
            d[0] ^= 1;
        }
        Ok(d)
    }

    pub fn push(&mut self, d: &[u8], name: &str) {
        self.drop.insert(name.into(), d.into());
    }
}

impl Lumin for Fake {
    fn pair(&mut self) -> Res<()> {
        Ok(())
    }
    fn offer(&mut self) -> Res<()> {
        self.pair()
    }
    fn packages(&mut self) -> Res<String> {
        Ok(self.listed.clone())
    }
    fn battery(&mut self) -> Res<String> {
        Ok(String::new())
    }
    fn release(&mut self) -> Res<String> {
        Ok(RELEASE.into())
    }
    fn log(&mut self) -> Res<String> {
        Ok(String::new())
    }
    fn running(&mut self) -> Res<String> {
        unreachable!()
    }
    fn launch(&mut self, _: &str) -> Res<String> {
        Ok(String::new())
    }
    fn stop(&mut self, _: &str) -> Res<String> {
        Ok(String::new())
    }
    fn uninstall(&mut self, _: &str) -> Res<String> {
        Ok(String::new())
    }
    fn install(&mut self, _: &[u8], _: bool, _: &mut dyn FnMut(u64)) -> Res<String> {
        Ok(String::new())
    }
    fn had_root(&mut self) -> bool {
        true
    }
    fn root(&mut self, c: &str, _: u64) -> Res<String> {
        if c != HOLD {
            self.trouble()?;
        }
        Fake::root(self, c)
    }
    fn serial(&mut self) -> Res<String> {
        Ok(self.serial.clone())
    }
    fn pull(&mut self, name: &str) -> Res<Vec<u8>> {
        self.trouble()?;
        Fake::pull(self, name)
    }
    fn push(&mut self, d: &[u8], name: &str) -> Res<()> {
        self.trouble()?;
        Fake::push(self, d, name);
        Ok(())
    }
    fn restart(&mut self) -> Res<()> {
        Ok(())
    }
}

/// Says yes, keeps what it was told, and stops when a part of the work begins.
#[derive(Default)]
pub struct Eyes {
    pub titles: Vec<String>,
    pub bars: Vec<(f32, crate::words::Pace)>,
    pub said: Vec<String>,
    pub asked: Vec<(String, String)>,
    pub no: bool,
    pub stop_at: Option<(&'static str, usize)>,
    pub stopped: bool,
}

impl Watch for Eyes {
    fn now(&mut self, n: Now) {
        self.titles.push(n.title.clone());
        self.bars.extend(n.done.zip(n.pace));
        if let Some((t, k)) = self.stop_at {
            self.stopped |= self.titles.iter().filter(|x| *x == t).count() >= k;
        }
    }
    fn say(&mut self, t: String) {
        self.said.push(t);
    }
    fn agree(&mut self, a: &str, b: &str) -> bool {
        self.asked.push((a.into(), b.into()));
        !self.no
    }
    fn stopped(&mut self) -> bool {
        self.stopped
    }
}

struct Bench {
    dir: PathBuf,
    fake: Fake,
    eyes: Eyes,
}

const ALL: What = What { calibration: false, in_use: false };

impl Bench {
    fn new(name: &str) -> Bench {
        let dir = std::env::temp_dir().join(format!("ml1-backup-{}-{name}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        Bench { dir, fake: Fake::default(), eyes: Eyes::default() }
    }
    fn about(&self) -> About {
        About { serial: self.fake.serial.clone(), name: "Magic Leap One".into(), ..Default::default() }
    }
    fn take(&mut self, extra: Extra) -> Res<(Saved, String)> {
        let (about, root, serial) = (self.about(), self.dir.join("saved"), self.fake.serial.clone());
        let mut t = Talk::new(&mut self.fake, &mut self.eyes, serial);
        take(&mut t, &root, &about, extra)
    }
    fn restore(&mut self, b: &Saved, what: What) -> Res<String> {
        let (about, home, root, serial) = (self.about(), self.dir.join("home"), self.dir.join("saved"), self.fake.serial.clone());
        let mut t = Talk::new(&mut self.fake, &mut self.eyes, serial);
        restore(&mut t, b, what, &about, &home, &root)
    }
    fn saved(&self) -> Vec<Saved> {
        list(&self.dir.join("saved"))
    }
}

impl Drop for Bench {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dir);
    }
}

#[test]
fn there_and_back() {
    let mut b = Bench::new("round");
    b.fake.damage = true;
    let (saved, text) = b.take(Extra::Nothing).unwrap();
    assert!(text.contains("Backup saved (") && b.fake.is_clean(), "{text}");
    assert_eq!(b.saved(), [saved.clone()]);
    assert_eq!(saved.what(), "data and calibration");
    #[cfg(unix)]
    for p in [&saved.dir, &saved.files_dir().join("data.cpio")] {
        assert_eq!(std::os::unix::fs::PermissionsExt::mode(&fs::metadata(p).unwrap().permissions()) & 0o77, 0, "private");
    }
    let before = b.fake.files.clone();
    assert!(b.restore(&saved, ALL).unwrap().starts_with("Nothing to restore"));
    assert!(b.eyes.asked.is_empty());

    b.fake.set("data/app/state", "level 1");
    b.fake.set("persist/wearable_cal/left", "9");
    b.fake.set("data/misc/vold/key", "newer");
    b.fake.set("data/mlog/log", "two");
    b.fake.files.remove("data/app/list");
    b.fake.files.get_mut("data/app").unwrap().rights.1 = 7;
    b.fake.files.insert("data/app/new".into(), entry("-rw-------", Some(b"mine")));
    let changed = b.fake.files.clone();
    let text = b.restore(&saved, ALL).unwrap();
    assert!(text.starts_with("3 files restored"), "{text}");
    assert!(b.eyes.asked[0].0.contains("3 files will be written (1 kB), replacing 2 existing files"), "{}", b.eyes.asked[0].0);
    assert!(b.fake.is_clean() && !b.dir.join("home").join(SERIAL).join(CUT_OFF).exists());
    let mut want = before;
    // Keys and logs are left out, and nothing is deleted.
    for keep in ["data/misc/vold/key", "data/mlog/log", "data/app/new"] {
        want.insert(keep.into(), changed[keep].clone());
    }
    assert_eq!(b.fake.files, want);

    // What was there before can be put back the same way.
    let old = b.saved().into_iter().find(|s| s.before).unwrap();
    assert_eq!(old.dir.parent(), saved.dir.parent());
    b.restore(&old, ALL).unwrap();
    let mut want = changed;
    want.insert("data/app/list".into(), b.fake.files["data/app/list"].clone());
    assert_eq!(b.fake.files, want);
}

/// What a user met with 82.5 GB of apps: the advice must not cost anybody an app.
#[test]
fn a_full_headset_gets_honest_advice() {
    crate::tests::own_home();
    let mut b = Bench::new("full");
    b.fake.room = (80_500_000, 24_600_000, 1_300_000);
    let e = b.take(Extra::Nothing).unwrap_err();
    assert!(e.contains("82.6 GB") && e.contains("25.2 GB") && e.contains("Do not remove an app that you cannot get again"), "{e}");
    let to = std::env::temp_dir().join(format!("ml1-full-{}", std::process::id()));
    let save = |b: &mut Bench| {
        let serial = b.fake.serial.clone();
        app::save(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), crate::lumin::FIRST, &to).unwrap_err()
    };
    let any = b.fake.files.values().find(|f| f.body.is_some()).unwrap().clone();
    b.fake.files.insert(format!("data/app/{}/manifest.xml", crate::lumin::FIRST), any);
    let e = save(&mut b);
    assert!(e.contains("too large") && e.contains("A backup is not possible") && !e.contains("holds it too"), "{e}");
    b.fake.room.0 = 2_000_000;
    let e = save(&mut b);
    assert!(e.contains("A backup of the headset holds it too"), "{e}");
    assert!(!to.exists(), "nothing was made here");
}

/// Half of the room was taken by a copy that was cut off with the cable. It must not stop the next one.
#[test]
fn leftovers_do_not_count_as_data() {
    crate::tests::own_home();
    let mut b = Bench::new("leftovers");
    // Small, because this computer needs room for it too. As it was: 350 MB to pack, with 150 MB of room.
    (b.fake.room, b.fake.left) = ((100_000, 400_000, 100_000), 250_000);
    b.take(Extra::Nothing).unwrap();
    assert_eq!(b.fake.left, 0);

    let made = crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap();
    b.fake.add_app(crate::lumin::FIRST, &made.data);
    b.fake.left = 250_000;
    let (serial, to) = (b.fake.serial.clone(), b.dir.join("saved").join("Apps"));
    app::save(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), crate::lumin::FIRST, &to).unwrap();
    assert!(b.fake.left == 0 && b.fake.is_clean());
}

/// Stopped at each part of the work: nothing stays on the headset, and no file here.
#[test]
fn saving_an_app_can_be_stopped() {
    crate::tests::own_home();
    let made = crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap();
    for at in ["Preparing the copy", "Copying the app", "Checking the copy"] {
        let mut b = Bench::new("app-stop");
        b.fake.add_app(crate::lumin::FIRST, &made.data);
        b.eyes.stop_at = Some((at, 1));
        let (serial, to) = (b.fake.serial.clone(), b.dir.join("saved").join("Apps"));
        let r = app::save(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), crate::lumin::FIRST, &to);
        assert_eq!(r.unwrap_err(), STOPPED, "{at}");
        assert!(b.fake.is_clean() && fs::read_dir(&to).unwrap().count() == 0, "{at}");
    }
}

/// The copy is the installed app, passes the check of an install, and the headset stays as it was.
#[test]
fn an_app_as_a_file() {
    crate::tests::own_home();
    let mut b = Bench::new("app");
    let made = crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap();
    b.fake.add_app(crate::lumin::FIRST, &made.data);
    b.fake.add_app("com.other.app", &made.data);
    let (before, to) = (b.fake.files.clone(), b.dir.join("saved").join("Apps"));
    let save = |b: &mut Bench, app: &str| {
        let serial = b.fake.serial.clone();
        app::save(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), app, &to)
    };
    // A piece that arrives damaged is fetched again.
    b.fake.damage = true;
    let (path, text) = save(&mut b, crate::lumin::FIRST).unwrap();
    assert!(text.starts_with("Desk Timer 0.2.0 saved (") && path.ends_with("Desk Timer 0.2.0.mpk"), "{text}");
    let again = crate::lumin::prepare(fs::read(&path).unwrap()).unwrap();
    assert!(!again.signed_here && again.package == crate::lumin::FIRST);
    assert_eq!(again.data, made.data, "signed by the same computer, so an update of it works");
    assert!(save(&mut b, crate::lumin::FIRST).unwrap().1.contains("is there already"));

    assert!(save(&mut b, "com.not.there").unwrap_err().contains("not among the apps"));
    for bad in ["com.a;reboot", "../x", "com.a b", "", "a'b"] {
        assert!(save(&mut b, bad).unwrap_err().contains("not a package name"), "{bad}");
    }
    assert!(save(&mut b, "com.other.app").unwrap_err().contains("instead of"));
    b.fake.set(&format!("data/app/{}/manifest.xml", crate::lumin::FIRST), "<manifest");
    assert!(save(&mut b, crate::lumin::FIRST).is_err());
    b.eyes.stopped = true;
    assert_eq!(save(&mut b, "com.other.app").unwrap_err(), STOPPED);
    assert!(b.fake.is_clean());
    b.fake.files.insert(format!("data/app/{}/manifest.xml", crate::lumin::FIRST), before[&format!("data/app/{}/manifest.xml", crate::lumin::FIRST)].clone());
    assert_eq!(b.fake.files, before);
    assert_eq!(fs::read_dir(&to).unwrap().count(), 1, "nothing half stays here");
    assert!(b.saved().is_empty(), "the folder is no backup");
}

/// "It comes empty": the app is a part of the system, and for Invaders not even the game.
#[test]
fn an_app_of_the_system_says_so() {
    crate::tests::own_home();
    let mut b = Bench::new("app-system");
    b.fake.system = vec!["com.magicleap.helio", INVADERS];
    let to = b.dir.join("Apps");
    let save = |b: &mut Bench, app: &str| {
        let serial = b.fake.serial.clone();
        app::one(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), app, &to).map(|k| k.text)
    };
    let e = save(&mut b, "com.magicleap.helio").unwrap_err();
    assert!(e.why == app::Why::Preinstalled && e.text.contains("came with the headset") && !e.text.contains("Grordbort"), "{e:?}");
    assert!(save(&mut b, INVADERS).unwrap_err().text.contains("The game itself came from Magic Leap's store"));
    assert!(!to.exists());
    // The game from the store takes the place of the one of the system, and is an app like any other.
    b.fake.add_named(INVADERS, &crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap().data);
    b.fake.own.insert(INVADERS.into(), 300_000);
    let text = save(&mut b, INVADERS).unwrap();
    assert!(text.contains(" saved (") && text.contains("The app has 307 MB of data of its own"), "{text}");
}

const INVADERS: &str = "com.magicleap.invaders";

#[test]
fn all_apps_as_files() {
    crate::tests::own_home();
    let mut b = Bench::new("apps");
    let made = crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap().data;
    for (i, app) in ["com.a.large", "com.b.broken", "com.c.small", "com.d.foreign", "com.e.full", "com.f.hidden", INVADERS].into_iter().enumerate() {
        b.fake.add_named(app, &made);
        let m = format!("data/app/{app}/manifest.xml");
        // Each with a title of its own.
        let titled = String::from_utf8_lossy(b.fake.body(&m)).replace("Desk Timer", &format!("App {i}"));
        b.fake.set(&m, &titled);
    }
    b.fake.sizes = [("com.a.large", 2_000_000), ("com.e.full", 800_000), ("com.c.small", 4)].map(|(a, k)| (a.to_string(), k)).into();
    b.fake.room.1 = 900_000;
    b.fake.own = [("com.c.small", 50_000), ("com.f.hidden", 10)].map(|(a, k)| (a.to_string(), k)).into();
    b.fake.set("data/app/com.b.broken/manifest.xml", "<manifest");
    let native = String::from_utf8_lossy(b.fake.body("data/app/com.d.foreign/manifest.xml")).replace("bin/index.js", "bin/app");
    b.fake.set("data/app/com.d.foreign/manifest.xml", &native);
    b.fake.files.insert("data/app/com.d.foreign/bin/app".into(), entry("-rwxr-xr-x", Some(&[&b"\x7fELF\x02\x01\x01"[..], &[0; 200]].concat())));
    b.fake.system = vec!["com.magicleap.helio", INVADERS];
    b.fake.listed = "com.a.large x\ncom.b.broken x\ncom.c.small x\ncom.magicleap.helio x\ncom.magicleap.invaders x\ncom.nowhere.app x\n".into();
    let (before, to) = (b.fake.files.clone(), b.dir.join("saved").join("Apps"));
    let all = |b: &mut Bench| {
        let serial = b.fake.serial.clone();
        apps::save_all(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), &to)
    };
    let run = all(&mut b).unwrap();
    let text = run.text(&to);
    let how: BTreeMap<_, _> = run.apps.iter().map(|a| (a.app.as_str(), a.end.as_ref().unwrap().as_ref().map(|k| k.new).map_err(|e| e.why))).collect();
    use app::Why::*;
    assert_eq!(how, [("com.a.large", Err(TooLarge)), ("com.b.broken", Err(Failed)), ("com.c.small", Ok(true)), ("com.d.foreign", Err(Foreign)), ("com.e.full", Err(NoRoom)), ("com.f.hidden", Ok(true)), (INVADERS, Ok(true))].into(), "{text}");
    assert_eq!((run.apps[0].app.as_str(), &run.system[..], &run.lost[..]), ("com.c.small", &["com.magicleap.helio".to_string()][..], &["com.nowhere.app".to_string()][..]));
    assert!(text.starts_with("3 of 7 added apps are saved in:") && text.contains("Do not remove an app that is not saved") && !run.complete(), "{text}");
    for line in ["Too large:\n  com.a.large is too large", "cannot be saved:\n  com.d.foreign: App 3 was not published", "nor among those of the system:\n  com.nowhere.app", "file alone may not be enough:\n  App 2 0.2.0: 51 MB"] {
        assert!(text.contains(line), "{line} is missing in {text}");
    }
    assert_eq!(fs::read_dir(&to).unwrap().count(), 3);
    assert!(b.eyes.titles.iter().any(|t| t == "App 1 of 7: Copying the app"), "{:?}", b.eyes.titles);

    // Again: nothing is copied that is there and whole. A file that is not gets a new one beside it.
    let hidden = to.join("App 5 0.2.0.mpk");
    let mut data = fs::read(&hidden).unwrap();
    data[200] ^= 1;
    fs::write(&hidden, data).unwrap();
    b.fake.set("data/app/com.c.small/manifest.xml", &String::from_utf8_lossy(b.fake.body("data/app/com.c.small/manifest.xml")).replace("0.2.0", "0.2.1"));
    b.fake.pulls.clear();
    let run = all(&mut b).unwrap();
    let new: Vec<_> = run.apps.iter().filter_map(|a| Some((a.app.as_str(), a.end.as_ref()?.as_ref().ok()?.new))).collect();
    assert_eq!(new.into_iter().collect::<BTreeMap<_, _>>(), [("com.c.small", true), ("com.f.hidden", true), (INVADERS, false)].into());
    assert!(run.text(&to).contains("Saved before, and still the same:\n  App 6 0.2.0"));
    assert!(to.join("App 2 0.2.1.mpk").exists() && to.join("App 5 0.2.0 (2).mpk").exists());
    b.fake.files.insert("data/app/com.c.small/manifest.xml".into(), before["data/app/com.c.small/manifest.xml"].clone());

    // Signed on another computer: the copy has a list of its own, and is still the same app.
    let list = format!("data/app/{INVADERS}/digest.sha512.signed");
    b.fake.set(&list, "another computer's");
    let before_it = b.fake.packed;
    let run = all(&mut b).unwrap();
    assert!(run.apps.iter().any(|a| a.app == INVADERS && matches!(&a.end, Some(Ok(k)) if !k.new)) && run.text(&to).contains("still the same:"));
    assert_eq!(b.fake.packed - before_it, 2, "only those that cannot be saved are tried again");
    b.fake.files.insert(list.clone(), before[&list].clone());

    // One more file than in the copy, and the headset cannot read it: that is not the same app. And
    // what has to be said about a single copy is also in the list.
    let more = format!("data/app/{INVADERS}/bin/more.js");
    b.fake.files.insert(more.clone(), entry("-rw-r--r--", Some(b"1")));
    b.fake.unread = Some(more.clone());
    b.fake.stays = true;
    let run = all(&mut b).unwrap();
    assert!(run.apps.iter().any(|a| a.app == INVADERS && matches!(&a.end, Some(Ok(k)) if k.new)), "{}", run.text(&to));
    assert!(run.left && run.text(&to).contains("still on the headset"));
    (b.fake.unread, b.fake.stays) = (None, false);
    b.fake.files.remove(&more);
    b.fake.files.insert(format!("data/app/{INVADERS}/link"), Entry { body: None, ..entry("lrwxrwxrwx", None) });
    for _ in 0..2 {
        let run = all(&mut b).unwrap();
        assert!(!run.left && run.text(&to).contains("try these first:\n  App 6 0.2.0: 1 links"), "{}", run.text(&to));
    }
    b.fake.files.remove(&format!("data/app/{INVADERS}/link"));
    assert!(b.fake.files == before && b.fake.is_clean());
}

/// What ends the whole run, and what the list says then.
#[test]
fn saving_all_apps_can_end_early() {
    crate::tests::own_home();
    let made = crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap().data;
    let bench = |name: &str| {
        let mut b = Bench::new(name);
        for app in ["com.a.one", "com.b.two", "com.c.three"] {
            b.fake.add_named(app, &made);
        }
        b
    };
    let all = |b: &mut Bench, to: &std::path::Path| {
        let serial = b.fake.serial.clone();
        apps::save_all(&mut Talk::new(&mut b.fake, &mut b.eyes, serial), to)
    };
    let mut b = bench("apps-stop");
    let to = b.dir.join("Apps");
    b.eyes.stop_at = Some(("App 2 of 3: Copying the app", 1));
    let run = all(&mut b, &to).unwrap();
    let text = run.text(&to);
    assert!(run.ended.as_deref() == Some(STOPPED) && !run.complete(), "{text}");
    assert!(text.starts_with("Stopped. 1 of 3 added apps") && text.contains("Not looked at any more:\n  com.b.two\n  com.c.three"), "{text}");
    assert!(b.fake.is_clean() && fs::read_dir(&to).unwrap().count() == 1);

    // Stopped while it compares: no new copy begins.
    b.eyes.stopped = false;
    b.eyes.stop_at = Some(("App 1 of 3: Comparing with the copy on this computer", 1));
    let before = b.fake.packed;
    let run = all(&mut b, &to).unwrap();
    assert!(run.ended.as_deref() == Some(STOPPED) && run.apps.iter().all(|a| a.end.is_none()), "{}", run.text(&to));
    assert_eq!(b.fake.packed, before);

    // All are saved. What the headset lists and nobody finds does not change that.
    b.eyes.stop_at = None;
    b.eyes.stopped = false;
    b.fake.listed = "com.a.one x\ncom.nowhere.app x\n".into();
    let run = all(&mut b, &to).unwrap();
    assert!(run.complete() && run.lost == ["com.nowhere.app"], "{}", run.text(&to));

    // This computer cannot keep anything: the folder is a file.
    let mut b = bench("apps-disk");
    fs::create_dir_all(&b.dir).unwrap();
    let to = b.dir.join("Apps");
    fs::write(&to, "mine").unwrap();
    let run = all(&mut b, &to).unwrap();
    assert!(run.apps.iter().all(|a| a.end.is_none()) && run.text(&to).starts_with("Ended early: "), "{}", run.text(&to));
    assert_eq!(fs::read_to_string(&to).unwrap(), "mine");
}

#[test]
fn only_the_calibration() {
    let mut b = Bench::new("calibration");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    b.fake.set("data/app/state", "level 1");
    b.fake.set("persist/wearable_cal/left", "9");
    b.restore(&saved, What { calibration: true, in_use: false }).unwrap();
    assert_eq!((b.fake.body("data/app/state"), b.fake.body("persist/wearable_cal/left")), (&b"level 1"[..], &b"0.123"[..]));
}

#[test]
fn files_in_use_stay_unless_wanted() {
    let mut b = Bench::new("open");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    b.fake.set("data/app/state", "level 1");
    b.fake.open.insert("data/app/state".into());
    let text = b.restore(&saved, ALL).unwrap();
    assert!(text.contains("1 file is in use") && b.fake.body("data/app/state") == b"level 1", "{text}");
    b.restore(&saved, What { calibration: false, in_use: true }).unwrap();
    assert_eq!(b.fake.body("data/app/state"), b"level 7");
}

#[test]
fn separate_headsets_and_legacy_backups() {
    let mut b = Bench::new("separate");
    let root = b.dir.join("saved");
    let (mut first, _) = b.take(Extra::Nothing).unwrap();
    assert_eq!(first.dir.parent().unwrap(), root.join(format!("ml1-{SERIAL}")));
    let second_serial = "G0000M000001";
    b.fake.serial = second_serial.into();
    let (second, _) = b.take(Extra::Nothing).unwrap();
    assert_ne!(first.dir.parent(), second.dir.parent());
    assert_eq!(b.saved().len(), 2);
    assert_eq!(list_for(&root, second_serial), [second.clone()]);

    // A misplaced folder must not show up under the other headset.
    let misplaced = second.dir.parent().unwrap().join(first.dir.file_name().unwrap());
    fs::rename(&first.dir, &misplaced).unwrap();
    assert_eq!(b.saved(), [second.clone()]);
    assert!(list_for(&root, SERIAL).is_empty());

    // The original flat layout is still usable without moving or renaming anything.
    first.dir = root.join(first.dir.file_name().unwrap());
    fs::rename(&misplaced, &first.dir).unwrap();
    assert_eq!(list_for(&root, SERIAL), [first.clone()]);
    assert_eq!(list_for(&root, second_serial), [second]);
    assert_eq!(b.saved().len(), 2);
    assert!(b.restore(&first, ALL).is_err());
    b.fake.serial = SERIAL.into();
    assert!(b.restore(&first, ALL).unwrap().starts_with("Nothing to restore"));
}

#[test]
fn changed_backup_is_rejected_before_restore() {
    let mut b = Bench::new("changed");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    let mut replaced = saved.clone();
    replaced.serial = "G0000M000001".into();
    replaced.save().unwrap();
    assert!(b.restore(&saved, ALL).unwrap_err().contains("backup has changed"));
    assert!(b.eyes.asked.is_empty());
}

#[test]
fn refuses_what_does_not_belong() {
    let mut b = Bench::new("refuse");
    let (mut saved, _) = b.take(Extra::Nothing).unwrap();
    b.fake.set("data/app/state", "level 1");
    let before = b.fake.files.clone();
    b.eyes.no = true;
    assert_eq!(b.restore(&saved, ALL).unwrap_err(), STOPPED);
    b.eyes.no = false;
    b.fake.serial = "G0000M000001".into();
    assert!(b.restore(&saved, ALL).unwrap_err().contains("belongs to the headset G0000M000000"));
    b.fake.serial = SERIAL.into();
    saved.release = RELEASE.replace("0.98.35", "0.98.30");
    assert!(b.restore(&saved, ALL).unwrap_err().contains("another version"));
    saved.release = RELEASE.into();
    let cpio = saved.files_dir().join("data.cpio");
    let mut d = fs::read(&cpio).unwrap();
    d[700] ^= 1;
    fs::write(&cpio, d).unwrap();
    assert!(b.restore(&saved, ALL).unwrap_err().contains("damaged"));
    assert!(b.fake.files == before && b.fake.is_clean());
    assert_eq!(b.saved().len(), 1, "no empty backup of old files");
}

#[test]
fn it_stays_awake_meanwhile() {
    let mut b = Bench::new("awake");
    b.take(Extra::Nothing).unwrap();
    assert_eq!(b.fake.holds, 1, "a short job needs one");
    assert!(b.eyes.said.iter().any(|t| t.contains("Keeping the headset awake")));
    // Gone and back: it may have restarted, so the hold is renewed.
    b.fake.trouble = ["USB: connection lost (No such device)"].into();
    b.take(Extra::Nothing).unwrap();
    assert_eq!(b.fake.holds, 3);
    // Without it the work goes on, and the person learns what to do.
    b.fake.sleepy = true;
    b.take(Extra::Nothing).unwrap();
    assert!(b.eyes.said.iter().any(|t| t.contains("Could not keep") && t.contains(NO_SLEEP)));
}

/// The cable comes out at any call, once.
#[test]
fn a_lost_cable_costs_nothing() {
    const CALLS: usize = 80;
    let left: usize = std::thread::scope(|s| {
        let some = |k: usize| {
            let mut b = Bench::new(&format!("cable-{k}"));
            let mut left = 0;
            for at in (k..CALLS).step_by(8) {
                b.fake.trouble = std::iter::repeat_n("", at).chain(["USB: connection lost (No such device)"]).collect();
                let (saved, _) = b.take(Extra::Nothing).unwrap();
                b.fake.set("data/app/state", "level 1");
                b.restore(&saved, ALL).unwrap();
                assert!(b.fake.body("data/app/state") == b"level 7" && b.fake.is_clean(), "{at}");
                left += b.fake.trouble.len();
                fs::remove_dir_all(b.dir.join("saved")).unwrap();
            }
            left
        };
        (0..8).map(|k| s.spawn(move || some(k))).collect::<Vec<_>>().into_iter().map(|t| t.join().unwrap()).sum()
    });
    assert!(left > 0, "the last ones come after the end, so every call was hit");
}

#[test]
fn trouble_before_and_during_the_exchange() {
    let mut b = Bench::new("steps");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    b.fake.set("data/app/state", "level 1");
    for step in ["survey", "stage"] {
        b.fake.fail = Some(step);
        let e = b.restore(&saved, ALL).unwrap_err();
        assert!(e.contains("on purpose"), "{e}");
        assert!(b.fake.body("data/app/state") == b"level 1" && b.fake.is_clean() && b.saved().len() == 1, "{step}");
    }
    b.eyes.stop_at = Some(("Preparing the files", 1));
    assert_eq!(b.restore(&saved, ALL).unwrap_err(), STOPPED);
    assert!(b.fake.is_clean() && b.saved().len() == 1);
    (b.eyes.stop_at, b.eyes.stopped) = (None, false);

    b.fake.fail = Some("commit");
    let e = b.restore(&saved, ALL).unwrap_err();
    assert!(e.contains("once more") && b.dir.join("home").join(SERIAL).join(CUT_OFF).exists(), "{e}");
    assert_eq!(b.saved().len(), 2, "the old files are kept");
    b.restore(&saved, ALL).unwrap();
    assert!(b.fake.body("data/app/state") == b"level 7" && b.fake.is_clean());
    assert!(!b.dir.join("home").join(SERIAL).join(CUT_OFF).exists());
}

#[test]
fn a_stopped_copy_leaves_nothing() {
    let mut b = Bench::new("stop");
    b.eyes.stop_at = Some(("Copying your data", 1));
    assert_eq!(b.take(Extra::Nothing).unwrap_err(), STOPPED);
    assert!(b.fake.is_clean() && b.saved().is_empty() && fs::read_dir(b.dir.join("saved")).unwrap().next().is_none());
}

#[test]
fn every_partition_with_a_stop_in_between() {
    let mut b = Bench::new("images");
    b.fake.restless = ("eks", 1);
    b.eyes.stop_at = Some(("Copying the partitions", 5));
    let e = b.take(Extra::All).unwrap_err();
    assert_eq!(e, STOPPED);
    assert!(b.fake.is_clean());
    let first = b.saved().remove(0);
    assert_eq!((first.files, &first.images[..]), (true, "part"));
    (b.eyes.stop_at, b.eyes.stopped) = (None, false);
    let (saved, _) = b.take(Extra::All).unwrap();
    assert_eq!((&saved.dir, &saved.images[..], b.saved().len()), (&first.dir, "yes", 1), "goes on in the same folder");
    for (n, _, d) in b.fake.parts.iter().filter(|p| p.0 != "sda") {
        let f = fs::read(saved.images_dir().join(format!("{n}.img")));
        assert!(if *n == "UDA" { f.is_err() } else { f.unwrap() == *d }, "{n}");
    }
    let sums = fs::read_to_string(saved.images_dir().join("SHA256SUMS")).unwrap();
    assert_eq!(sums.lines().count(), EXPECTED.len());
    let (disk, image) = (&b.fake.parts.last().unwrap().2, |n: &str| fs::read(saved.images_dir().join(n)).unwrap());
    assert!(image("gpt-first.img") == disk[..6 * 4096] && image("gpt-last.img") == disk[15 * 4096..]);
    let fetched = |n: &str| b.fake.pulls.iter().filter(|p| p.starts_with(&format!("bk/{n}."))).count();
    assert_eq!((fetched("APP"), fetched("APP_b"), fetched("eks")), (3, 0, 2), "nothing twice, nothing for empty pieces, and once more after a change");
    assert!(b.fake.is_clean());

    // A large one that changes: only the changed piece comes again.
    let mut c = Bench::new("images-change");
    c.fake.restless = ("APP", 1);
    let (large, _) = c.take(Extra::All).unwrap();
    assert!(large.images == "yes" && fs::read(large.images_dir().join("APP.img")).unwrap() == c.fake.parts.iter().find(|p| p.0 == "APP").unwrap().2);
    let pulls = |k: usize| c.fake.pulls.iter().filter(|p| **p == format!("bk/APP.{k}")).count();
    assert_eq!([pulls(0), pulls(1), pulls(2)], [2, 1, 1]);
    c.fake.restless = ("APP", 99);
    fs::remove_dir_all(&large.dir).unwrap();
    let (large, text) = c.take(Extra::All).unwrap();
    assert!(text.contains("are not in it: APP") && !large.images_dir().join("APP.part").exists() && !large.images_dir().join("APP.state").exists(), "{text}");

    // One that never holds still is left out, and the backup says so.
    b.fake.restless = ("eks", 99);
    fs::remove_dir_all(&saved.dir).unwrap();
    let (saved, text) = b.take(Extra::All).unwrap();
    assert!(text.contains("are not in it: eks") && saved.images == "part", "{text}");
}

#[test]
fn the_kernel_without_the_large_ones() {
    let mut b = Bench::new("startup");
    b.eyes.stop_at = Some(("Copying the partitions", 5));
    assert_eq!(b.take(Extra::Startup).unwrap_err(), STOPPED);
    (b.eyes.stop_at, b.eyes.stopped) = (None, false);
    let first = b.saved().remove(0);
    assert_eq!(first.images, "startup-part");
    // Somebody who wants everything now gets a new backup; the small one stays for its own kind.
    let (all, _) = b.take(Extra::All).unwrap();
    assert!(all.dir != first.dir && all.images == "yes");
    fs::remove_dir_all(&all.dir).unwrap();

    // Cut off between the image and its sum, as 0.4.0 could be, and the other way round.
    let dir = first.images_dir();
    fs::write(dir.join("kernel.img"), "half").unwrap();
    let mut sums = fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    sums += &format!("{}  MDA.img\n{}  mlco", "0".repeat(64), "1".repeat(64));
    let _ = fs::remove_file(dir.join("MDA.img"));
    fs::write(dir.join("SHA256SUMS"), sums).unwrap();
    let (saved, text) = b.take(Extra::Startup).unwrap();
    assert_eq!((&saved.dir, &saved.images[..], saved.what()), (&first.dir, "startup", "data, calibration, kernel, and startup files"), "{text}");
    let sums = fs::read_to_string(dir.join("SHA256SUMS")).unwrap();
    let mut names: Vec<_> = sums.lines().map(|l| l.split_once("  ").unwrap()).map(|(h, n)| {
        assert_eq!(h, crate::hex::to(&sha2::Sha256::digest(fs::read(dir.join(n)).unwrap())), "{n}");
        n.trim_end_matches(".img")
    }).collect();
    names.sort();
    let mut want: Vec<_> = EXPECTED.into_iter().filter(|n| !["APP", "APP_b", "vendor", "vendor_b"].contains(n)).collect();
    want.sort();
    assert_eq!(names, want);
    assert!(b.fake.is_clean());
}

/// Every command waits for the headset's root shell, so a hundred of them would be a quarter of an hour.
#[test]
fn small_partitions_go_together_and_the_bar_goes_once() {
    let mut b = Bench::new("together");
    let (saved, _) = b.take(Extra::All).unwrap();
    assert_eq!(saved.images, "yes");
    let asked = b.fake.batches;
    assert!((1..=4).contains(&asked), "{asked}");
    let bars = std::mem::take(&mut b.eyes.bars);
    assert!(bars.windows(2).all(|w| w[0].0 <= w[1].0), "{bars:?}");
    let last = bars.last().unwrap();
    assert!(last.0 == 1.0 && last.1.left == "Under a minute", "{last:?}");
    let (done, of) = last.1.amount.split_once(" of ").unwrap();
    assert_eq!(done, of);

    // Stopped among the small ones: the finished ones are not fetched again.
    let mut b = Bench::new("together-stop");
    b.eyes.stop_at = Some(("Copying the partitions", 20));
    assert_eq!(b.take(Extra::All).unwrap_err(), STOPPED);
    let there: Vec<String> = fs::read_dir(b.saved()[0].images_dir()).unwrap().flatten().filter_map(|f| f.file_name().to_str()?.strip_suffix(".img").map(String::from)).collect();
    assert!(there.len() > 5, "{there:?}");
    (b.eyes.stop_at, b.eyes.stopped) = (None, false);
    b.fake.pulls.clear();
    b.eyes.bars.clear();
    let (saved, _) = b.take(Extra::All).unwrap();
    assert!(saved.images == "yes" && there.iter().all(|n| !b.fake.pulls.contains(&format!("bk/{n}.0"))));
    assert!(b.eyes.bars[0].0 > 0.0 && b.eyes.bars.last().unwrap().0 == 1.0);
}

#[test]
fn deleting_takes_only_what_is_ours() {
    let mut b = Bench::new("delete");
    let home = b.dir.join("home");
    let (one, _) = b.take(Extra::Startup).unwrap();
    let (two, _) = b.take(Extra::Nothing).unwrap();
    // It changed since somebody looked.
    let old = Saved { images: String::new(), ..one.clone() };
    assert!(old.delete(&home).unwrap_err().contains("Look at the list again"));
    // A restore was cut off.
    let mark = home.join(SERIAL).join(CUT_OFF);
    files::replace(&mark, "").unwrap();
    assert!(one.delete(&home).unwrap_err().contains("Finish that restore first") && one.files_dir().exists());
    fs::remove_file(&mark).unwrap();
    // Somebody's own notes stay, and nothing outside goes through a link.
    fs::write(one.dir.join("my notes.txt"), "keep").unwrap();
    let outside = b.dir.join("outside");
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("photo"), "keep").unwrap();
    #[cfg(unix)]
    {
        fs::rename(one.images_dir(), b.dir.join("moved")).unwrap();
        std::os::unix::fs::symlink(&outside, one.images_dir()).unwrap();
        std::os::unix::fs::symlink(&outside, one.files_dir().join("link")).unwrap();
    }
    assert!(one.delete(&home).unwrap().contains("Other files in its folder were kept"));
    assert!(one.dir.join("my notes.txt").exists() && !one.files_dir().exists() && outside.join("photo").exists());
    assert_eq!(b.saved(), [two.clone()]);
    // The last one takes the headset's folder with it.
    assert!(two.delete(&home).unwrap().contains("freed"));
    assert!(b.saved().is_empty() && fs::read_dir(b.dir.join("saved")).unwrap().all(|e| e.unwrap().path() == one.dir.parent().unwrap()));
    assert!(two.delete(&home).is_err());

    // A computer that went off in the middle leaves something that can be seen and deleted.
    let about = b.about();
    let cut = Saved::new(&b.dir.join("saved"), &about, "x", false).unwrap();
    assert_eq!((b.saved(), cut.what(), cut.complete()), (vec![cut.clone()], "incomplete backup", false));
    cut.delete(&home).unwrap();
    assert!(b.saved().is_empty());
}

#[test]
fn a_short_list_is_not_called_complete() {
    let mut b = Bench::new("short");
    b.fake.parts.retain(|p| p.0 != "kernel");
    let (saved, text) = b.take(Extra::Startup).unwrap();
    assert!(text.contains("did not show these partitions, so they are not in it: kernel.") && saved.images == "startup-part", "{text}");
    assert!(saved.what().contains("incomplete"));

    let mut b = Bench::new("table");
    b.fake.parts.last_mut().unwrap().2[4096] = 0;
    let (saved, text) = b.take(Extra::Startup).unwrap();
    assert!(text.contains("partition table does not look") && saved.images == "startup-part", "{text}");
}

#[test]
fn cut_off_marker_clears_only_on_verified_matching_noop() {
    let mut b = Bench::new("cutoff-noop");
    let (saved1, _) = b.take(Extra::Nothing).unwrap();
    let (saved2, _) = b.take(Extra::Nothing).unwrap();
    let mark = b.dir.join("home").join(SERIAL).join(CUT_OFF);
    let name1 = saved1.dir.file_name().unwrap().to_str().unwrap();
    let marker = format!("dir={name1}\ncalibration=false\nin_use=false\n");
    files::replace(&mark, &marker).unwrap();

    // 1. Calibration-only no-op does NOT clear a full-restore marker.
    let cal_only = What { calibration: true, in_use: false };
    assert!(b.restore(&saved1, cal_only).unwrap().starts_with("Nothing to restore"));
    assert!(mark.exists(), "calibration-only compare must not clear a full-restore marker");

    // 2. Full verified no-op of the SAME backup clears the marker.
    assert!(b.restore(&saved1, ALL).unwrap().starts_with("Nothing to restore"));
    assert!(!mark.exists(), "verified matching no-op must clear the marker");

    // 3. Full verified no-op of ANOTHER complete backup also clears an old marker so recovery can never jam.
    files::replace(&mark, &marker).unwrap();
    assert!(b.restore(&saved2, ALL).unwrap().starts_with("Nothing to restore"));
    assert!(!mark.exists(), "full verified restore of another complete backup must clear the marker");

    // 4. Legacy empty marker is cleared by full restore, not by calibration-only.
    files::replace(&mark, "").unwrap();
    assert!(b.restore(&saved1, cal_only).unwrap().starts_with("Nothing to restore"));
    assert!(mark.exists(), "legacy empty marker must stay after calibration-only");
    assert!(b.restore(&saved1, ALL).unwrap().starts_with("Nothing to restore"));
    assert!(!mark.exists(), "legacy empty marker clears after verified full restore");
}

/// A restore changed only the owner of a file. To take that back, its contents are not needed, and
/// what was written since stays.
#[test]
fn what_changed_only_rights_can_be_taken_back() {
    let mut b = Bench::new("rights-back");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    b.fake.files.get_mut("data/app/state").unwrap().rights.1 = 7;
    b.fake.set("data/misc/wifi.conf", "other");
    b.restore(&saved, ALL).unwrap();
    assert_eq!((b.fake.files["data/app/state"].rights.1, b.fake.body("data/misc/wifi.conf")), (1000, &b"net"[..]));
    let old = b.saved().into_iter().find(|s| s.before).unwrap();
    b.fake.set("data/app/state", "level 8");
    let text = b.restore(&old, ALL).unwrap();
    assert!(text.starts_with("1 file restored") && !text.contains("cut off"), "{text}");
    assert_eq!((b.fake.files["data/app/state"].rights.1, b.fake.body("data/app/state")), (7, &b"level 8"[..]));
    assert_eq!(b.fake.body("data/misc/wifi.conf"), b"other");

    // One such file is gone: the others still go back. And the question tells what happens.
    let mut c = Bench::new("rights-gone");
    let (saved, _) = c.take(Extra::Nothing).unwrap();
    for f in ["data/app/state", "data/app/list"] {
        c.fake.files.get_mut(f).unwrap().rights.1 = 7;
    }
    let text = c.restore(&saved, ALL).unwrap();
    assert!(text.starts_with("Ownership and permissions restored"), "{text}");
    assert!(c.eyes.asked.last().unwrap().0.contains("file contents already match"));
    let old = c.saved().into_iter().find(|s| s.before).unwrap();
    c.fake.files.remove("data/app/state");
    c.fake.set("data/app/list", "new");
    c.restore(&old, ALL).unwrap();
    let (short, long) = c.eyes.asked.last().unwrap();
    assert!(short.contains("what is in the files now stays") && long.contains("1 left out: not on the headset any more"), "{short}\n{long}");
    assert_eq!((c.fake.files["data/app/list"].rights.1, c.fake.body("data/app/list"), c.fake.files.contains_key("data/app/state")), (7, &b"new"[..], false));
}

/// The marker of a restore that was cut off stays until everything that it wanted is done, also if a
/// smaller one comes between. But it never keeps anybody from another restore.
#[test]
fn a_cut_off_restore_is_not_forgotten_and_blocks_nothing() {
    let mut b = Bench::new("cutoff-kept");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    let (other, _) = b.take(Extra::Nothing).unwrap();
    let home = b.dir.join("home");
    let mark = home.join(SERIAL).join(CUT_OFF);
    let calibration = What { calibration: true, in_use: false };
    let plain = What { calibration: false, in_use: false };
    let spoil = |b: &mut Bench| {
        b.fake.set("data/app/state", "level 1");
        b.fake.set("persist/wearable_cal/left", "9");
    };
    let cut = |b: &mut Bench, from: &Saved, what| {
        b.fake.fail = Some("commit");
        assert!(b.restore(from, what).unwrap_err().contains("once more"));
        b.fake.fail = None;
    };
    // One of everything, then one of the calibration, both cut off. The second one is finished.
    spoil(&mut b);
    cut(&mut b, &saved, ALL);
    let first = fs::read_to_string(&mark).unwrap();
    spoil(&mut b);
    cut(&mut b, &saved, calibration);
    b.fake.set("persist/wearable_cal/left", "9");
    b.restore(&saved, calibration).unwrap();
    assert_eq!(fs::read_to_string(&mark).unwrap(), first);
    assert!(saved.delete(&home).unwrap_err().contains("cut off"));

    // Files in use count only if the first one wanted them.
    for (wanted, stays) in [(true, true), (false, false)] {
        let _ = fs::remove_file(&mark);
        spoil(&mut b);
        cut(&mut b, &saved, What { calibration: false, in_use: wanted });
        spoil(&mut b);
        b.fake.open.insert("data/app/state".into());
        let text = b.restore(&saved, plain).unwrap();
        assert!(text.contains("1 file is in use") && text.contains("still not finished. Close all apps") == stays, "{text}");
        assert_eq!((b.fake.body("data/app/state"), mark.exists()), (&b"level 1"[..], stays));
        let text = b.restore(&saved, plain).unwrap();
        assert!(text.starts_with("Nothing to restore") && text.contains("still not finished") == stays, "{text}");
        assert_eq!(mark.exists(), stays);
        b.fake.open.clear();
    }

    // Any whole backup finishes it. And what was kept before a restore can go back at any time.
    cut(&mut b, &saved, ALL);
    let old = b.saved().into_iter().find(|s| s.before).unwrap();
    spoil(&mut b);
    b.restore(&old, ALL).unwrap();
    assert!(mark.exists());
    // Before 0.8.3 it did not say which backup it was about.
    files::replace(&mark, "").unwrap();
    assert!(b.restore(&old, ALL).unwrap().starts_with("Nothing to restore"));
    assert!(mark.exists(), "that holds only some of the files");
    spoil(&mut b);
    b.restore(&other, ALL).unwrap();
    assert!(!mark.exists() && b.fake.is_clean());
}

/// Two restores cut off, one after the other: what either of them wanted stays open.
#[test]
fn a_second_restore_that_is_cut_off_counts_too() {
    let mut b = Bench::new("cutoff-two");
    let (saved, _) = b.take(Extra::Nothing).unwrap();
    let (other, _) = b.take(Extra::Nothing).unwrap();
    let mark = b.dir.join("home").join(SERIAL).join(CUT_OFF);
    let plain = What { calibration: false, in_use: false };
    let calibration = What { calibration: true, in_use: true };
    let spoil = |b: &mut Bench| {
        b.fake.set("data/app/state", "level 1");
        b.fake.set("data/misc/wifi.conf", "other");
        b.fake.set("persist/wearable_cal/left", "9");
    };
    let cut = |b: &mut Bench, from: &Saved, what| {
        b.fake.fail = Some("commit");
        assert!(b.restore(from, what).unwrap_err().contains("once more"));
        b.fake.fail = None;
    };
    spoil(&mut b);
    b.restore(&saved, ALL).unwrap();
    let old = b.saved().into_iter().find(|s| s.before).unwrap();

    // The calibration, then everything of another backup but a file in use: now the calibration
    // alone is not enough.
    spoil(&mut b);
    cut(&mut b, &saved, calibration);
    b.fake.open.insert("data/app/state".into());
    cut(&mut b, &other, plain);
    b.fake.open.clear();
    b.restore(&saved, calibration).unwrap();
    assert!(mark.exists(), "the data is still open");
    b.restore(&saved, ALL).unwrap();
    assert!(!mark.exists());

    // The same with one that is taken back.
    spoil(&mut b);
    cut(&mut b, &saved, calibration);
    b.fake.set("data/app/state", "level 7");
    b.fake.set("data/misc/wifi.conf", "net");
    cut(&mut b, &old, ALL);
    b.restore(&saved, calibration).unwrap();
    assert!(mark.exists(), "what was taken back is still open");
    b.restore(&saved, ALL).unwrap();
    assert!(!mark.exists());

    // Everything with the files in use, then again without them, when none was. Later one is.
    spoil(&mut b);
    cut(&mut b, &saved, What { calibration: false, in_use: true });
    cut(&mut b, &saved, plain);
    spoil(&mut b);
    b.fake.open.insert("data/app/state".into());
    b.restore(&saved, plain).unwrap();
    assert!(mark.exists(), "a file that the first one wanted is left out");
    b.fake.open.clear();
    b.restore(&saved, plain).unwrap();
    assert!(!mark.exists());

    // Only the calibration, of two backups: the calibration of either is enough.
    for from in [&saved, &other] {
        b.fake.set("persist/wearable_cal/left", "9");
        cut(&mut b, from, calibration);
    }
    b.restore(&saved, calibration).unwrap();
    assert!(!mark.exists() && b.fake.is_clean());
}

#[test]
fn dates_and_names() {
    assert_eq!(date(0), "1970-01-01 00:00 UTC");
    assert_eq!(date(951_782_400), "2000-02-29 00:00 UTC");
    assert_eq!(date(1_798_293_900), "2026-12-26 14:05 UTC");
    assert_eq!([size(0), size(1), size(1_500_000), size(18_000_000_000)], ["0 kB", "1 kB", "1 MB", "18.0 GB"]);
    assert!(free(Path::new(".")).is_some_and(|n| n > 0));
    assert!(parse_meta("x").unwrap().0.is_empty());
}
