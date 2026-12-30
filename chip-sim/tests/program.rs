//! Our program for the headset's chip, run on the imitation chip.
use chip_sim::{partition_table, Chip, Fault, Letter, Page, Report, Scsi, BLOCK, PARTITIONS};
use std::collections::BTreeMap;

#[path = "../../src/job.rs"]
mod job;
use job::{Change, End, Job};

const PROGRAM: &[u8] = include_bytes!("../../data/ml1-chip.bin");
const SYSTEM: u32 = 0xDD41;
const SYSTEM_B: u32 = 0x20DD41;
const NOTES: u32 = 0x44A845;
const TABLE: u32 = 2_080_693;

fn noise(seed: u32) -> Page {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    std::array::from_fn(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as u8
    })
}

/// The byte that allows changes, then code and check bytes, as in a real unlock.
fn example() -> (BTreeMap<u32, Page>, Job) {
    let mut disk = partition_table(&PARTITIONS);
    let mut j = Job { matches: vec![(SYSTEM + TABLE, noise(SYSTEM + TABLE))], ..Default::default() };
    for (block, places) in [
        (NOTES, vec![0x23]),
        (SYSTEM + 154_063, (0x860..0x870).collect::<Vec<usize>>()),
        (SYSTEM + 27_538, (0x100..0x200).collect()),
        (SYSTEM + 2_092_728, vec![0xc0, 0xc1]),
        (SYSTEM + 2_086_427, vec![0xffe, 0xfff]),
    ] {
        let before = noise(block);
        let mut after = before;
        for p in places {
            after[p] ^= if block == NOTES { 3 } else { 0xff };
        }
        j.changes.push(Change { block, before, after });
    }
    j.reads = [&[SYSTEM + TABLE][..], &j.changes.iter().map(|c| c.block).collect::<Vec<_>>()].concat();
    for b in &j.reads {
        disk.insert(*b, noise(*b));
    }
    (disk, j)
}

fn run(chip: &mut Chip, j: &Job) -> (Report, Vec<String>) {
    let r = chip.run(&j.with(PROGRAM).unwrap());
    let done = r.usb.last().is_some_and(|u| u.ends_with(format!("{}\r\n", j.receipt()).as_bytes()));
    // It restarts the headset exactly when the job says so and all of it was done.
    let end = if done { j.end } else { End::Stop };
    assert_eq!((r.finished, r.restarted), match end {
        End::Stop => (true, None),
        End::Recovery => (false, Some(true)),
        End::Lumin => (false, Some(false)),
        // Nobody sends a second job here.
        End::Wait => (false, Some(true)),
    });
    let text = take_apart(&r).0;
    assert!(text.iter().all(|l| l.starts_with("ML1 ")), "{text:?}");
    (r, text)
}

/// The lines, and the blocks between them.
fn take_apart(r: &Report) -> (Vec<String>, Vec<(u32, Page)>) {
    let (all, mut at) = (r.bytes(), 0);
    let (mut text, mut blocks) = (vec![], vec![]);
    while at < all.len() {
        if all[at..].starts_with(b"UFEB") {
            let f = &all[at..at + 16 + BLOCK];
            let w = |i: usize| u32::from_le_bytes(f[i..i + 4].try_into().unwrap());
            assert_eq!((w(8), w(12)), (BLOCK as u32, job::crc32(&f[16..])));
            blocks.push((w(4), f[16..].try_into().unwrap()));
            at += f.len();
        } else {
            let n = all[at..].iter().position(|b| *b == b'\n').expect("whole lines") + 1;
            let line = std::str::from_utf8(&all[at..at + n]).unwrap().trim();
            if !line.is_empty() {
                text.push(line.to_string());
            }
            at += n;
        }
    }
    (text, blocks)
}

fn frames(r: &Report) -> Vec<(u32, Page)> {
    take_apart(r).1
}

