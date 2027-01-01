//! The same way with the headset's own kernel, shell and tools, in a virtual machine that is not
//! part of this program: ML1_VM=<its folder> ML1_VM_RUN=<script that runs a command in it>. Its
//! disks stand where the headset has them. Skipped without these. Each test wants a fresh machine.
use super::{
    images::Extra,
    restore::{restore, What},
    take::take,
    tests::{Eyes, SERIAL},
    *,
};
use std::process::Command;

struct Vm {
    dir: PathBuf,
    run: PathBuf,
}

impl Vm {
    fn say(&self, c: &str) -> Res<String> {
        let o = Command::new(&self.run).arg("run").arg(&self.dir).arg(c).arg("170").output().map_err(|e| e.to_string())?;
        if o.status.success() { Ok(String::from_utf8_lossy(&o.stdout).into_owned()) } else { Err(format!("VM: {}", String::from_utf8_lossy(&o.stdout))) }
    }
    fn sh(&self, c: &str) -> String {
        self.say(c).unwrap()
    }
}

impl Lumin for Vm {
    fn root(&mut self, c: &str, _: u64) -> Res<String> {
        // Its line reader is short. The headset gets a file, too.
        fs::write(self.dir.join("cmd.sh"), format!("{c}\n")).unwrap();
        self.say("!get cmd.sh /img/cmd.sh")?;
        self.say("sh /img/cmd.sh")
    }
    fn serial(&mut self) -> Res<String> {
        Ok(SERIAL.into())
    }
    fn release(&mut self) -> Res<String> {
        Ok("ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys".into())
    }
    fn pull(&mut self, name: &str) -> Res<Vec<u8>> {
        let r = self.say(&format!("!put {C1}/{name} xfer"))?;
        if r.trim() == "extra -00" { fs::read(self.dir.join("xfer")).map_err(|e| e.to_string()) } else { Err(r) }
    }
    fn push(&mut self, d: &[u8], name: &str) -> Res<()> {
        fs::write(self.dir.join("xfer"), d).map_err(|e| e.to_string())?;
        let r = self.say(&format!("!get xfer {DROP}/{name}"))?;
        // As the headset's bridge leaves them.
        self.say(&format!("chmod 444 {DROP}/{name}"))?;
        if r.trim() == "extra -00" { Ok(()) } else { Err(r) }
    }
    fn pair(&mut self) -> Res<()> {
        unreachable!()
    }
    fn offer(&mut self) -> Res<()> {
        self.pair()
    }
    fn packages(&mut self) -> Res<String> {
        Ok(format!("{}  Debug false\n", crate::lumin::FIRST))
    }
    fn battery(&mut self) -> Res<String> {
        unreachable!()
    }
    fn log(&mut self) -> Res<String> {
        unreachable!()
    }
    fn running(&mut self) -> Res<String> {
        unreachable!()
    }
    fn launch(&mut self, _: &str) -> Res<String> {
        unreachable!()
    }
    fn stop(&mut self, _: &str) -> Res<String> {
        unreachable!()
    }
    fn uninstall(&mut self, _: &str) -> Res<String> {
        unreachable!()
    }
    fn install(&mut self, _: &[u8], _: bool, _: &mut dyn FnMut(u64)) -> Res<String> {
        unreachable!()
    }
    fn had_root(&mut self) -> bool {
        unreachable!()
    }
    fn restart(&mut self) -> Res<()> {
        unreachable!()
    }
}

const LIST: &str = "cd /;find data persist -type f|grep -v -e ^data/local/tmp -e ^data/.out|sort|tr '\\n' '\\0'|xargs -0 sha1sum;find data persist|grep -v -e ^data/local/tmp -e ^data/.out|sort|tr '\\n' '\\0'|xargs -0 ls -dlnZ|while read -r a b c d e f g h i;do case $a in d*) f=-;; esac;echo $a $c $d $e $f $i;done";

struct Bench {
    vm: Vm,
    eyes: Eyes,
    before: String,
}

