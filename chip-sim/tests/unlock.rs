//! The complete unlock: the real engine, the real program, the imitation chip.
//! With ML1_EVIDENCE=<folder> also on the images of a real headset.
use chip_sim::{partition_table, Chip, Fault, Letter, Page, BLOCK, PARTITIONS};
use phydre_unlock::{capture::{Slot, NOTES}, engine::{Engine, Goal, Step, Ui}, job, plan::Plan, table::Table, usb::{Headset, Mode, Outcome, Progress, Seen}, Res};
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

#[test]
fn on_a_real_headsets_blocks() {
    let Some(dir) = std::env::var_os("ML1_EVIDENCE").map(PathBuf::from) else {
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
        let mut h = Simulated { chip: Chip::new(disk.clone()), sessions: 0, most_transfers: 0, waits: false, first: None, buttons: 0, ways: 0, trouble };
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
