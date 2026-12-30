//! Is the running system what Magic Leap signed, apart from our own changes? The kernel compares each
//! block that it reads with the signed table, and an unlocked headset goes on after a wrong one but
//! writes it into its log. So: read everything once, then read the log. Good to know before an undo that
//! forbids changes again, because a headset with one unknown change left would then restart for ever.
//!
//! The blocks that every unlock changes must be among those the kernel names. If they are not, its log
//! did not tell everything, and there is no answer.
//!
//! Not seen, and harmless: a change where the signed system is empty. The kernel hands out zeros there
//! without looking. Not seen either: the correction data behind the system, which only matters for a
//! block that is wrong.
use super::{now, pause, token, Talk, C1};
use crate::{about, table::Table, Res};
use std::{collections::BTreeSet, time::Instant};

const SCRIPT: &str = include_str!("whole.sh");
/// Of the release 0.98.35: how much of the partition the table covers, in sectors, and the SHA-1 of its
/// first two blocks (this toybox has no SHA-256). The same on both headsets whose whole system was read.
const SECTORS: u64 = 2_064_436 * 8;
const FIRST: &str = "507a3e0ea6284bde66223effd7d05601df582b04";
/// MB in one step of the script.
const STEP: u64 = 256;

const CLEAN: &str = "p=;[ -f $u.pid ]&&read b p <$u.pid;[ \"$p\" ]&&[ \"$b\" = \"$(cat /proc/sys/kernel/random/boot_id)\" ]&&kill -9 -$p 2>/dev/null;\
rm -f $u.pid $u.id $u.sh $u.r $u.l $u.n $u.all";

fn start_cmd(id: &str) -> String {
    format!(
        "u={C1}/vt;if [ \"$(cat $u.id 2>/dev/null)\" != {id} ];then\n{CLEAN}\numask 077\ncat >$u.sh <<'END'\n{SCRIPT}END\necho {id} >$u.id\n\
         u=$u setsid sh $u.sh </dev/null >/dev/null 2>&1 &\nfi\necho STARTED"
    )
}

fn poll_cmd() -> String {
    format!(
        "u={C1}/vt;p=;[ -f $u.pid ]&&read b p <$u.pid;if [ -f $u.all ];then echo READY;cat $u.all;\
elif [ \"$p\" ]&&[ \"$b\" = \"$(cat /proc/sys/kernel/random/boot_id)\" ]&&kill -0 $p 2>/dev/null;then echo \"WAIT $(grep -c '^R' $u.r 2>/dev/null)\";else echo GONE;fi"
    )
}

#[derive(Debug, PartialEq)]
pub struct Answer {
    /// Changed blocks that belong to a change this program knows, and can take back.
    pub ours: BTreeSet<u32>,
    /// All others, as the kernel names them.
    pub others: Vec<String>,
    /// The kernel stopped naming them before the end.
    pub more: bool,
}

impl Answer {
    pub fn text(&self) -> String {
        let ours = format!("{}{} changed blocks belong to the unlock", if self.more { "At least " } else { "" }, self.ours.len());
        if self.others.is_empty() {
            return format!("Nothing else was changed: {ours}, and all the rest is as Magic Leap signed it. An undo may forbid changes again (phydre undo --as-shipped).");
        }
        let some: Vec<_> = self.others.iter().take(12).cloned().collect();
        let more = if self.others.len() > some.len() { " and more" } else if self.more { " and perhaps more" } else { "" };
        format!("Something else was changed, too: {}{more}. {ours}.\nPhydre cannot take those back. Undo the unlock only the usual way (phydre undo), never with --as-shipped, or the headset restarts endlessly.", some.join(", "))
    }
}

const AGAIN: &str = "Restart the headset and try again";

/// The number that a kernel line starts with: seconds since the start.
fn seconds(line: &str) -> Option<f64> {
    line.trim_start_matches(|c| c != '[').strip_prefix('[')?.split_once(']')?.0.trim().parse().ok()
}