fn writes(r: &Report) -> usize {
    r.scsi.iter().filter(|s| matches!(s, Scsi::Write(_))).count()
}

#[test]
fn reads() {
    let (disk, mut j) = example();
    j.changes.clear();
    j.reads = (0..81).map(|i| [SYSTEM, SYSTEM_B][i % 2] + i as u32).chain([NOTES]).collect();
    let mut chip = Chip::new(disk);
    for b in &j.reads {
        chip.disk.insert(*b, noise(*b));
    }
    let before = chip.disk.clone();
    let (r, text) = run(&mut chip, &j);
    assert_eq!(r.errors, [""; 0]);
    assert_eq!(text.last().unwrap(), &j.receipt());
    assert_eq!(frames(&r), j.reads.iter().map(|b| (*b, noise(*b))).collect::<Vec<_>>());
    assert!(writes(&r) == 0 && chip.disk == before && r.usb.len() <= 12, "{} transfers", r.usb.len());
}

#[test]
fn changes_once_and_only_once() {
    let (disk, j) = example();
    let mut chip = Chip::new(disk.clone());
    let (r, text) = run(&mut chip, &j);
    eprintln!("{text:#?}\n{} transfers, {} commands", r.usb.len(), r.scsi.len());
    assert_eq!(r.errors, [""; 0]);
    assert_eq!(text.last().unwrap(), &j.receipt());
    assert_eq!(writes(&r), 5);
    for c in &j.changes {
        assert!(chip.disk[&c.block] == c.after);
    }
    assert_eq!(chip.disk.iter().filter(|(b, p)| disk[b] != **p).count(), 5);
    assert_eq!(frames(&r).len(), j.reads.len());
    // Nothing is written before every block was read twice.
    let first = r.scsi.iter().position(|s| matches!(s, Scsi::Write(_))).unwrap();
    for b in j.reads.iter() {
        assert!(r.scsi[..first].iter().filter(|s| **s == Scsi::Read(*b)).count() >= 2);
    }
    // The same job again finds its work done.
    let (r, text) = run(&mut chip, &j);
    assert_eq!((writes(&r), text.last().unwrap()), (0, &j.receipt()));
    // And the job the other way round, in the other order, restores everything.
    let mut undo = j.clone();
    undo.changes = j.changes.iter().rev().map(|c| Change { block: c.block, before: c.after, after: c.before }).collect();
    let (_, text) = run(&mut chip, &undo);
    assert_eq!(text.last().unwrap(), &undo.receipt());
    assert!(chip.disk == disk);
}

#[test]
fn restarts_only_after_everything_was_done() {
    let (disk, good) = example();
    for end in [End::Recovery, End::Lumin] {
        let j = Job { end, ..good.clone() };
        let mut chip = Chip::new(disk.clone());
        let (r, text) = run(&mut chip, &j);
        assert_eq!((&r.errors[..], text.last().unwrap()), (&[][..], &j.receipt()));
        assert!(j.changes.iter().all(|c| chip.disk[&c.block] == c.after));
        // The last line was taken a good while before the connection goes.
        let quiet = run(&mut Chip::new(disk.clone()), &good).0;
        assert!(r.clock_us - quiet.clock_us >= 900_000);
        // Up to there it is the same program.
        assert_eq!(r.registers[..quiet.registers.len()], quiet.registers[..]);
        assert_eq!(r.registers.len(), quiet.registers.len() + 2);
        let only_read = Job { reads: j.reads.clone(), end, ..Default::default() };
        run(&mut Chip::new(disk.clone()), &only_read);
        let total = r.scsi.len();
        for fault in [Fault::Error, Fault::Silent, Fault::Rot, Fault::Host] {
            // `run` compares: after any trouble it must stay where it is.
            side_by_side(total, |n| {
                let mut chip = Chip::new(disk.clone());
                chip.faults.insert(n, fault);
                run(&mut chip, &j);
            });
        }
    }
    // Any other number is refused, even with the right sum.
    let mut f = good.with(PROGRAM).unwrap();
    f[0x8000 + 28] = 4;
    let sum = job::crc32(&f[0x8010..]).to_le_bytes();
    f[0x800c..0x8010].copy_from_slice(&sum);
    let mut chip = Chip::new(disk);
    let r = chip.run(&f);
    assert!(r.finished && String::from_utf8_lossy(&r.bytes()).contains("JOB 00000003"));
}