impl Bench {
    fn new() -> Option<Bench> {
        let (Some(dir), Some(run)) = (std::env::var_os("ML1_VM"), std::env::var_os("ML1_VM_RUN")) else {
            if std::env::var_os("ML1_REQUIRE").is_some() {
                panic!("ML1_REQUIRE is set, but ML1_VM and ML1_VM_RUN are not both set");
            }
            eprintln!("skipped: ML1_VM is not set");
            return None;
        };
        let vm = Vm { dir: dir.into(), run: run.into() };
        let before = vm.sh(LIST);
        Some(Bench { vm, eyes: Eyes::default(), before })
    }
    fn about() -> About {
        About { serial: SERIAL.into(), name: "VM".into(), ..Default::default() }
    }
    fn take(&mut self, extra: Extra) -> Saved {
        let root = self.vm.dir.join("saved");
        let (b, text) = take(&mut Talk::new(&mut self.vm, &mut self.eyes, SERIAL.into()), &root, &Self::about(), extra).unwrap();
        eprintln!("{text}\n");
        b
    }
    fn restore(&mut self, b: &Saved, in_use: bool) -> String {
        let (home, root) = (self.vm.dir.join("home"), self.vm.dir.join("saved"));
        let mut t = Talk::new(&mut self.vm, &mut self.eyes, SERIAL.into());
        let text = restore(&mut t, b, What { calibration: false, in_use }, &Self::about(), &home, &root).unwrap();
        eprintln!("{text}\n");
        text
    }
    /// Different contents, rights and labels, files gone and folders gone, and one in use.
    fn spoil(&mut self) {
        self.vm.sh("cd /data/box; echo changed >>'a b/{1}+'; rm deep/er/x; rmdir deep/er; chmod 600 deep; chcon u:object_r:app_data_file:s0 plain; echo new >extra; echo newer >/data/misc/vold/k");
        self.vm.sh("echo 9 >/persist/wearable_cal/left; chown 5:6 /persist/wearable_cal");
        self.vm.sh("echo busy >>/data/box/used; toybox sleep 1000 </data/box/used >/dev/null 2>&1 & echo $! >/data/local/tmp/held");
    }
    fn differences(&self) -> Vec<String> {
        let lines = |t: &str| t.lines().map(String::from).collect::<std::collections::BTreeSet<_>>();
        lines(&self.vm.sh(LIST)).difference(&lines(&self.before)).cloned().collect()
    }
}

/// The patch ROOT-4 in readable form: what waits for commands on the headset, ours, word for word.
const LOOP: &str = r##"ra1()(cd /data/local/tmp;read l<ra1c&&[ "$l" = \#ra1b ]||exit;mv ra1c ra1r||exit;(sh ra1r;echo rc=$?)>ra1o 2>&1;chmod 644 ra1o;for d in $(find /data -name rS);do cp ra1o ${d%rS};done)
(while :;do sleep 10;ra1;done)&"##;
const APPS: &str = "/data/user/1/apps";

