//! What comes after the way in: the program that was sent runs on `chip-sim`, with a disk in memory.
//!
//! `chip-sim` runs a program from its start to its end and gives all it said. For a program that waits
//! for a second job it runs once more from the start with that job, as in the tests of `chip-sim`.
use chip_sim::{partition_table, Chip, Letter, Page, Scsi, PARTITIONS};
use phydre_unlock::{capture::{self, Slot, NOTES}, table::Table};
use std::{collections::BTreeMap, os::unix::fs::FileExt};
use usb_sim::synth::{self, Setup};

pub struct Life {
    chip: Chip,
    shipped: BTreeMap<u32, Page>,
    /// The program, how much it said, and that it waits.
    first: Option<(Vec<u8>, usize)>,
    /// How often the program did something that the chip does not take.
    pub errors: usize,
}

pub struct Said {
    pub transfers: Vec<Vec<u8>>,
    /// `Some(true)`: it restarted the chip into recovery mode, `Some(false)`: normally.
    pub restarted: Option<bool>,
}

impl Life {
    /// SYNTHETIC=1: made-up blocks, see `synth.rs`. Or SYSTEM= and MDA=, images of one's own headset.
    /// Without them nothing runs.
    pub fn from_env() -> Option<Life> {
        let image = |name: &str| std::env::var(name).ok();
        match (usb_sim::on("SYNTHETIC"), image("SYSTEM"), image("MDA")) {
            (true, None, None) => Some(Life::new(synth::disk(&Setup::from_env()))),
            (false, Some(system), Some(mda)) => Some(Life::new(from_images(&system, &mda))),
            (false, None, None) => None,
            _ => panic!("give either SYNTHETIC=1 or both SYSTEM= and MDA="),
        }
    }

    fn new(disk: BTreeMap<u32, Page>) -> Life {
        Life { chip: Chip::new(disk.clone()), shipped: disk, first: None, errors: 0 }
    }

    /// `letter`: the job for a program that waits already.
    pub fn run(&mut self, program: &[u8], letter: Option<Vec<u8>>) -> Said {
        let (r, said) = match (letter, self.first.take()) {
            (Some(l), Some((first, said))) => {
                self.chip.letters.push_back(Letter::Whole(l));
                (self.chip.run(&first), said)
            }
            _ => {
                let r = self.chip.run(program);
                if !r.waited.is_empty() {
                    self.first = Some((program.to_vec(), r.usb.len()));
                }
                (r, 0)
            }
        };
        self.errors += r.errors.len();
        for e in &r.errors {
            println!("PROGRAM: ERROR {e}");
        }
        let writes = r.scsi.iter().filter(|s| matches!(s, Scsi::Write(_))).count();
        println!("PROGRAM: {} commands to the disk, {writes} writes, restart {:?}, waits {}", r.scsi.len(), r.restarted, self.first.is_some());
        println!("PROGRAM: {}", self.state());
        Said { transfers: r.usb[said..].to_vec(), restarted: r.restarted.filter(|_| self.first.is_none()) }
    }

    /// Which changes are on the disk.
    pub fn state(&self) -> String {
        let changed = |b: u32| self.chip.disk.get(&b) != self.shipped.get(&b);
        let blocks: Vec<u32> = self.chip.disk.keys().copied().filter(|b| changed(*b)).collect();
        let within = |s: Slot| blocks.iter().filter(|b| (s.first()..s.first() + 0x20_0000).contains(b)).count();
        let table = Table::load();
        let names: Vec<_> = table.0.iter().filter(|p| [Slot::A, Slot::B].iter().any(|s| changed(s.first() + p.block))).map(|p| p.name.as_str()).collect();
        format!(
            "{} blocks differ from the shipped ones (system a {}, system b {}, notes {}): {}",
            blocks.len(),
            within(Slot::A),
            within(Slot::B),
            changed(NOTES) as u8,
            if names.is_empty() { "none".into() } else { names.join(" ") }
        )
    }
}

/// SYSTEM: a system partition as shipped, it becomes the first one. MDA: that partition.
fn from_images(system: &str, mda: &str) -> BTreeMap<u32, Page> {
    let page = |file: &str, b: u32| {
        let mut p = [0; 4096];
        std::fs::File::open(file).and_then(|f| f.read_exact_at(&mut p, b as u64 * 4096)).unwrap_or_else(|e| panic!("{file}: {e}"));
        p
    };
    let mut disk = partition_table(&PARTITIONS);
    for b in Table::load().read_list() {
        disk.insert(Slot::A.first() + b, page(system, b));
        disk.insert(Slot::B.first() + b, [0; 4096]);
    }
    let first = PARTITIONS.iter().find(|p| p.0 == "MDA").expect("a partition with that name").1;
    let notes = page(mda, NOTES - first);
    // 2: only the system as shipped may start.
    disk.insert(NOTES, capture::verity(&notes).expect("the start-up program's notes in MDA").with_mode(2));
    disk
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_what_differs() {
        let mut l = Life::new(synth::disk(&Setup::default()));
        assert!(l.state().starts_with("0 blocks differ") && l.state().ends_with(": none"), "{}", l.state());
        let p = &Table::load().0[0];
        for b in [Slot::B.first() + p.block, NOTES] {
            l.chip.disk.get_mut(&b).unwrap()[9] ^= 1;
        }
        assert_eq!(l.state(), format!("2 blocks differ from the shipped ones (system a 0, system b 1, notes 1): {}", p.name));
    }

    #[test]
    fn images_give_the_same_disk() {
        let made = synth::disk(&Setup::default());
        let dir = std::env::temp_dir().join(format!("usb-sim-images-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let image = |name: &str, first: u32, blocks: Vec<u32>| {
            let path = dir.join(name);
            // With holes, so it needs only the room of its few blocks.
            let f = std::fs::File::create(&path).unwrap();
            blocks.iter().for_each(|b| f.write_all_at(&made[b], (b - first) as u64 * 4096).unwrap());
            path.to_str().unwrap().to_string()
        };
        let a = Slot::A.first();
        let system = image("system", a, Table::load().read_list().iter().map(|b| a + b).collect());
        let mda = image("mda", 0x44A841, vec![NOTES]);
        let read = from_images(&system, &mda);
        std::fs::remove_dir_all(&dir).unwrap();
        assert!(made.keys().eq(read.keys()));
        assert!(made.iter().all(|(b, p)| if *b >= Slot::B.first() && *b != NOTES { read[b] == [0; 4096] } else { read[b] == *p }));
    }
}
