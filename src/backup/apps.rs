//! All added apps as files, one after the other, and a list of those that cannot be saved.
use super::{app::{self, Kept, Trouble, Why}, sha1, size, take, text, Talk, Watch};
use crate::{engine::STOPPED, lumin, mldb, words::Now, Res};
use ml1_mpk::{check, manifest::full_name, tail, zip::Archive};
use sha1::{Digest, Sha1};
use std::{collections::{BTreeMap, BTreeSet}, fs::{self, File}, path::Path};

/// Changes nothing. A: an added app with its size in kB, S: an app of the system. END: the answer is
/// whole.
const LOOK: &str = "for d in /data/app/*;do [ -f \"$d/manifest.xml\" ]&&echo \"A $(du -sk \"$d\"|cut -f1) ${d##*/}\";done;\
for d in /system/ml-app/*;do echo \"S 0 ${d##*/}\";done;echo END";

/// What the headset says about its apps.
#[derive(Debug, Default, PartialEq)]
struct Look {
    /// The added ones, and how large they are.
    added: BTreeMap<String, u64>,
    system: BTreeSet<String>,
}

fn parse(out: &str) -> Res<Look> {
    let mut v = Look::default();
    let mut whole = false;
    for l in out.lines() {
        whole |= l == "END";
        let Some((kind, rest)) = l.split_once(' ') else { continue };
        let Some((n, name)) = rest.split_once(' ') else { continue };
        // Any other name cannot be that of an app.
        let Ok(name) = mldb::app_id(name) else { continue };
        // Without a number `du` had trouble. The copy will show whether that matters.
        let n = n.parse::<u64>().unwrap_or(0) * 1024;
        match kind {
            "A" => drop(v.added.insert(name.into(), n)),
            "S" => drop(v.system.insert(name.into())),
            _ => {}
        }
    }
    if whole { Ok(v) } else { Err("the headset's answer about its apps was cut short. Try again".into()) }
}

/// One sum over the sums of all files of an installed app, whatever their order. Then its own data.
/// Without the signed list of scripts: a copy never has the headset's, `sign` makes a new one.
/// A file that cannot be read is just missing from the sum, and the headset's `xargs` keeps quiet
/// about it. So N says how many there are. L: how many links.
pub(super) fn sum_cmd(app: &str) -> String {
    format!("cd /data/app/{app}&&{{ f() {{ {{ find . -type f||echo BAD; }}|grep -vxF ./{};}};f|tr '\\n' '\\0'|xargs -0 sha1sum|sort|sha1sum;echo \"N $(f|wc -l)\";echo \"L $(find . -type l|wc -l)\"; }};{}", check::LIST, app::own_cmd(app))
}

/// The same sum for a package on this computer, and how many files it is made of.
fn sum_of(f: &File) -> Res<(String, usize)> {
    let e = |e: ml1_mpk::Error| e.to_string();
    let n = f.metadata().map_err(|e| e.to_string())?.len();
    let end = ml1_mpk::zip::Source::part(f, n - n.min(tail::LONGEST as u64), n.min(tail::LONGEST as u64) as usize).map_err(e)?;
    let z = Archive::open(f, n - tail::read(&end).map_err(e)?.map_or(0, |t| t.length as u64)).map_err(e)?;
    let mut lines = vec![];
    for entry in z.entries.iter().filter(|e| !e.is_dir() && e.name != check::LIST) {
        let mut s = Sha1::new();
        z.stream(entry, &mut |d| {
            s.update(d);
            true
        }).map_err(e)?;
        lines.push(format!("{}  ./{}\n", crate::hex::to(&s.finalize()), entry.name));
    }
    lines.sort();
    Ok((sha1(lines.concat().as_bytes()), lines.len()))
}