/// The whole way of a root command, from the file that we upload to the answer that we may read, on
/// a headset where nothing was prepared for it, and on one that an older version has unlocked.
#[test]
fn vm_root_answers() {
    let Some(mut b) = Bench::new() else { return };
    let vm = &mut b.vm;
    let old = format!("{APPS}/com.magicleap.invaders/documents/C1");
    let see = |vm: &Vm, f: &str| vm.sh(&format!("stat -c '%u:%g %a' {f} 2>&1;ls -Zd {f} 2>&1|cut -d' ' -f1"));
    let ask = |vm: &mut Vm, id: &str, c: &str, ms: u64| {
        vm.push(crate::mldb::root_file(id, c).as_bytes(), "ra1c").unwrap();
        std::thread::sleep(Duration::from_millis(ms));
        vm.sh(&format!("cat {C1}/ra1o 2>&1"))
    };
    vm.sh(&format!("rm -rf {C1}/* {APPS}/com.magicleap.invaders"));
    fs::write(vm.dir.join("loop.sh"), LOOP).unwrap();
    vm.say("!get loop.sh /img/loop.sh").unwrap();
    // Locked, as before the first sign-on: the folder is not there, and nothing may be made.
    vm.sh(&format!("mv {APPS} {APPS}.away; setsid sh /img/loop.sh </dev/null >/dev/null 2>&1; ls {C1} 2>&1"));
    let t = ask(vm, "ra1-0", "echo ran >/data/local/tmp/ran", 13_000);
    assert!(t.contains("No such file"), "{t}");
    assert!(vm.sh(&format!("cat /data/local/tmp/ran; ls -d {APPS} 2>&1")).contains("No such file"));
    vm.sh(&format!("mv {APPS}.away {APPS}"));
    // The very first command: its own answer arrives, readable for the app and nobody has started it.
    let t = ask(vm, "ra1-1", "id; pwd; echo $l$d$i; (exit 3)", 15_000);
    assert!(t.starts_with("ra1-1\nuid=0(root)") && t.contains("\n/data/local/tmp\n\nrc=3"), "{t}");
    let owner = "10001:10001";
    let label = "u:object_r:app_data_file:s0:c513,c768";
    assert!(see(vm, &format!("{C1}/ra1o")).starts_with(&format!("{owner} 644\n{label}")), "{}", see(vm, &format!("{C1}/ra1o")));
    assert!(see(vm, &format!("{C1}/rS")).starts_with(&format!("{owner} 600\n{label}")), "{}", see(vm, &format!("{C1}/rS")));
    assert!(!vm.sh(&format!("ls {C1}")).contains("rS.new"));
    // Again, with the mark there: it stays the same file.
    let node = vm.sh(&format!("stat -c %i {C1}/rS"));
    let t = ask(vm, "ra1-2", "echo two", 15_000);
    assert!(t.starts_with("ra1-2\ntwo\nrc=0"), "{t}");
    assert_eq!(vm.sh(&format!("stat -c %i {C1}/rS")), node);
    // Unlocked by an older version: only the game's folder has the mark.
    vm.sh(&format!("rm {C1}/*; mkdir -p {old}; echo rS >{old}/rS; chown 10002:10002 {old} {old}/rS; chcon {label} {old} {old}/rS"));
    let t = ask(vm, "ra1-3", "echo three", 15_000);
    assert!(t.starts_with("ra1-3\nthree\nrc=0"), "{t}");
    assert!(see(vm, &format!("{C1}/ra1o")).starts_with(&format!("{owner} 644\n{label}")));
}

#[test]
fn vm_every_partition() {
    let Some(mut b) = Bench::new() else { return };
    // This machine has only stand-ins for a few, and the backup must not be called complete.
    let small = b.take(Extra::Startup);
    assert!(small.images == "startup-part" && !small.images_dir().join("APP.img").exists());
    for (n, at) in [("gpt-first", "count=6"), ("gpt-last", "skip=15 count=5")] {
        let img = fs::read(small.images_dir().join(format!("{n}.img"))).unwrap();
        assert!(b.vm.sh(&format!("dd if=/dev/block/sda bs=4096 {at} 2>/dev/null|sha1sum")).starts_with(&sha1(&img)), "{n}");
    }
    let saved = b.take(Extra::All);
    assert_eq!(b.vm.sh(LIST), b.before, "nothing of ours stays, nothing else changed");
    assert_eq!(&saved.images[..], "part");
    for (n, dev) in [("eks", "/dev/block/sda11"), ("APP", "/dev/block/sda30")] {
        let img = fs::read(saved.images_dir().join(format!("{n}.img"))).unwrap();
        assert!(b.vm.sh(&format!("sha1sum {dev}")).starts_with(&sha1(&img)), "{n}");
    }
    assert!(b.vm.sh(&format!("ls {C1}")).lines().all(|l| l == "rS" || l.starts_with("rc=") || l.is_empty()));
}