fn judge(out: &str, table: &Table) -> Res<Answer> {
    // Without all of these nothing is certain, except a change that was named already.
    let mut doubts = vec![];
    let (mut start, mut parts, mut first) = (None, vec![], "");
    let (mut data, mut others) = (BTreeSet::new(), vec![]);
    for l in out.lines() {
        let w: Vec<&str> = l.split_whitespace().collect();
        match w[..] {
            ["S", z, t] => start = z.parse::<u64>().ok().zip(t.parse::<f64>().ok()),
            ["R", i, n] => parts.push((i.parse::<u64>().ok(), n.parse::<u64>().ok())),
            ["F", s] => first = s,
            ["BAD", ..] => return Err("the headset's system does not lie where it should".into()),
            _ if l.contains("reached maximum errors") => doubts.push("the headset's log is full of changed blocks and names no more".into()),
            _ if l.contains("callbacks suppressed") => {
                if seconds(l).is_none_or(|s| start.is_none_or(|(_, t)| s >= t)) {
                    doubts.push("too many changed blocks at once".into());
                }
            }
            [.., kind, "block", n, "is", "corrupted"] => match (kind, n.parse::<u32>()) {
                ("data", Ok(n)) => drop(data.insert(n)),
                _ => others.push(format!("{kind} block {n}")),
            },
            _ => {}
        }
    }
    match start {
        Some((SECTORS, _)) => {}
        Some(_) => return Err("the system has another size than in 0.98.35".into()),
        None => doubts.push("its beginning is missing".into()),
    }
    let all = SECTORS * 512;
    let want: Vec<_> = (0..all.div_ceil(STEP << 20)).map(|i| (Some(i * STEP), Some((STEP << 20).min(all - i * (STEP << 20))))).collect();
    if parts != want {
        doubts.push("not every part of the system could be read".into());
    }
    let known: BTreeSet<u32> = table.0.iter().map(|p| p.block).collect();
    if let Some(p) = table.0.iter().find(|p| p.group == "base" && !data.contains(&p.block)) {
        doubts.push(format!("the headset did not name block {}, which the unlock changes", p.block));
    }
    others.extend(data.difference(&known).map(|n| format!("block {n}")));
    if first.len() != 40 {
        doubts.push("the beginning of the storage could not be read".into());
    } else if first != FIRST && !data.iter().any(|n| *n < 2) {
        others.push("the first two blocks".into());
    }
    others.sort();
    others.dedup();
    match doubts.first() {
        Some(why) if others.is_empty() => Err(format!("this check has no certain answer: {why}. {AGAIN}")),
        _ => Ok(Answer { ours: data.intersection(&known).copied().collect(), others, more: !doubts.is_empty() }),
    }
}

/// Two to five minutes. Writes nothing but its own small files, and removes them.
pub fn look(t: &mut Talk, table: &Table) -> Res<Answer> {
    let release = t.lumin.release()?;
    if !about::fits(&release) {
        return Err(format!("this check knows only Lumin OS 0.98.35{}", about::other_edition(&release)));
    }
    let r = read(t).and_then(|out| judge(&out, table));
    let _ = t.clean_up(&format!("u={C1}/vt;{CLEAN}"), r.is_ok());
    r
}