fn side_by_side(n: usize, f: impl Fn(usize) + Sync) {
    let next = std::sync::atomic::AtomicUsize::new(0);
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(2, |c| c.get()) {
            s.spawn(|| loop {
                let i = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if i >= n {
                    break;
                }
                f(i);
            });
        }
    });
}

/// As the engine does it: a job that reads both systems, and over the same connection the largest
/// change there is.
fn both() -> (BTreeMap<u32, Page>, Job, Job) {
    let (mut disk, mut j) = example();
    // 15 patches with their check bytes, and the notes.
    for i in 0..26 {
        let block = SYSTEM + 300_000 + i;
        let mut after = noise(block);
        after[16 * i as usize] ^= 1;
        j.changes.push(Change { block, before: noise(block), after });
        disk.insert(block, noise(block));
    }
    assert_eq!(j.changes.len(), 31);
    j.reads = j.changes.iter().map(|c| c.block).collect();
    j.end = End::Lumin;
    let look = Job { reads: [vec![NOTES], (0..42).flat_map(|i| [SYSTEM + 500_000 + i, SYSTEM_B + i]).collect()].concat(), end: End::Wait, ..Default::default() };
    for b in &look.reads {
        disk.insert(*b, noise(*b));
    }
    (disk, look, j)
}

fn send(chip: &mut Chip, look: &Job, l: Option<Letter>) -> (Report, Vec<String>, Vec<(u32, Page)>) {
    chip.letters = l.into_iter().collect();
    let r = chip.run(&look.with(PROGRAM).unwrap());
    let (text, blocks) = take_apart(&r);
    (r, text, blocks)
}

#[test]
fn reads_and_changes_over_one_connection() {
    let (disk, look, change) = both();
    let letter = job::letter(&change.with(PROGRAM).unwrap());
    assert!(job::waits(&look.with(PROGRAM).unwrap()) && !job::waits(&change.with(PROGRAM).unwrap()));
    for (l, late_sends) in [(Letter::Whole(letter.clone()), false), (Letter::Late(letter), true)] {
        let mut chip = Chip::new(disk.clone());
        chip.late_sends = late_sends;
        let (r, text, blocks) = send(&mut chip, &look, Some(l));
        assert_eq!((&r.errors[..], r.restarted, r.waited.len()), (&[][..], Some(false), 1), "{text:?}");
        assert!(text.contains(&look.receipt()) && text.last() == Some(&change.receipt()));
        // One transfer more than 12 stopped the real chip.
        eprintln!("{} transfers, {} of them before the change", r.usb.len(), r.waited[0]);
        assert!(r.usb.len() <= 12);
        // The first answer is whole before the program waits, and the change begins only then.
        assert!(r.usb[..r.waited[0]].concat().ends_with(format!("{}\r\n", look.receipt()).as_bytes()));
        assert_eq!(blocks[..85], look.reads.iter().map(|b| (*b, noise(*b))).collect::<Vec<_>>()[..]);
        assert!(blocks[85..].iter().zip(&change.changes).all(|(b, c)| *b == (c.block, c.after)) && blocks.len() == 85 + 31);
        assert_eq!(chip.disk.iter().filter(|(b, p)| disk[b] != **p).count(), 31);
        assert!(change.changes.iter().all(|c| chip.disk[&c.block] == c.after));
        // The storage chip was started once, and the partitions were looked at for each job.
        let count = |s: Scsi| r.scsi.iter().filter(|x| **x == s).count();
        assert_eq!((count(Scsi::Capacity), count(Scsi::Read(1))), (1, 2));
    }
}