#[test]
fn vm_restore_around_a_file_in_use() {
    let Some(mut b) = Bench::new() else { return };
    let saved = b.take(Extra::Nothing);
    b.spoil();
    let text = b.restore(&saved, false);
    // The machine's own first program keeps the output of each command in /data/.out, open while
    // the command runs. When the backup saw it unchanged, it counts as a file in use, too.
    let (_, plan) = &b.eyes.asked[0];
    let open: Vec<_> = plan.split("Left out, in use on the headset now:\n").nth(1).unwrap().lines().map_while(|l| l.strip_prefix("  ")).collect();
    eprintln!("in use: {open:?}");
    assert_eq!(open.iter().filter(|p| **p != "data/.out").collect::<Vec<_>>(), [&"data/box/used"], "{plan}");
    assert!(text.contains("1 file is in use and skipped"), "{text}");
    // The key, the file in use and the new one stay as they are: a sum and a line for each.
    let left = b.differences();
    assert!(left.iter().all(|l| ["data/box/used", "data/misc/vold/k", "data/box/extra"].iter().any(|n| l.ends_with(n))), "{left:?}");
    assert!(left.len() >= 4, "{left:?}");
}

#[test]
fn vm_restore_everything() {
    let Some(mut b) = Bench::new() else { return };
    let saved = b.take(Extra::Nothing);
    b.spoil();
    b.restore(&saved, true);
    let left = b.differences();
    assert!(left.iter().all(|l| ["data/misc/vold/k", "data/box/extra"].iter().any(|n| l.ends_with(n))), "{left:?}");
}

#[test]
fn vm_nothing_to_restore() {
    let Some(mut b) = Bench::new() else { return };
    let saved = b.take(Extra::Nothing);
    let text = b.restore(&saved, true);
    assert!(text.starts_with("Nothing to restore"), "{text}");
    assert_eq!(b.vm.sh(LIST), b.before);
}

/// A saved system behind the kernel's own block check. The rehearsal script puts it there, changed in
/// different ways, and reads what this prints.
#[test]
fn vm_the_whole_system() {
    let (Some(dir), Some(run)) = (std::env::var_os("ML1_VM"), std::env::var_os("ML1_VM_RUN")) else {
        if std::env::var_os("ML1_REQUIRE").is_some() {
            panic!("ML1_REQUIRE is set, but ML1_VM and ML1_VM_RUN are not both set");
        }
        return eprintln!("skipped: ML1_VM is not set");
    };
    let mut vm = Vm { dir: dir.into(), run: run.into() };
    if !vm.sh("cat /proc/mounts").contains(" /system ") {
        if std::env::var_os("ML1_REQUIRE").is_some() {
            panic!("ML1_REQUIRE is set, but /system is not mounted in the VM");
        }
        return eprintln!("skipped: no system there");
    }
    let before = vm.sh(&format!("ls {C1}"));
    let r = super::whole::look(&mut Talk::new(&mut vm, &mut Eyes::default(), SERIAL.into()), &crate::table::Table::load());
    eprintln!("RESULT {}", match r { Ok(a) => a.text(), Err(e) => format!("no answer: {e}") });
    assert_eq!(vm.sh(&format!("ls {C1}")), before, "nothing of ours stays");
}

