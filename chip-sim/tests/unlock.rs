//! The complete unlock: the real engine, the real program, the imitation chip.
//! With ML1_EVIDENCE=<folder> also on the images of a real headset.
use chip_sim::{partition_table, Chip, Fault, Letter, Page, Scsi, BLOCK, PARTITIONS};
use phydre_unlock::{
    capture::{Slot, NOTES},
    engine::{Engine, Goal, Step, Ui},
    job,
    plan::Plan,
    sha, sha_raw,
    table::{self, Table},
    usb::{Headset, Mode, Outcome, Progress, Seen},
    Res,
};
use std::{collections::BTreeMap, os::unix::fs::FileExt, path::PathBuf};

struct Simulated {
    chip: Chip,
    sessions: usize,
    most_transfers: usize,
    /// The program waits for a second job, or restarted the chip into recovery mode.
    waits: bool,
    /// The file of the first job, and how much it said and did. Its job only read, so the imitation
    /// runs it once more together with the second one.
    first: Option<(Vec<u8>, usize, usize)>,
    buttons: usize,
    /// How often the way in was taken.
    ways: usize,
    /// Total SCSI write commands issued across all sessions.
    writes: usize,
    /// Trouble with the storage in the n-th session.
    trouble: Option<(usize, usize, Fault)>,
}
impl Headset for Simulated {
    fn seen(&mut self) -> Res<Vec<Seen>> {
        let mode = if self.waits { Mode::Recovery } else { Mode::Fastboot };
        Ok(vec![Seen { mode, name: String::new(), serial: "G0000M000000".into(), trouble: None }])
    }
    fn session(&mut self, program: &[u8], again: bool, _: &mut dyn FnMut(Progress)) -> Res<Outcome> {
        assert_eq!(again, self.waits);
        self.buttons += !again as usize;
        self.chip.faults.clear();
        let first = self.first.take().filter(|_| again);
        let (said, did) = first.as_ref().map_or((0, 0), |f| (f.1, f.2));
        if let Some((_, at, f)) = self.trouble.filter(|t| t.0 == self.sessions) {
            self.chip.faults.insert(did + at, f);
        }
        self.sessions += 1;
        self.ways += first.is_none() as usize;
        let r = match &first {
            Some(f) => {
                self.chip.letters.push_back(Letter::Whole(job::letter(program)));
                self.chip.run(&f.0)
            }
            None => self.chip.run(program),
        };
        self.waits = r.restarted == Some(true);
        if first.is_none() && !r.waited.is_empty() {
            self.first = Some((program.to_vec(), r.bytes().len(), r.scsi.len()));
        }
        assert!((r.finished || r.restarted.is_some()) && r.errors.is_empty(), "{:?}", r.errors);
        assert!(r.usb.last().is_some_and(|l| phydre_unlock::usb::complete(l)));
        self.writes += r.scsi.iter().filter(|s| matches!(s, Scsi::Write(_))).count();
        self.most_transfers = self.most_transfers.max(r.usb.len());
        Ok(Outcome::Ran(r.bytes()[said..].to_vec()))
    }
    fn back(&mut self) -> Res<bool> {
        Ok(self.waits)
    }
    fn leave_lumin(&mut self) {
        unreachable!("no Lumin runs here")
    }
}

struct Yes;
impl Ui for Yes {
    fn step(&mut self, s: Step) {
        if let Step::Note(t) = s {
            eprintln!("{t}");
        }
    }
    fn agree(&mut self, _: &Plan) -> bool {
        true
    }
    fn stopped(&mut self) -> bool {
        false
    }
    fn pause(&mut self) {}
}

fn noise(seed: u32) -> Page {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    std::array::from_fn(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    })
}