#[test]
fn without_a_good_second_job_nothing_happens() {
    let (disk, look, change) = both();
    let good = job::letter(&change.with(PROGRAM).unwrap());
    // Nobody sends one, or the cable is pulled in between: back into recovery mode.
    let cut = [0, 1, 512, 0x4000, good.len() - 1].map(|n| Some(Letter::Part(good[..n].to_vec())));
    let short = [Some(Letter::Whole(good[..good.len() - 512].to_vec())), Some(Letter::Whole(vec![])), Some(Letter::Lost), None];
    for l in cut.into_iter().chain(short) {
        let mut chip = Chip::new(disk.clone());
        let what = l.as_ref().map(|_| "a part");
        let (r, text, _) = send(&mut chip, &look, l);
        assert_eq!((&r.errors[..], r.restarted, text.last()), (&[][..], Some(true), Some(&look.receipt())), "{what:?}");
        assert!(chip.disk == disk && writes(&r) == 0);
    }
    // One that is damaged, or not meant for this headset: refused, and it stays dark.
    let other = {
        let mut j = change.clone();
        j.changes[7].before[3] ^= 1;
        j.changes[7].after[3] ^= 1;
        job::letter(&j.with(PROGRAM).unwrap())
    };
    let len = change.bytes().len();
    let damaged = (0..len).step_by(97).chain([0, 4, 8, 12, 28, len - 1]).map(|i| {
        let mut l = good.clone();
        l[i] ^= 0x10;
        (l, "JOB")
    });
    let list: Vec<_> = damaged.chain([(vec![0; good.len()], "JOB"), (other, "UNEXPECTED")]).collect();
    side_by_side(list.len(), |i| {
        let mut chip = Chip::new(disk.clone());
        let (r, text, _) = send(&mut chip, &look, Some(Letter::Whole(list[i].0.clone())));
        assert!(r.errors.is_empty() && r.finished && r.restarted.is_none(), "{text:?}");
        assert!(text[text.len() - 2].contains(list[i].1) && text.last().unwrap().starts_with("ML1 STOP"), "{text:?}");
        assert!(chip.disk == disk && writes(&r) == 0);
    });
    // There is no third job.
    let mut chip = Chip::new(disk.clone());
    let again = Job { end: End::Wait, ..look.clone() };
    let (r, _, _) = send(&mut chip, &look, Some(Letter::Whole(job::letter(&again.with(PROGRAM).unwrap()))));
    assert_eq!((r.waited.len(), r.restarted), (1, Some(true)));
}

/// The computer is gone at one of the transfers. Either all is done, or nothing.
#[test]
fn without_a_listener_nothing_begins() {
    let (disk, look, change) = both();
    let mut seen = [0; 2];
    for n in 1..=12 {
        let mut chip = Chip::new(disk.clone());
        chip.lost_send = Some(n);
        let (r, text, _) = send(&mut chip, &look, Some(Letter::Whole(job::letter(&change.with(PROGRAM).unwrap()))));
        assert!(r.errors.is_empty(), "{n}: {:?}", r.errors);
        let changed = chip.disk.iter().filter(|(b, p)| disk[b] != **p).count();
        let checked = r.usb.concat().windows(12).any(|w| w == b"ML1 CHECKED ");
        // The end of the first answer was not taken: it does not wait for a job.
        let asked = !r.waited.is_empty();
        assert_eq!(changed, if asked && checked { 31 } else { 0 }, "{n}: {text:?}");
        assert_eq!(r.restarted, if !asked { Some(true) } else if checked { Some(false) } else { None }, "{n}: {text:?}");
        seen[0] += !asked as usize;
        seen[1] += (asked && !checked) as usize;
    }
    assert_eq!(seen, [1, 1]);
}