/// Two apps lie there; one comes back as the file that it was installed from, and nothing changes.
#[test]
fn vm_an_app() {
    let Some(mut b) = Bench::new() else { return };
    crate::tests::own_home();
    let made = crate::lumin::prepare(crate::lumin::first_app().unwrap()).unwrap().data;
    let tail = ml1_mpk::tail::read(&made[made.len() - ml1_mpk::tail::LONGEST.min(made.len())..]).unwrap().unwrap().length;
    let z = ml1_mpk::zip::Archive::open(&made, (made.len() - tail) as u64).unwrap();
    let (app, home) = (crate::lumin::FIRST, format!("/data/app/{}", crate::lumin::FIRST));
    b.vm.sh(&format!("mkdir -p {home}/bin '{home}/a b' /data/app/com.other.app;echo no >/data/app/com.other.app/manifest.xml;ln -s /data/box/plain '{home}/a b/link'"));
    for (i, e) in z.entries.iter().enumerate() {
        b.vm.push(&z.read(e, 1 << 20).unwrap(), &format!("n{i}")).unwrap();
        b.vm.sh(&format!("cp {DROP}/n{i} '{home}/{}';rm -f {DROP}/n{i}", e.name));
    }
    b.vm.sh(&format!("mkdir -p '/data/app/odd name' /data/user/1/apps/{app}/documents;dd if=/dev/zero of=/data/user/1/apps/{app}/documents/level bs=1000000 count=22 2>/dev/null"));
    b.before = b.vm.sh(LIST);
    let to = b.vm.dir.join("saved").join("Apps");
    // As if another computer had signed it. A copy gets a list of its own.
    b.vm.sh(&format!("echo other >{home}/digest.sha512.signed"));
    b.before = b.vm.sh(LIST);
    // `tr` splits this name in two, so no such file is there: the headset's tools have to tell.
    let sum = |b: &Bench| b.vm.sh(&super::apps::sum_cmd("com.odd.sum"));
    b.vm.sh("mkdir -p /data/app/com.odd.sum;cd /data/app/com.odd.sum;echo 1 >a");
    let same = sha1(format!("{}  ./a\n", sha1(b"1\n")).as_bytes());
    assert!(sum(&b).starts_with(&format!("{same}  -\nN 1\nL 0\n")), "{}", sum(&b));
    b.vm.sh("cd /data/app/com.odd.sum;echo 2 >\"$(echo 'x#y'|tr '#' '\\n')\"");
    let odd = sum(&b);
    assert!(odd.contains(&same) && odd.contains("\nN 3\n"), "the sum alone does not tell: {odd}");
    b.vm.sh("rm -rf /data/app/com.odd.sum");
    // All of them, twice: the second time nothing is copied again.
    for new in [true, false] {
        b.eyes.titles.clear();
        let run = super::apps::save_all(&mut Talk::new(&mut b.vm, &mut b.eyes, SERIAL.into()), &to).unwrap();
        let text = run.text(&to);
        eprintln!("{text}\n{:?}\n", run.system);
        let how: Vec<_> = run.apps.iter().map(|a| (a.app.as_str(), a.end.as_ref().unwrap().as_ref().map(|k| (k.new, k.own > 21_000_000)).map_err(|e| e.why))).collect();
        assert!(how.contains(&(app, Ok((new, true)))) && how.contains(&("com.other.app", Err(app::Why::Failed))) && how.len() == 2, "{how:?}");
        assert!(!run.left && text.contains(": 1 links in the app's folder"), "{text}");
        assert!(text.contains("the file alone may not be enough") && run.system.is_empty() && !run.complete());
        assert_eq!(b.eyes.titles.iter().any(|t| t == "App 2 of 2: Copying the app"), new, "{:?}", b.eyes.titles);
    }
    fs::remove_dir_all(&to).unwrap();
    for new in [true, false] {
        let (path, text) = app::save(&mut Talk::new(&mut b.vm, &mut b.eyes, SERIAL.into()), app, &to).unwrap();
        eprintln!("{text}\n");
        assert!(text.contains("of data of its own"));
        assert_eq!((text.contains(" saved ("), text.contains("still on the headset"), text.contains("\n1 links ")), (new, false, true));
        assert!(fs::read(path).unwrap() == made, "the very same file");
    }
    assert!(app::save(&mut Talk::new(&mut b.vm, &mut b.eyes, SERIAL.into()), "com.not.there", &to).unwrap_err().contains("not among the apps"));
    assert_eq!(b.differences(), Vec::<String>::new());
    assert_eq!(b.vm.sh(&format!("ls -A {C1}|tr '\\n' ' '")).split("rc=").next().unwrap().trim(), "rS");
}