fn notes(disk: &BTreeMap<u32, Page>, slot: Slot, mode: u32) -> Page {
    let mut v = 0x0156_4C54u32.to_le_bytes().to_vec();
    let state = |m: u32| [0x83C0_AE9Du32, 1, m].iter().flat_map(|w| w.to_le_bytes()).collect::<Vec<u8>>();
    let mut sig = sha_raw(&disk[&(slot.first() + table::IDENTITY)][8..264]).to_vec();
    if sig[0].is_ascii_whitespace() {
        sig[0] = b'x';
    }
    for (tag, val) in [("verity_lastsig_system", sig), ("verity_state_system", state(mode)), ("verity_state_vendor", state(2))] {
        v.extend(format!("{tag} {}\n", val.len()).bytes());
        v.extend(val);
    }
    v.resize(BLOCK, 0);
    v.try_into().unwrap()
}

/// Deterministic synthetic disk and table that keeps every block number, unit offset,
/// 16-byte unit content, and parity offset identical to production `data/patches-0.98.35.txt`,
/// differing only in `old_sha` and `new_sha` over generated filler bytes.
fn synthetic(active: Slot) -> (Table, BTreeMap<u32, Page>) {
    let mut t = Table::load();
    let mut disk = partition_table(&PARTITIONS);
    for slot in [Slot::A, Slot::B] {
        for b in t.read_list() {
            disk.insert(slot.first() + b, noise(b));
        }
        let mut id = noise(if slot == Slot::A { 1 } else { 2 });
        id[..4].copy_from_slice(&[1, 0xB0, 1, 0xB0]);
        let text = "1 /dev/a /dev/a 4096 4096 2064436 2064436 sha256 00 aee087a5be3b982978c923f566a94613496b417f2af592639bc80d141e34dfe7";
        id[264..268].copy_from_slice(&(text.len() as u32).to_le_bytes());
        id[268..268 + text.len()].copy_from_slice(text.as_bytes());
        disk.insert(slot.first() + table::IDENTITY, id);

        let mut prop = [b'\n'; BLOCK];
        let text = b"ro.product.model=Magic Leap One Creator Edition\nro.build.fingerprint=ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys\n";
        prop[100..100 + text.len()].copy_from_slice(text);
        disk.insert(slot.first() + table::BUILD_PROP[0], prop);
    }
    for p in &mut t.0 {
        let mut page = disk[&(Slot::A.first() + p.block)];
        for u in &p.units {
            page[u.at..u.at + 16].copy_from_slice(&u.old);
        }
        p.old_sha = sha(&page);
        let mut patched = page;
        for u in &p.units {
            patched[u.at..u.at + 16].copy_from_slice(&u.new);
        }
        p.new_sha = sha(&patched);
        for slot in [Slot::A, Slot::B] {
            disk.insert(slot.first() + p.block, page);
            if let Some(usual) = p.usual {
                let par = disk.get_mut(&(slot.first() + p.parity_block)).unwrap();
                par[p.parity_at..p.parity_at + 2].copy_from_slice(&usual);
            }
        }
    }
    disk.insert(NOTES, notes(&disk, active, 2));
    (t, disk)
}

#[test]
fn synthetic_table_differs_only_in_hashes() {
    let real = Table::load();
    let (synth, _) = synthetic(Slot::A);
    assert_eq!(real.0.len(), synth.0.len());
    for (r, s) in real.0.iter().zip(&synth.0) {
        assert_eq!(r.name, s.name);
        assert_eq!(r.group, s.group);
        assert_eq!(r.what, s.what);
        assert_eq!(r.file, s.file);
        assert_eq!(r.block, s.block);
        assert_eq!(r.parity_block, s.parity_block);
        assert_eq!(r.parity_at, s.parity_at);
        assert_eq!(r.usual, s.usual);
        assert_eq!(r.units.len(), s.units.len());
        for (ru, su) in r.units.iter().zip(&s.units) {
            assert_eq!((ru.at, ru.old, ru.new), (su.at, su.old, su.new));
        }
        assert_ne!(r.old_sha, s.old_sha);
        assert_ne!(r.new_sha, s.new_sha);
    }
}