/// Trouble with the storage at every command of both jobs.
#[test]
fn trouble_over_one_connection() {
    let (disk, look, change) = both();
    let letter = || Some(Letter::Whole(job::letter(&change.with(PROGRAM).unwrap())));
    let total = send(&mut Chip::new(disk.clone()), &look, letter()).0.scsi.len();
    for fault in [Fault::Error, Fault::Silent, Fault::Rot, Fault::Host] {
        side_by_side(total, |n| {
            let mut chip = Chip::new(disk.clone());
            chip.faults.insert(n, fault);
            let (r, text, _) = send(&mut chip, &look, letter());
            let what = format!("{fault:?} at {n}: {text:?}");
            assert!(r.errors.is_empty() && r.usb.len() <= 12, "{what} {:?}", r.errors);
            let changed: Vec<u32> = chip.disk.iter().filter(|(b, p)| disk[b] != **p).map(|(b, _)| *b).collect();
            let done = text.last() == Some(&change.receipt());
            assert_eq!(done, r.restarted == Some(false), "{what}");
            assert!(done || r.finished && text.last().unwrap().starts_with("ML1 STOP"), "{what}");
            assert!(changed.is_empty() || changed.contains(&NOTES), "{what}");
            assert!(!done || changed.len() == 31, "{what}");
            if fault == Fault::Silent {
                assert_eq!(r.scsi.len(), n + 1, "{what}");
            }
            // The change alone, later, brings it to its goal.
            chip.faults.clear();
            let (_, text) = run(&mut chip, &change);
            assert_eq!(text.last().unwrap(), &change.receipt(), "after {what}");
        });
    }
}

/// Every kind of trouble at every single disk command.
#[test]
fn trouble_at_every_command() {
    let (disk, j) = example();
    let total = run(&mut Chip::new(disk.clone()), &j).0.scsi.len();
    for fault in [Fault::Error, Fault::Silent, Fault::Rot, Fault::Host] {
        side_by_side(total, |n| {
            let mut chip = Chip::new(disk.clone());
            chip.faults.insert(n, fault);
            let (r, text) = run(&mut chip, &j);
            let what = format!("{fault:?} at {n}: {text:?}");
            assert!(r.errors.is_empty(), "{what} {:?}", r.errors);
            let changed: Vec<u32> = chip.disk.iter().filter(|(b, p)| disk[b] != **p).map(|(b, _)| *b).collect();
            let done = text.last() == Some(&j.receipt());
            assert_eq!(done, changed.len() == j.changes.len() && !text.iter().any(|t| t.contains("STOP")), "{what}");
            // Whatever happens: no changed system block without the byte that allows it.
            assert!(changed.is_empty() || changed.contains(&NOTES), "{what}");
            if !done {
                // Nothing on the disk is changed that the program did not name.
                let named = |b: &u32| text.iter().any(|t| (t.starts_with("ML1 LEFT") || t.starts_with("ML1 MAYBE")) && t.ends_with(&format!("{b:08x}")));
                let all_done = text.iter().any(|t| t.starts_with("ML1 WRITTEN"));
                assert!(all_done || changed.iter().all(named), "{what}\n{changed:x?}");
                // When the disk only refused once, everything is as before.
                assert!(fault == Fault::Silent || all_done || changed.is_empty(), "{what}\n{changed:x?}");
            }
            // After silence, no further command.
            if fault == Fault::Silent {
                assert_eq!(r.scsi.len(), n + 1, "{what}");
            }
            // The same job afterwards brings the headset to its goal.
            chip.faults.clear();
            let (_, text) = run(&mut chip, &j);
            assert_eq!(text.last().unwrap(), &j.receipt(), "after {what}");
        });
    }
}

