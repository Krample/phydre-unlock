//! Compares a backup set with what is on the headset now and decides, per file, what to do.

use super::set::{Meta, Set, Tree};
use std::collections::{BTreeMap, BTreeSet};

/// Never written, whatever is asked. Keys and the records bound to them only work with the
/// secure OS state they were made with; after a wipe the headset makes new ones, and old
/// ones on top of those would lock the new data.
const KEYS: &[&str] = &[
    "data/misc/vold", "data/misc/keystore", "data/misc/gatekeeper", "data/misc/user_management",
    "data/misc/login_service", "data/misc/systemkeys", "data/ss", "data/security", "data/system/sensor_service/hmac_key",
];
/// Logs and scratch files: left out unless named with --only.
const SCRATCH: &[&str] = &[
    "data/mlog", "data/tombstones", "data/anr", "data/bootchart", "data/lost+found", "data/local", "data/wearable/panic",
    "data/misc/bluedroid_log", "data/misc/boottrace", "data/misc/trace", "data/misc/wifi/supplicant.log",
    // The root shell's own, also those of versions up to 0.6.1.
    "data/user/1/apps/com.magicleap.dcapairing/documents/C1", "data/user/1/apps/com.magicleap.invaders/documents/C1/ra1o",
    "persist/lost+found",
];

pub fn under(p: &str, top: &str) -> bool {
    p == top || p.strip_prefix(top).is_some_and(|r| r.starts_with('/'))
}
fn parent(p: &str) -> &str { p.rsplit_once('/').map_or("", |x| x.0) }

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Skip { Keys, Scratch, Kind, Mount, Changed, Open, Gone }