/// A file in this folder that holds just this app as it is installed, and that a headset takes. So a
/// run that was cut off goes on where it was. Anything unclear: none, and the app is copied.
fn kept(t: &mut Talk, app: &str, to: &Path) -> Res<Option<Kept>> {
    let mut there = vec![];
    for path in fs::read_dir(to).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "mpk")) {
        let Ok(f) = File::open(&path) else { continue };
        if check::peek_manifest(&f).is_ok_and(|m| m.package == app) {
            there.push((path, f));
        }
    }
    if there.is_empty() {
        return Ok(None);
    }
    there.sort_by(|a, b| a.0.cmp(&b.0));
    t.watch.now(super::now("Comparing with the copy on this computer", "The headset reads the app again.", None));
    let r = t.root(&sum_cmd(app))?;
    let want = r.split_whitespace().next().unwrap_or("");
    let count = |c: &str| r.lines().find_map(|l| l.strip_prefix(c)?.trim().parse::<usize>().ok());
    let (Some(files), Some(links)) = (count("N "), count("L ")) else { return Ok(None) };
    for (path, f) in there {
        t.go_on()?;
        if want.len() != 40 || !sum_of(&f).is_ok_and(|(s, n)| s == want && n == files) {
            continue;
        }
        if let Some(c) = check::check(&f, &lumin::known_roots()).ok().filter(|c| c.good()) {
            let bytes = f.metadata().map_err(text(&path))?.len();
            return Ok(Some(Kept { path, title: full_name(&c.manifest.title, &c.manifest.version), new: false, bytes, own: app::sizes(&r).sum(), links, left: false, text: String::new() }));
        }
    }
    Ok(None)
}

/// Says with everything which app it is about.
struct Each<'a> {
    watch: &'a mut dyn Watch,
    head: String,
}

impl Watch for Each<'_> {
    fn now(&mut self, n: Now) {
        // The window knows that title.
        let title = if n.title == super::LOST { n.title } else { format!("{}{}", self.head, n.title) };
        self.watch.now(Now { title, ..n });
    }
    fn say(&mut self, text: String) {
        self.watch.say(text);
    }
    fn agree(&mut self, short: &str, long: &str) -> bool {
        self.watch.agree(short, long)
    }
    fn stopped(&mut self) -> bool {
        self.watch.stopped()
    }
}

/// How it went with one added app.
pub struct One {
    pub app: String,
    /// None: its turn did not come.
    pub end: Option<Result<Kept, Trouble>>,
}

pub struct Run {
    pub apps: Vec<One>,
    /// Came with the headset.
    pub system: Vec<String>,
    /// In the headset's list, but with files in neither place. No headset of ours has such a one, so
    /// what it is, and whether anything is missing then, is not known.
    pub lost: Vec<String>,
    /// A folder of a copy is still on the headset.
    pub left: bool,
    /// Why it ended before the last one.
    pub ended: Option<String>,
}

impl Run {
    /// Every added app has a file now.
    pub fn complete(&self) -> bool {
        self.ended.is_none() && self.apps.iter().all(|a| matches!(a.end, Some(Ok(_))))
    }