#[test]
fn two_troubles_in_a_row() {
    let (disk, j) = example();
    let total = run(&mut Chip::new(disk.clone()), &j).0.scsi.len();
    for second in [Fault::Error, Fault::Silent, Fault::Rot] {
        side_by_side(total, |n| {
            for gap in [1, 2, 3, 4, 7] {
                let mut chip = Chip::new(disk.clone());
                chip.faults.extend([(n, Fault::Error), (n + gap, second)]);
                let (_, text) = run(&mut chip, &j);
                let changed: Vec<u32> = chip.disk.iter().filter(|(b, p)| disk[b] != **p).map(|(b, _)| *b).collect();
                assert!(changed.is_empty() || changed.contains(&NOTES), "{second:?} {n}+{gap}: {text:?} {changed:x?}");
            }
        });
    }
}

#[test]
fn refuses_other_disks_and_jobs() {
    let (disk, j) = example();
    let stops = |disk: &BTreeMap<u32, Page>, file: Vec<u8>, want: &str| {
        let mut chip = Chip::new(disk.clone());
        let r = chip.run(&file);
        let text = String::from_utf8_lossy(&r.bytes()).into_owned();
        assert!(r.finished && text.contains(want) && text.ends_with("ML1 STOP 00000000\r\n"), "{want}: {text} {:?}", r.errors);
        assert!(chip.disk == *disk && writes(&r) == 0);
    };
    let with = |f: &dyn Fn(&mut Job)| {
        let mut j = j.clone();
        f(&mut j);
        j.with(PROGRAM).unwrap()
    };
    // Another content on the headset.
    for b in &j.reads {
        let mut d = disk.clone();
        d.get_mut(b).unwrap()[9] ^= 1;
        stops(&d, with(&|_| ()), if *b == SYSTEM + TABLE { "OTHER-HEADSET" } else { "UNEXPECTED" });
    }
    // Another division of the disk.
    for i in [1, 2, 3] {
        let mut p = PARTITIONS;
        p[i].1 += 1;
        let mut d = disk.clone();
        d.extend(partition_table(&p));
        stops(&d, with(&|_| ()), "PARTITIONS 00000005");
        let mut d = disk.clone();
        d.extend(partition_table(&[&PARTITIONS[..], &PARTITIONS[i..i + 1]].concat()));
        stops(&d, with(&|_| ()), "PARTITIONS 00000005");
    }
    for (b, at, code) in [(1, 0, 1), (1, 60, 2), (3, 4000, 4)] {
        let mut d = disk.clone();
        d.get_mut(&b).unwrap()[at] ^= 1;
        stops(&d, with(&|_| ()), &format!("PARTITIONS {code:08}"));
    }
    // Every single byte of the job counts.
    let good = with(&|_| ());
    let small = Job { reads: vec![NOTES], ..Default::default() }.with(PROGRAM).unwrap();
    for i in 0x8000..small.len() {
        let mut f = small.clone();
        f[i] ^= 0x10;
        stops(&disk, f, "JOB");
    }
    stops(&disk, good[..0x8000].to_vec(), "JOB");
    stops(&disk, good[..good.len() - 4].to_vec(), "JOB");
    // Rules that no job can switch off.
    let place = |j: &mut Job, b: u32| j.changes[1].block = b;
    for b in [0, 1, 5, 0xDCB5, SYSTEM - 1, SYSTEM + TABLE, SYSTEM + 2_097_142, SYSTEM + 2_097_151, SYSTEM_B + TABLE, SYSTEM_B + 2_097_151, NOTES - 1, NOTES + 1, 0x44AA41, 0x1DCB7FF, !0] {
        stops(&disk, with(&|j| place(j, b)), "JOB 00000006");
    }
    stops(&disk, with(&|j| place(j, SYSTEM + 27_538)), "JOB 00000007");
    stops(&disk, with(&|j| place(j, SYSTEM_B + 5)), "JOB 00000008");
    stops(&disk, with(&|j| j.matches.clear()), "JOB 00000009");
    stops(&disk, with(&|j| j.matches[0].0 = SYSTEM_B + TABLE), "JOB 00000009");
    stops(&disk, with(&|j| j.changes[0].after[0x23] ^= 4), "JOB 00000006");
    stops(&disk, with(&|j| j.changes[0].after[0x24] ^= 3), "JOB 00000006");
    stops(&disk, with(&|j| j.reads.push(0x44AA41)), "JOB 00000004");
    stops(&disk, with(&|j| j.reads = vec![SYSTEM; 97]), "JOB 00000003");
    stops(&disk, with(&|j| *j = Job::default()), "JOB 00000003");
}