impl Skip {
    pub fn why(self) -> &'static str {
        match self {
            Skip::Keys => "keys and records bound to them: never restored",
            Skip::Scratch => "logs and scratch files",
            Skip::Kind => "sockets and links: Lumin makes these itself",
            Skip::Mount => "mounts inside /data: the backup saw the mount, not the folder under it; Lumin makes these itself",
            Skip::Changed => "changed while the backup was made, so the copy may be half old and half new",
            Skip::Open => "in use on the headset now",
            Skip::Gone => "not on the headset any more, and the restore had changed only their owner or permissions, so there is nothing to put back",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Action {
    /// D new folder, F write file, O write file although it is open, A owner/mode/label only
    pub act: char,
    pub path: String,
    pub meta: Meta,
    /// Content in the backup, and on the headset when the plan was made ("-": none).
    pub want: String,
    pub before: String,
}

#[derive(Default, Debug)]
pub struct Plan {
    pub actions: Vec<Action>,
    pub skipped: BTreeMap<Skip, Vec<String>>,
    pub same: usize,
    /// On the headset but not in the backup. Never deleted.
    pub extra: Vec<String>,
    pub problems: Vec<String>,
}

pub struct Wish<'a> {
    pub only: &'a [String],
    pub replace_open: bool,
    /// It was kept before a restore, to take that back.
    pub before: bool,
}

fn skip(p: &str, set: &Set, w: &Wish) -> Option<Skip> {
    let named = |list: &[&str]| list.iter().any(|t| under(p, t) && !w.only.iter().any(|o| under(o, t)));
    if KEYS.iter().any(|t| under(p, t)) {
        Some(Skip::Keys)
    } else if named(SCRATCH) || (p.starts_with("data/property/.temp.") && !w.only.iter().any(|o| o == p)) {
        Some(Skip::Scratch)
    } else if !matches!(set.tree[p].meta.kind, 'd' | '-') {
        Some(Skip::Kind)
    } else if set.tree[p].meta.label.contains(":overlay:") {
        // /data/user/1/services/cert_store/{tls,signing}_certificates/certs. No file on disk
        // can have this label: SELinux refuses it even to a permissive root (seen in the VM).
        Some(Skip::Mount)
    } else if set.changed.iter().any(|c| c == p) && !w.only.iter().any(|o| o == p) {
        Some(Skip::Changed)
    } else {
        None
    }
}

pub fn make(set: &Set, now: &Tree, open: &BTreeSet<String>, w: &Wish) -> Plan {
    let mut plan = Plan::default();
    let wanted = |p: &str| w.only.is_empty() || w.only.iter().any(|o| under(p, o));
    for o in w.only {
        if !set.tree.keys().any(|p| under(p, o)) {
            plan.problems.push(format!("not in the backup: {o}"));
        }
    }
    // BTreeMap order puts a folder before what is in it ("a" < "a/b")
    for (p, e) in set.tree.iter().filter(|(p, _)| wanted(p)) {
        let on = now.get(p);
        let same_meta = on.is_some_and(|n| n.meta == e.meta);
        // Where a restore changed only owner or rights, the copy from before it holds no contents.
        // Then only those go back, and what was written into the file since stays.
        let attributes_only = w.before && e.meta.kind == '-' && !set.content.contains_key(p);
        let same = same_meta && (attributes_only || on.unwrap().sha1 == e.sha1);
        if let Some(s) = skip(p, set, w) {
            plan.skipped.entry(s).or_default().push(p.clone());
            continue;
        }
        if same {
            plan.same += 1;
            continue;
        }
        if on.is_some_and(|n| n.meta.kind != e.meta.kind) {
            plan.problems.push(format!("a file in the backup but a folder or link on the headset, or the reverse: {p}"));
            continue;
        }
        let mut a = Action { act: 'A', path: p.clone(), meta: e.meta.clone(), want: "-".into(), before: "-".into() };
        if e.meta.kind == 'd' {
            if on.is_none() {
                a.act = 'D';
                // init sets the encryption policy when it makes these; a plain mkdir would not
                if parent(p) == "data" || parent(p).is_empty() {
                    plan.problems.push(format!("{p} is missing: Lumin's init makes it at boot, so restart the headset first"));
                    continue;
                }
            }
        } else if attributes_only {
            if on.is_none() {
                plan.skipped.entry(Skip::Gone).or_default().push(p.clone());
                continue;
            }
        } else {
            let Some(want) = &e.sha1 else {
                plan.problems.push(format!("no hash in the backup: {p}"));
                continue;
            };
            a.want = want.clone();
            a.before = on.and_then(|n| n.sha1.clone()).unwrap_or("-".into());
            if a.before != a.want {
                if on.is_some() && a.before == "-" {
                    plan.problems.push(format!("the headset gave no hash: {p}"));
                    continue;
                }
                a.act = 'F';
                match set.content.get(p) {
                    None => { plan.problems.push(format!("no content in the backup: {p}")); continue }
                    Some(_) if open.contains(p) && !w.replace_open => {
                        plan.skipped.entry(Skip::Open).or_default().push(p.clone());
                        continue;
                    }
                    Some(_) if open.contains(p) => a.act = 'O',
                    _ => {}
                }
            }
        }
        plan.actions.push(a);
    }
    let made: BTreeSet<&str> = plan.actions.iter().filter(|a| a.act == 'D').map(|a| a.path.as_str()).collect();
    for a in plan.actions.iter().filter(|a| "DFO".contains(a.act)) {
        let up = parent(&a.path);
        if !made.contains(up) && !now.get(up).is_some_and(|n| n.meta.kind == 'd') {
            plan.problems.push(format!("the folder for {} is not on the headset; restart the headset first", a.path));
        }
    }
    plan.extra = now.keys().filter(|p| !set.tree.contains_key(*p) && wanted(p)).cloned().collect();
    plan
}

/// One line per action for the script on the headset. Tabs cannot occur in any field.
pub fn manifest(actions: &[Action]) -> String {
    actions.iter().enumerate().map(|(i, a)| {
        let m = &a.meta;
        format!("{}\t{i:06}\t{:o}\t{}\t{}\t{}\t{}\t{}\t{}\n", a.act, m.mode, m.uid, m.gid, m.label, a.want, a.before, a.path)
    }).collect()
}

/// Where the new content of action `i` waits until commit.
pub fn beside(i: usize, a: &Action) -> String { format!("{}/.ml1rs-{i:06}", parent(&a.path)) }

/// "command value<tab>path" for owner, mode and label, equal ones next to each other. The owner
/// comes first: changing it clears the set-user-ID bits.
/// At stage: new folders and prepared files. At commit: what only needs these.
pub fn attributes(actions: &[Action], commit: bool) -> String {
    let commands: [fn(&Meta) -> String; 3] = [|m| format!("chown {}:{}", m.uid, m.gid), |m| format!("chmod {:o}", m.mode), |m| format!("chcon {}", m.label)];
    commands.iter().map(|c| {
        let mut v: Vec<String> = actions.iter().enumerate().filter(|(_, a)| (a.act == 'A') == commit)
            .map(|(i, a)| format!("{}\t{}\n", c(&a.meta), if "FO".contains(a.act) { beside(i, a) } else { a.path.clone() })).collect();
        v.sort();
        v.concat()
    }).collect()
}

impl Plan {
    pub fn count(&self, acts: &str) -> usize {
        self.actions.iter().filter(|a| acts.contains(a.act)).count()
    }
    pub fn bytes(&self, set: &Set) -> u64 {
        self.actions.iter().filter(|a| "FO".contains(a.act)).filter_map(|a| set.content.get(&a.path)).map(|c| c.1).sum()
    }
    pub fn replaced(&self) -> usize {
        self.actions.iter().filter(|a| "FO".contains(a.act) && a.before != "-").count()
    }
}

/// Everything, line by line.
pub fn describe(plan: &Plan, set: &Set) -> String {
    let replaced = plan.replaced();
    let replace_verb = if replaced == 1 { "replaces an existing file" } else { "replace existing files" };
    let mut s = format!(
        "Files to write: {} ({} bytes). Of these, {} {replace_verb}\nNew folders: {}\n\
         {} files or folders will only have their owner, permissions, or label updated\n{} already match the backup\n",
        plan.count("FO"), plan.bytes(set), replaced, plan.count("D"), plan.count("A"), plan.same);
    for (k, v) in &plan.skipped {
        s += &format!("{} left out: {}\n", v.len(), k.why());
    }
    if !set.odd.is_empty() {
        s += &format!("{} left out: names that this program cannot put back\n", set.odd.len());
    }
    s += &format!("{} on the headset but not in the backup: left alone\n", plan.extra.len());
    s += "\nD new folder, F write, O write although in use, A owner, mode or label only:\n";
    for a in &plan.actions {
        s += &format!("  {} {} {}:{} {} {}\n", a.act, super::set::mode_text(a.meta.kind, a.meta.mode), a.meta.uid, a.meta.gid, a.meta.label, a.path);
    }
    for (k, v) in &plan.skipped {
        s += &format!("\nLeft out, {}:\n", k.why());
        v.iter().for_each(|p| s += &format!("  {p}\n"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::set::Entry;

    fn m(kind: char, mode: u32) -> Meta { Meta { kind, mode, uid: 0, gid: 0, label: "u:object_r:x:s0".into() } }
    fn t(items: &[(&str, char, &str)]) -> Tree {
        items.iter().map(|(p, k, h)| (p.to_string(), Entry { meta: m(*k, 0o700), sha1: (*k == '-').then(|| h.to_string()) })).collect()
    }
    fn set(items: &[(&str, char, &str)]) -> Set {
        let tree = t(items);
        let content = tree.iter().filter(|e| e.1.meta.kind == '-').map(|(p, _)| (p.clone(), (0, 1, 0))).collect();
        Set { dir: "x".into(), tree, content, changed: vec!["data/db".into()], odd: vec![] }
    }
    fn acts(p: &Plan) -> String { p.actions.iter().map(|a| format!("{}{} ", a.act, a.path)).collect() }
    const ALL: Wish = Wish { only: &[], replace_open: false, before: false };

    #[test]
    fn compares_and_orders() {
        let s = set(&[("data", 'd', ""), ("data/a", 'd', ""), ("data/a/f", '-', "1"), ("data/a/n", 'd', ""), ("data/a/n/g", '-', "2"), ("data/a/same", '-', "3"), ("data/db", '-', "4")]);
        let mut now = t(&[("data", 'd', ""), ("data/a", 'd', ""), ("data/a/f", '-', "9"), ("data/a/same", '-', "3"), ("data/a/x", '-', "5")]);
        now.get_mut("data").unwrap().meta.mode = 0o755;
        let p = make(&s, &now, &BTreeSet::new(), &ALL);
        assert_eq!(acts(&p), "Adata Fdata/a/f Ddata/a/n Fdata/a/n/g ");
        assert_eq!((p.same, p.extra.len(), p.problems.len()), (2, 1, 0));
        assert_eq!(p.skipped[&Skip::Changed], ["data/db"]);
        assert_eq!(p.actions[1].before, "9");
        let open = BTreeSet::from(["data/a/f".to_string()]);
        assert_eq!(make(&s, &now, &open, &ALL).skipped[&Skip::Open], ["data/a/f"]);
        assert!(acts(&make(&s, &now, &open, &Wish { only: &[], replace_open: true, before: false })).contains("Odata/a/f"));
    }

    #[test]
    fn keys_are_never_written() {
        let s = set(&[("data", 'd', ""), ("data/misc", 'd', ""), ("data/misc/vold", 'd', ""), ("data/misc/vold/k", '-', "1"), ("data/misc/voldx", '-', "1"), ("data/mlog", 'd', ""), ("data/mlog/l", '-', "1")]);
        let now = t(&[("data", 'd', ""), ("data/misc", 'd', "")]);
        for only in [vec![], vec!["data/misc/vold".to_string()], vec!["data/misc/vold/k".to_string()]] {
            let p = make(&s, &now, &BTreeSet::new(), &Wish { only: &only, replace_open: true, before: false });
            assert!(!acts(&p).contains("vold/") && !acts(&p).contains("Ddata/misc/vold "));
        }
        assert_eq!(acts(&make(&s, &now, &BTreeSet::new(), &ALL)), "Fdata/misc/voldx ");
    }

    #[test]
    fn refuses_what_would_go_wrong() {
        let s = set(&[("data", 'd', ""), ("data/user", 'd', ""), ("data/user/f", '-', "1"), ("data/t", '-', "1")]);
        // a top folder made by hand would not be encrypted
        let p = make(&s, &t(&[("data", 'd', "")]), &BTreeSet::new(), &ALL);
        assert_eq!(p.problems.len(), 2);
        // folder where a file should be
        assert_eq!(make(&s, &t(&[("data", 'd', ""), ("data/user", 'd', ""), ("data/t", 'd', "")]), &BTreeSet::new(), &ALL).problems.len(), 1);
        // --only without its folder
        let only = ["data/user/f".to_string()];
        assert_eq!(make(&s, &t(&[("data", 'd', "")]), &BTreeSet::new(), &Wish { only: &only, replace_open: false, before: false }).problems.len(), 1);
        assert_eq!(make(&s, &t(&[]), &BTreeSet::new(), &Wish { only: &["data/zz".to_string()], replace_open: false, before: false }).problems.len(), 1);
    }

    #[test]
    fn a_mount_point_is_left_to_lumin() {
        let mut b = set(&[("data/c", 'd', ""), ("data/c/certs", 'd', ""), ("data/c/user_certs", 'd', "")]);
        b.tree.get_mut("data/c/certs").unwrap().meta.label = "u:object_r:overlay:s0".into();
        let named = ["data/c/certs".to_string()];
        let p = make(&b, &t(&[("data/c", 'd', "")]), &BTreeSet::new(), &ALL);
        assert_eq!((acts(&p).as_str(), &p.skipped[&Skip::Mount][..]), ("Ddata/c/user_certs ", &named[..]));
        let p = make(&b, &t(&[("data/c", 'd', "")]), &BTreeSet::new(), &Wish { only: &named, replace_open: false, before: false });
        assert!(p.actions.is_empty(), "not even when named");
    }

    #[test]
    fn only_does_not_match_a_longer_name() {
        assert!(under("data/a/b", "data/a") && under("data/a", "data/a") && !under("data/ab", "data/a"));
    }
}