fn read(t: &mut Talk) -> Res<String> {
    if !t.root(&start_cmd(&token()))?.contains("STARTED") {
        return Err("the headset did not start the check".into());
    }
    let (start, steps, mut gone) = (Instant::now(), (SECTORS * 512).div_ceil(STEP << 20), 0);
    let mut done = 0;
    loop {
        t.go_on()?;
        let r = t.root(&poll_cmd())?;
        let (word, rest) = r.split_once(['\n', ' ']).unwrap_or((r.trim(), ""));
        match word {
            "READY" => return Ok(rest.into()),
            // It can finish between the two questions of one look.
            "GONE" if gone > 0 => return Err("the headset broke off the check. Did it restart? Try again".into()),
            "GONE" => gone += 1,
            "WAIT" => gone = 0,
            _ => return Err(format!("unexpected answer: {}", r.trim())),
        }
        // No number: it was just beginning or ending.
        done = rest.split_whitespace().next().and_then(|n| n.parse::<u64>().ok()).unwrap_or(done).min(steps);
        t.watch.now(now("Checking the whole system", format!("{done} of {steps} parts read. Keep the headset awake and connected."), Some(done as f32 / steps as f32)));
        if start.elapsed().as_secs() > 3600 {
            return Err("the headset did not finish the check".into());
        }
        pause(5000);
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// What a headset says whose log names these blocks.
    pub fn answer(lines: &[&str]) -> String {
        let all = SECTORS * 512;
        let mut s = format!("S {SECTORS} 41.62\n");
        for i in 0..all.div_ceil(STEP << 20) {
            s += &format!("R {} {}\n", i * STEP, (STEP << 20).min(all - i * (STEP << 20)));
        }
        s += &format!("F {FIRST}\n");
        for l in lines {
            s += &format!("[   43.261403] {l}\n");
        }
        s
    }
    fn block(n: u32) -> String {
        format!("device-mapper: verity: 259:14: data block {n} is corrupted")
    }

    #[test]
    fn only_our_changes_only_others_and_no_answer() {
        let t = Table::load();
        let ours: Vec<String> = t.0.iter().filter(|p| p.group != "old").map(|p| block(p.block)).collect();
        let with = |more: &[&str]| answer(&ours.iter().map(String::as_str).chain(more.iter().copied()).collect::<Vec<_>>());
        let good = judge(&with(&[]), &t).unwrap();
        assert!(good.others.is_empty() && good.ours.len() >= 11 && good.text().starts_with("Nothing else was changed"), "{good:?}");
        // Another tool's.
        let bad = judge(&with(&[&block(777), &block(777), "device-mapper: verity: 259:14: metadata block 2070000 is corrupted"]), &t).unwrap();
        assert_eq!(bad.others, ["block 777", "metadata block 2070000"]);
        assert!(bad.text().contains("never with --as-shipped"));
        let first = judge(&with(&[]).replace(FIRST, &"0".repeat(40)), &t).unwrap();
        assert_eq!(first.others, ["the first two blocks"]);
        // One bad block of the tree is named for each block below it, until the log is full.
        let tree = judge(&with(&["device-mapper: verity: 259:14: metadata block 2070000 is corrupted", "device-mapper: verity: 259:14: reached maximum errors"]), &t).unwrap();
        assert!(tree.text().contains("too: metadata block 2070000 and perhaps more."), "{}", tree.text());
        // No answer rather than a wrong one.
        let no = |s: String| judge(&s, &t).unwrap_err();
        assert!(no(answer(&[])).contains("did not name block"));
        assert!(no(with(&["device-mapper: verity: 259:14: reached maximum errors"])).contains("full"));
        assert!(no(with(&["verity_handle_err: 5 callbacks suppressed"])).contains("too many"));
        assert!(no(with(&[]).replace("R 512 268435456", "R 512 1048576")).contains("not every part"));
        assert!(no(with(&[]).replace("R 7936 ", "x ")).contains("not every part"));
        assert!(no(with(&[]).replace(&format!("S {SECTORS}"), "S 8")).contains("another size"));
        assert!(no(with(&[]).replace(FIRST, "")).contains("could not be read"));
        assert!(no(String::new()).contains("beginning"));
        // Before we began it does not matter: everything was read again.
        assert!(judge(&(with(&[]) + "[   12.000000] verity_handle_err: 5 callbacks suppressed\n"), &t).unwrap().others.is_empty());
    }

    /// The headset's shell is not here, but this part is plain enough for any: the progress file is
    /// missing for a moment at the beginning and at the end, while the script still runs.
    #[cfg(target_os = "linux")]
    #[test]
    fn asked_at_the_very_end() {
        let dir = std::env::temp_dir().join(format!("phydre-vt-{}", token()));
        std::fs::create_dir(&dir).unwrap();
        let ask = || {
            let c = poll_cmd().replace(C1, dir.to_str().unwrap());
            let o = std::process::Command::new("sh").arg("-c").arg(format!("exec 2>&1;{c}")).output().unwrap();
            String::from_utf8(o.stdout).unwrap()
        };
        assert_eq!(ask().trim(), "GONE");
        let boot = std::fs::read_to_string("/proc/sys/kernel/random/boot_id").unwrap();
        std::fs::write(dir.join("vt.pid"), format!("{} {}\n", boot.trim(), std::process::id())).unwrap();
        assert_eq!(ask().trim(), "WAIT");
        std::fs::write(dir.join("vt.r"), "S 1 2\nR 0 5\nR 256 5\n").unwrap();
        assert_eq!(ask().trim(), "WAIT 2");
        std::fs::rename(dir.join("vt.r"), dir.join("vt.all")).unwrap();
        assert!(ask().starts_with("READY\nS 1 2\n"));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_command_is_short_enough() {
        assert!(start_cmd(&token()).len() < 4000);
    }
}