#[test]
fn production_table_refuses_synthetic_disk() {
    let (_, disk) = synthetic(Slot::A);
    let table = Table::load();
    let home = std::env::temp_dir().join(format!("ml1-sim-refuse-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&home);
    let mut h = Simulated { chip: Chip::new(disk.clone()), sessions: 0, most_transfers: 0, waits: false, first: None, buttons: 0, ways: 0, writes: 0, trouble: None };
    let all = Goal::On(vec!["base", "setup", "native", "export", "root"]);
    let err = Engine::new(&mut h, &mut Yes, &table, home.clone()).bring(&all).unwrap_err();
    assert!(err.contains("neither the shipped nor the patched"), "unexpected refusal message: {err}");
    assert_eq!(h.sessions, 1, "refusal must stop after the initial read");
    assert_eq!(h.writes, 0, "refusal must issue zero SCSI writes");
    assert!(h.chip.disk == disk, "refusal must leave zero blocks modified");
    let _ = std::fs::remove_dir_all(&home);
}

#[test]
fn synthetic_unlock_undo_and_faults() {
    let all = Goal::On(vec!["base", "setup", "native", "export", "root"]);
    let home = std::env::temp_dir().join(format!("ml1-sim-synth-{}", std::process::id()));

    // Clean unlock and byte-identical undo on both Slot A and Slot B, plus representative storage faults.
    let cases: &[(Slot, Option<(usize, usize, Fault)>)] = &[
        (Slot::A, None),
        (Slot::B, None),
        (Slot::A, Some((0, 40, Fault::Error))),
        (Slot::A, Some((1, 64, Fault::Error))),
        (Slot::A, Some((1, 93, Fault::Silent))),
        (Slot::A, Some((1, 122, Fault::Rot))),
    ];
    for &(slot, trouble) in cases {
        let (table, disk) = synthetic(slot);
        let _ = std::fs::remove_dir_all(&home);
        let mut h = Simulated { chip: Chip::new(disk.clone()), sessions: 0, most_transfers: 0, waits: false, first: None, buttons: 0, ways: 0, writes: 0, trouble };
        Engine::new(&mut h, &mut Yes, &table, home.clone()).bring(&all).unwrap();

        let changed: Vec<u32> = disk.iter().filter(|(b, p)| h.chip.disk[b] != **p).map(|(&b, _)| b).collect();
        assert_eq!(changed.len(), 23, "{slot:?} {trouble:?}: expected 23 modified blocks, got {}", changed.len());
        if slot == Slot::B {
            assert!(changed.iter().all(|&b| b == NOTES || b >= Slot::B.first()), "Slot B unlock touched Slot A: {changed:?}");
        }
        assert!(h.most_transfers <= 12);
        if trouble.is_some() {
            assert!(h.sessions > 2, "{slot:?} {trouble:?}: expected fault to force a retry (got {} sessions)", h.sessions);
        } else {
            assert_eq!((h.sessions, h.ways, h.buttons), (2, 1, 1));
        }

        if h.waits {
            (h.waits, h.first) = (false, None);
        }
        Engine::new(&mut h, &mut Yes, &table, home.clone()).bring(&Goal::AsShipped).unwrap();
        assert!(h.chip.disk == disk, "{slot:?} {trouble:?}: undo did not restore disk byte-for-byte");
    }
    let _ = std::fs::remove_dir_all(&home);
}

/// Collecting for another release: full jobs, as many transfers over one connection as an unlock, and no write at all.
#[test]
fn collecting_only_reads() {
    for slot in [Slot::A, Slot::B] {
        let (table, mut disk) = synthetic(slot);
        let asked: Vec<u32> = (600_000..600_200).collect();
        for b in phydre_unlock::collect::likely().into_iter().chain(asked.iter().copied()) {
            disk.entry(slot.first() + b).or_insert(noise(b));
        }
        for trouble in [None, Some((1, 40, Fault::Error)), Some((2, 40, Fault::Silent))] {
            let home = std::env::temp_dir().join(format!("ml1-sim-collect-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&home);
            let mut h = Simulated { chip: Chip::new(disk.clone()), sessions: 0, most_transfers: 0, waits: false, first: None, buttons: 0, ways: 0, writes: 0, trouble };
            let c = Engine::new(&mut h, &mut Yes, &table, home.clone()).collect(&asked).unwrap().remove(0);
            assert_eq!(c.missing, None, "{slot:?} {trouble:?}");
            assert!(asked.iter().all(|b| c.blocks[b] == noise(*b)));
            assert!(h.chip.disk == disk && h.writes == 0, "{slot:?} {trouble:?}: collecting must not write");
            assert!(h.most_transfers <= 12, "{} transfers", h.most_transfers);
            eprintln!("{slot:?} {trouble:?}: {} jobs, way in {} times, buttons {} times, at most {} transfers", h.sessions, h.ways, h.buttons, h.most_transfers);
            let _ = std::fs::remove_dir_all(&home);
        }
    }
}

#[test]
fn on_a_real_headsets_blocks() {
    let Some(dir) = std::env::var_os("ML1_EVIDENCE").map(PathBuf::from) else {
        if std::env::var_os("ML1_REQUIRE").is_some() {
            panic!("ML1_REQUIRE is set, but ML1_EVIDENCE is not set");
        }
        return eprintln!("skipped: ML1_EVIDENCE is not set");
    };
    let page = |name: &str, b: u32| {
        let mut p = [0; BLOCK];
        std::fs::File::open(dir.join(name)).unwrap().read_exact_at(&mut p, b as u64 * BLOCK as u64).unwrap();
        p
    };
    let table = Table::load();
    let mut disk: BTreeMap<u32, Page> = partition_table(&PARTITIONS);
    for b in table.read_list() {
        disk.insert(Slot::A.first() + b, page("stock.img", b));
        disk.insert(Slot::B.first() + b, [0; BLOCK]);
    }
    disk.insert(NOTES, page("mda-stock.bin", 0));
    let all = Goal::On(vec!["base", "setup", "native", "export", "root"]);
    let home = std::env::temp_dir().join(format!("ml1-sim-{}", std::process::id()));
    let late = (64..180).step_by(29).flat_map(|n| [0, 1].map(|i| n + i)).flat_map(|n| [Fault::Error, Fault::Silent, Fault::Rot].map(|f| Some((1, n, f))));
    for trouble in [None, Some((0, 40, Fault::Error))].into_iter().chain(late) {
        let _ = std::fs::remove_dir_all(&home);
        let mut h = Simulated { chip: Chip::new(disk.clone()), sessions: 0, most_transfers: 0, waits: false, first: None, buttons: 0, ways: 0, writes: 0, trouble };
        Engine::new(&mut h, &mut Yes, &table, home.clone()).bring(&all).unwrap();
        for p in table.0.iter().filter(|p| !["OOBE-1", "LS-1"].contains(&p.name.as_str())) {
            for x in [p.block, p.parity_block] {
                // That headset still has the older unlock.
                let from = if p.group == "old" { "stock.img" } else { "today.img" };
                assert!(h.chip.disk[&(Slot::A.first() + x)] == page(from, x), "{} block {x}", p.name);
            }
        }
        eprintln!("{trouble:?}: {} jobs, way in {} times, buttons {} times, at most {} transfers", h.sessions, h.ways, h.buttons, h.most_transfers);
        assert!(h.most_transfers <= 12 && (trouble.is_some() || (h.sessions, h.ways, h.buttons) == (2, 1, 1)));
        if h.waits {
            // The second look found everything done, so it waits with a dark display. Somebody holds the two buttons.
            (h.waits, h.first) = (false, None);
        }
        Engine::new(&mut h, &mut Yes, &table, home.clone()).bring(&Goal::AsShipped).unwrap();
        assert!(h.chip.disk == disk);
    }
    let journal = std::fs::read_to_string(home.join("G0000M000000/journal.txt")).unwrap();
    eprintln!("{journal}");
    std::fs::remove_dir_all(home).unwrap();
}