    /// The list for the person.
    pub fn text(&self, to: &Path) -> String {
        let good = self.apps.iter().filter(|a| matches!(a.end, Some(Ok(_)))).count();
        let mut out = match &self.ended {
            Some(e) if e == STOPPED => "Stopped. ".into(),
            Some(e) => format!("Ended early: {e}.\n\n"),
            None => String::new(),
        };
        out += &match self.apps.len() {
            0 => "No apps were added to this headset, so there is nothing to save.".into(),
            n => format!("{good} of {n} added apps are saved in:\n{}", to.display()),
        };
        let mut part = |title: &str, lines: Vec<String>| {
            if !lines.is_empty() {
                out += &format!("\n\n{title}\n{}", lines.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n"));
            }
        };
        let saved = |new: bool| self.apps.iter().filter_map(|a| match &a.end {
            Some(Ok(k)) if k.new == new => Some(format!("{} ({})", k.title, size(k.bytes))),
            _ => None,
        }).collect::<Vec<_>>();
        part("Saved now:", saved(true));
        part("Saved before, and still the same:", saved(false));
        let failed = |why: &[Why]| self.apps.iter().filter_map(|a| match &a.end {
            Some(Err(e)) if why.contains(&e.why) => Some(if e.text.contains(&a.app) { e.text.clone() } else { format!("{}: {}", a.app, e.text) }),
            _ => None,
        }).collect::<Vec<_>>();
        part("Too large:", failed(&[Why::TooLarge]));
        part("From another developer, cannot be saved:", failed(&[Why::Foreign]));
        part("No room:", failed(&[Why::NoRoom]));
        part("Did not work:", failed(&[Why::Failed, Why::Preinstalled]));
        part("Not looked at any more:", self.apps.iter().filter(|a| a.end.is_none()).map(|a| a.app.clone()).collect());
        let own = self.apps.iter().filter_map(|a| a.end.as_ref()?.as_ref().ok()).filter(|k| app::own_data(k.own).is_some()).map(|k| format!("{}: {}", k.title, size(k.own))).collect();
        part("Much data of their own on the headset, which is not in these files: what they saved, and perhaps parts that they downloaded after their first start. Without such parts the file alone may not be enough:", own);
        let links = self.apps.iter().filter_map(|a| a.end.as_ref()?.as_ref().ok()).filter(|k| k.links > 0).map(|k| format!("{}: {}", k.title, app::no_links(k.links))).collect();
        part("Saved, but try these first:", links);
        part("Came with the headset, nothing to save:", self.system.clone());
        part("In the headset's list, but found neither among the added apps nor among those of the system:", self.lost.clone());
        if good < self.apps.len() {
            out += "\n\nDo not remove an app that is not saved, unless you have its original .mpk file.";
        }
        if self.left {
            out += "\n\nA folder of a copy is still on the headset. The next copy or backup removes it.";
        }
        if good > 0 {
            out += "\n\nThe files hold the apps, but nothing that was saved in them.";
        }
        out
    }
}

/// Saves every added app into the folder `to`, the small ones first. Changes nothing on the headset.
/// Trouble with one app does not keep the others from being saved.
pub fn save_all(t: &mut Talk, to: &Path) -> Res<Run> {
    t.same()?;
    t.watch.now(super::now("Looking at the apps", "Asking the headset which apps it has and how large they are.", None));
    let listed = lumin::names(&t.steady(|l| l.packages())?);
    let look = parse(&t.root(LOOK)?)?;
    let (system, lost) = listed.into_iter().filter(|a| !look.added.contains_key(a)).partition(|a| look.system.contains(a));
    let mut all: Vec<_> = look.added.into_iter().collect();
    all.sort_by_key(|(_, size)| *size);
    let mut run = Run { apps: vec![], system, lost, left: false, ended: None };
    let n = all.len();
    for (i, (app, _)) in all.into_iter().enumerate() {
        if run.ended.is_none() && t.go_on().is_err() {
            run.ended = Some(STOPPED.into());
        }
        if run.ended.is_some() {
            run.apps.push(One { app, end: None });
            continue;
        }
        let mut each = Each { watch: &mut *t.watch, head: format!("App {} of {n}: ", i + 1) };
        let mut one = Talk { lumin: &mut *t.lumin, watch: &mut each, serial: t.serial.clone(), held: t.held, lost: t.lost, away: t.away };
        let r = match kept(&mut one, &app, to) {
            Ok(Some(k)) => Ok(k),
            _ if one.go_on().is_err() => Err(STOPPED.to_string().into()),
            // Also after trouble: the copy itself will tell.
            _ => {
                let r = app::one(&mut one, &app, to);
                // Each copy removes what an earlier one left. Trouble does not tell how it was.
                run.left = r.as_ref().map_or(true, |k| k.left);
                r
            }
        };
        (t.held, t.lost, t.away) = (one.held, one.lost, one.away);
        let end = match r {
            // Not this app's fault. What is known about the app stays in the list.
            Err(e) if e.why == Why::Failed && t.go_on().is_err() => {
                run.ended = Some(STOPPED.into());
                None
            }
            Err(e) => {
                let gone = if e.end { Some(e.text.clone()) } else if e.why == Why::Failed { t.same().and_then(|_| t.root("id")).err() } else { None };
                if let Some(why) = gone {
                    run.ended = Some(why.trim_end_matches('.').into());
                    None
                } else {
                    Some(Err(e))
                }
            }
            Ok(k) => Some(Ok(k)),
        };
        run.apps.push(One { app, end });
    }
    if run.left {
        run.left = !take::clean(t, run.ended.is_none());
    }
    Ok(run)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_headsets_answer_is_whole_or_an_error() {
        let out = "A 12 com.a.b\nA  com.no.number\nA 5 odd name\nA 7 x;reboot\nS 0 com.magicleap.helio\nS 0 *\nEND\nrc=0\n";
        let v = parse(out).unwrap();
        assert_eq!(v.added, [("com.a.b".into(), 12 * 1024), ("com.no.number".into(), 0)].into());
        assert_eq!(v.system, ["com.magicleap.helio".into()].into());
        assert!(parse("A 12 com.a.b\nrc=0\n").is_err() && parse("").is_err());
        assert!(LOOK.len() < 1000);
    }
}