/// Compares with the kit's program, which ran on real headsets many times. The kit is not part
/// of this repository: ML1_KIT_READ=<its prebuilt/rcmhax-mda-read.bin> cargo test --release same
#[test]
fn same_steps_as_the_proven_program() {
    let Some(kit) = std::env::var_os("ML1_KIT_READ") else {
        return eprintln!("skipped: ML1_KIT_READ is not set");
    };
    let mut disk = partition_table(&PARTITIONS);
    let list: Vec<u32> = (NOTES..NOTES + 4).collect();
    disk.extend(list.iter().map(|b| (*b, noise(*b))));
    let theirs = Chip::new(disk.clone()).run(&std::fs::read(kit).unwrap());
    let ours = run(&mut Chip::new(disk), &Job { reads: list, ..Default::default() }).0;
    assert_eq!(frames(&ours), frames(&theirs));
    assert_eq!(ours.scsi, theirs.scsi);
    for (i, (a, b)) in ours.registers.iter().zip(&theirs.registers).enumerate() {
        assert_eq!(a, b, "register write {i}: {a:x?} instead of {b:x?}");
    }
    assert_eq!(ours.registers.len(), theirs.registers.len());
    assert_eq!(ours.requests, theirs.requests);
    eprintln!("{} register writes and {} requests are the same", ours.registers.len(), ours.requests.len());
}

/// The same for writing: ML1_KIT_WRITE=<a write program that ran> ML1_STOCK=<the system image it was made for>
#[test]
fn same_writes_as_the_proven_program() {
    use std::os::unix::fs::FileExt;
    let (Some(kit), Some(image)) = (std::env::var_os("ML1_KIT_WRITE"), std::env::var_os("ML1_STOCK")) else {
        return eprintln!("skipped: ML1_KIT_WRITE and ML1_STOCK are not set");
    };
    let image = std::fs::File::open(image).unwrap();
    let mut disk = partition_table(&PARTITIONS);
    let blocks = [TABLE, 154_063, 409_203, 2_092_728, 2_093_057];
    for b in blocks {
        let mut p = [0; BLOCK];
        image.read_exact_at(&mut p, b as u64 * BLOCK as u64).unwrap();
        disk.insert(SYSTEM + b, p);
    }
    let mut chip = Chip::new(disk.clone());
    let theirs = chip.run(&std::fs::read(kit).unwrap());
    let result = chip.disk;
    let j = Job {
        matches: vec![(SYSTEM + TABLE, disk[&(SYSTEM + TABLE)])],
        changes: blocks[1..].iter().map(|b| SYSTEM + b).map(|b| Change { block: b, before: disk[&b], after: result[&b] }).collect(),
        ..Default::default()
    };
    let mut chip = Chip::new(disk);
    let (ours, text) = run(&mut chip, &j);
    assert_eq!(text.last().unwrap(), &j.receipt());
    assert!(chip.disk == result && writes(&ours) == 4);
    // From the first write on: write, flush, read back, for each block.
    let of = |r: &Report| {
        let n = r.requests.iter().position(|q| q[32 + 16] == 0x2a).unwrap();
        r.requests[n..].iter().filter(|q| matches!(q[32 + 16], 0x2a | 0x35)).cloned().collect::<Vec<_>>()
    };
    assert_eq!(of(&ours).len(), 8);
    assert_eq!(of(&ours), of(&theirs));
    eprintln!("the 4 written blocks and all 8 write and flush requests are the same");
}
