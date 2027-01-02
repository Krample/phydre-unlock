//! Collecting from an imitation headset with a small invented file system. With ML1_IMAGE=<image of a real
//! system partition> also from that.
use super::*;
use crate::{
    collect::{self, Blocks, Collection, Fit},
    table::BUILD_PROP,
};
use std::collections::BTreeSet;



fn put(p: &mut [u8], at: usize, v: &[u8]) {
    p[at..at + v.len()].copy_from_slice(v);
}

/// Extents for these blocks, as in an inode. More than four need a block of their own.
fn extents(blocks: &[u32], room: usize) -> Vec<u8> {
    let mut runs: Vec<(u32, u16, u32)> = vec![];
    for (i, b) in blocks.iter().enumerate() {
        match runs.last_mut() {
            Some(r) if r.2 + r.1 as u32 == *b => r.1 += 1,
            _ => runs.push((i as u32, 1, *b)),
        }
    }
    let mut v = [0xF30A_u16, runs.len() as u16, room as u16, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).collect::<Vec<u8>>();
    for (from, len, first) in runs {
        v.extend(from.to_le_bytes());
        v.extend(len.to_le_bytes());
        v.extend([0, 0]);
        v.extend(first.to_le_bytes());
    }
    v
}

struct Made {
    /// Blocks of each file.
    files: BTreeMap<String, Vec<u32>>,
    /// All of the file system's own.
    own: Vec<u32>,
}

/// Puts the wanted files into a small ext4, with the patched blocks `shift` behind their usual place.
fn file_system(t: &Table, d: &mut Disk, slot: Slot, usual: bool, shift: u32, prop: [u32; 2]) -> Made {
    let (names, likely) = collect::names();
    // Either where 0.98.35 has such things, or where nobody looks for them.
    let mut free: Vec<u32> = if usual { likely.iter().copied().filter(|b| *b > 1).collect() } else { (50_000..50_060).collect() };
    free.reverse();
    let mut own = vec![0, 1];
    let mut take = || {
        let b = free.pop().unwrap();
        own.push(b);
        b
    };
    let table = [take(), take()];
    let mut pages: Blocks = [0, 1, table[0], table[1]].map(|b| (b, [0; BS])).into();
    let top = pages.get_mut(&0).unwrap();
    for (at, v) in [(0, 1000u32), (0x18, 2), (0x28, 1000), (0x60, 0x1_0242)] {
        put(top, 1024 + at, &v.to_le_bytes());
    }
    put(top, 1024 + 0x38, &[0x53, 0xEF]);
    put(top, 1024 + 0x58, &256u16.to_le_bytes());
    put(pages.get_mut(&1).unwrap(), 8, &table[0].to_le_bytes());
    assert_eq!(table[1], table[0] + if usual { 14 } else { 1 });

    // Number 1 is never used, 2 is the top folder. 16 fit into a block, so all go into the first one.
    let paths: Vec<&str> = names.keys().copied().collect();
    let number = |path: &str| if path.is_empty() { 2 } else { 3 + paths.iter().position(|p| *p == path).unwrap() as u32 };
    assert!(number(paths.last().unwrap()) <= 16);
    let mut files = BTreeMap::new();
    for path in paths.iter().copied().chain([""]) {
        let inside: Vec<&&str> = paths.iter().filter(|p| p.strip_prefix(path).is_some_and(|r| r.starts_with('/') && !r[1..].contains('/'))).collect();
        let (mode, blocks) = if !inside.is_empty() {
            let b = take();
            let mut p = [0; BS];
            let mut at = 0;
            for (i, x) in inside.iter().enumerate() {
                let name = &names[**x];
                let len = if i + 1 == inside.len() { BS - at } else { (8 + name.len()).next_multiple_of(4) };
                put(&mut p, at, &number(x).to_le_bytes());
                put(&mut p, at + 4, &(len as u16).to_le_bytes());
                p[at + 6] = name.len() as u8;
                put(&mut p, at + 8, name);
                at += len;
            }
            pages.insert(b, p);
            (0x41EDu16, vec![b])
        } else if path == "/build.prop" {
            (0x81A4, prop.to_vec())
        } else {
            let here: Vec<&table::Patch> = t.0.iter().filter(|p| p.group != "old" && p.file.strip_prefix("/system") == Some(path)).collect();
            let last = here.iter().map(|p| p.offset / BS).max().unwrap();
            let mut all: Vec<u32> = (0..last as u32 + 3).map(|i| 300_000 + 1000 * number(path) + i).collect();
            for p in &here {
                all[p.offset / BS] = p.block + shift;
            }
            for b in &all {
                d.entry(slot.first() + b).or_insert(noise(*b));
            }
            for p in &here {
                let page = d[&(slot.first() + p.block)];
                d.insert(slot.first() + p.block + shift, page);
            }
            files.insert(path.to_string(), all.clone());
            (0x81ED, all)
        };
        let mut map = extents(&blocks, 4);
        if map.len() > 60 {
            let b = take();
            let mut p = [0; BS];
            put(&mut p, 0, &extents(&blocks, 340));
            pages.insert(b, p);
            map = [0xF30A_u16, 1, 4, 1, 0, 0, 0, 0].iter().flat_map(|x| x.to_le_bytes()).chain(b.to_le_bytes()).chain([0; 4]).collect();
        }
        let i = (number(path) as usize - 1) * 256;
        let p = pages.get_mut(&table[0]).unwrap();
        put(p, i, &mode.to_le_bytes());
        put(p, i + 4, &(blocks.len() as u32 * BS as u32 - 5).to_le_bytes());
        put(p, i + 32, &0x8_0000u32.to_le_bytes());
        put(p, i + 40, &map);
    }
    // A wrong guess must not hurt, so what is there is not empty.
    for b in likely {
        d.entry(slot.first() + b).or_insert(noise(b ^ 77));
    }
    d.extend(pages.into_iter().map(|(b, p)| (slot.first() + b, p)));
    d.entry(slot.first() + BUILD_PROP[1]).or_insert([b'\n'; BS]);
    Made { files, own }
}

fn release(d: &mut Disk, slot: Slot) {
    let page = d.get_mut(&(slot.first() + BUILD_PROP[0])).unwrap();
    let at = page.windows(13).position(|w| w == b"0.98.35/A4C.2").unwrap();
    put(page, at, b"0.98.36/A4D.2");
}

/// Nobody else's patched block may lie in the way of a shifted one.
const SHIFT: u32 = 20_000;

/// One release that differs in every way that matters.
fn other(slot: Slot) -> (Table, Disk, Made) {
    let (t, mut d) = invented();
    let m = file_system(&t, &mut d, slot, false, SHIFT, BUILD_PROP);
    d.insert(NOTES, notes(&d, slot, 2));
    release(&mut d, slot);
    let mxs = t.0.iter().find(|p| p.name == "MXS-1").unwrap();
    let nat = t.0.iter().find(|p| p.name == "NAT-3").unwrap();
    // Behind the changed pieces: near. In one of them: another content.
    let near = (0..BS).find(|i| nat.units.iter().all(|u| !(u.at..u.at + 16).contains(i))).unwrap();
    d.get_mut(&(slot.first() + nat.block + SHIFT)).unwrap()[near] ^= 1;
    d.get_mut(&(slot.first() + mxs.block + SHIFT)).unwrap()[mxs.units[0].at] ^= 1;
    (t, d, m)
}

#[test]
fn the_same_release_needs_one_way_in() {

    let (t, mut d) = invented();
    let m = file_system(&t, &mut d, Slot::A, true, 0, BUILD_PROP);
    let b = Bench::new("collect-same", t, d.clone());
    let c = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap().remove(0);
    assert_eq!(c.missing, None);
    {
        let f = b.fake.borrow();
        assert_eq!((f.sessions, f.ways, f.buttons, f.changes), (2, 1, 1, 0));
        assert!(f.disk == d);
    }
    let found = collect::find(&b.table, &c.blocks);
    assert!(found.need.is_empty() && found.fits.len() == 12 && found.fits.iter().all(|f| f.1 == Fit::Same), "{}", c.text);
    // The program files that fit stay where they are, apart from the blocks that were compared.
    let patched: BTreeSet<u32> = b.table.0.iter().map(|p| p.block).collect();
    for x in m.files.values().flatten().filter(|x| !patched.contains(x)) {
        assert!(!c.blocks.contains_key(x));
    }
    assert!(c.text.contains("release   ml/phaedra_full/phaedra:0.98.35") && !c.text.contains("kernel"), "{}", c.text);
    // What it says about the same release is the built-in table.
    let draft = Table::parse(&collect::draft(&b.table, &c.blocks)).unwrap();
    assert_eq!(draft.0.len(), 12);
    for p in &draft.0 {
        let known = b.table.0.iter().find(|k| k.name == p.name).unwrap();
        assert_eq!((p.block, p.offset, &p.old_sha, &p.new_sha, p.parity_block, p.parity_at, &p.what), (known.block, known.offset, &known.old_sha, &known.new_sha, known.parity_block, known.parity_at, &known.what));
    }
}

#[test]
fn another_release_is_found_wherever_it_lies() {
    for slot in [Slot::A, Slot::B] {
        let (t, d, m) = other(slot);
        let b = Bench::new(&format!("collect-other-{slot:?}"), t, d.clone());
        // A block that somebody asked for, behind what is looked at anyway.
        let more = 50_059;
        b.fake.borrow_mut().disk.insert(slot.first() + more, noise(9));
        let c = b.with(&mut Person::default(), |e| e.collect(&[more])).unwrap().remove(0);
        assert_eq!(c.missing, None);
        assert_eq!(c.blocks[&more], noise(9));
        assert_eq!(b.fake.borrow().changes, 0);
        let found = collect::find(&b.table, &c.blocks);
        for (name, f) in &found.fits {
            let p = b.table.0.iter().find(|p| p.name == *name).unwrap();
            let at = p.block + SHIFT;
            assert_eq!(*f, match name.as_str() {
                "MXS-1" => Fit::Other(at),
                "NAT-3" => Fit::Near(at),
                _ => Fit::Moved(at),
            }, "{name}");
        }
        // Whole files only where somebody has to read the program.
        for (path, blocks) in &m.files {
            let odd = ["MXS-1", "NAT-3"].iter().any(|n| b.table.0.iter().any(|p| p.name == *n && p.file.ends_with(path.as_str())));
            assert_eq!(blocks.iter().all(|x| c.blocks.contains_key(x)), odd || blocks.len() == 1, "{path}");
        }
        assert!(m.own.iter().all(|x| c.blocks.contains_key(x) || *x == m.own[3]));
        assert!(c.text.contains("0.98.36/A4D") && c.text.contains("10 of 12 changes") && c.text.contains("kernel"), "{}", c.text);
        let draft = collect::draft(&b.table, &c.blocks);
        assert!(draft.contains("# MXS-1: has to be made anew") && draft.contains("# ROOT-3: has to be made anew"), "{draft}");
        let parsed = Table::parse(&draft).unwrap();
        for p in &parsed.0 {
            let page = c.blocks[&p.block];
            let known = b.table.0.iter().find(|k| k.name == p.name).unwrap();
            assert_eq!(p.stock(&p.patched(&page).unwrap()).unwrap(), page);
            assert_eq!(p.block, known.block + SHIFT);
        }

        // The file that is sent, and back.
        let home = b.home.join("out");
        let one = c.save(&b.table, &home).unwrap();
        let two = c.save(&b.table, &home).unwrap();
        assert!(one.ends_with("phydre-files-0.98.36-A4D.220708.01.zip") && two != one, "{one:?}");
        assert!(collect::open(&one).unwrap() == c.blocks);
        let all = fs::read(&one).unwrap();
        assert!(!all.windows(12).any(|w| w == b"G0000M000000"), "no serial number goes out");
        // The signed table of one headset stays there.
        assert!(c.blocks.keys().all(|b| *b < table::IDENTITY && *b < 2_064_384));
        let image = home.join("system.img");
        collect::image(&c.blocks, &image).unwrap();
        assert!(collect::image(&c.blocks, &image).is_err(), "nothing is written over");
        let mut f = fs::File::open(&image).unwrap();
        let mut page = [0; BS];
        f.seek(SeekFrom::Start(more as u64 * BS as u64)).unwrap();
        std::io::Read::read_exact(&mut f, &mut page).unwrap();
        assert_eq!(page, noise(9));
        assert_eq!(f.metadata().unwrap().len(), 8 << 30);
    }
}

#[test]
fn no_trouble_changes_what_is_collected() {
    let (t, d, _) = other(Slot::A);
    let b = Bench::new("collect-clean", t.clone(), d.clone());
    let clean = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap().remove(0);
    let sessions = b.fake.borrow().sessions;
    assert!(sessions > 3);
    for n in 0..sessions {
        for trouble in [Trouble::Miss, Trouble::Started, Trouble::Unseen, Trouble::Lost, Trouble::Closed, Trouble::Damaged, Trouble::Stays] {
            let b = Bench::new("collect-trouble", t.clone(), d.clone());
            b.fake.borrow_mut().trouble = vec![(n, trouble)];
            let c = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap_or_else(|e| panic!("{n} {trouble:?}: {e}")).remove(0);
            assert!(c.missing.is_none() && c.blocks == clean.blocks, "{n} {trouble:?}");
            assert!(b.fake.borrow().disk == d);
        }
    }
    // If it never works again, what is there is still worth something.
    let b = Bench::new("collect-part", t.clone(), d.clone());
    b.fake.borrow_mut().trouble = (1..40).map(|n| (n, Trouble::Miss)).collect();
    let c = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap().remove(0);
    assert!(c.missing.is_some() && c.text.contains("NOT COMPLETE") && c.text.contains("not read yet"), "{}", c.text);
    // Somebody who stops gets no file.
    let b = Bench::new("collect-stop", t, d);
    assert_eq!(b.with(&mut Person { leaves: true, ..Person::default() }, |e| e.collect(&[])).err().unwrap(), STOPPED);
}

/// Another layout, no readable release: refused for an unlock, but that is what this is for.
#[test]
fn a_refused_headset_can_be_read() {
    let (t, mut d, _) = other(Slot::A);
    d.get_mut(&(Slot::A.first() + table::IDENTITY)).unwrap()[300] ^= 1;
    d.insert(Slot::A.first() + BUILD_PROP[0], [0; BS]);
    let b = Bench::new("collect-refused", t, d.clone());
    assert!(b.with(&mut Person::default(), |e| e.look().is_err()));
    b.fake.borrow_mut().waits = 0;
    let c = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap().remove(0);
    assert!(c.missing.is_none() && c.text.contains("release   not found"), "{}", c.text);
    assert!(b.fake.borrow().disk == d);
    // Nor is a file system needed: then the usual places are compared.
    d.insert(Slot::A.first(), [0; BS]);
    let b = Bench::new("collect-nothing", b.table.clone(), d);
    let c = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap().remove(0);
    assert!(c.missing.is_none() && c.text.contains("no file system that this program knows"), "{}", c.text);
    assert!(BUILD_PROP.iter().all(|b| c.blocks.contains_key(b)));
}

/// Whatever lies on the headset or in a file from somebody else: no panic, no endless reading.
#[test]
fn damaged_blocks_are_no_danger() {
    let (t, d, m) = other(Slot::A);
    let at = |d: &Disk, b: u32| d.get(&(Slot::A.first() + b)).copied().unwrap_or(noise(b));
    let mut x = 1u32;
    let mut next = || {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as usize
    };
    for round in 0..if cfg!(debug_assertions) { 60 } else { 2000 } {
        let mut d = d.clone();
        for _ in 0..1 + round % 4 {
            let b = m.own[next() % m.own.len()];
            let page = d.entry(Slot::A.first() + b).or_insert([0; BS]);
            // Where something stands: small numbers near the beginnings matter most.
            let used: Vec<usize> = (0..BS).filter(|i| page[*i] != 0).collect();
            let i = if used.is_empty() { next() % BS } else { used[next() % used.len()] };
            page[i] = [0, 0xFF, 1, next() as u8][next() % 4];
        }
        let mut have = Blocks::new();
        let mut rounds = 0;
        loop {
            let need = collect::find(&t, &have).need;
            if need.is_empty() {
                break;
            }
            rounds += 1;
            assert!(rounds < 60 && have.len() < 8000);
            have.extend(need.iter().map(|b| (*b, at(&d, *b))));
        }
        collect::report(&t, &have);
        let _ = Table::parse(&collect::draft(&t, &have));
        Collection::new(&t, &have, &[], "A", None, None).bytes().unwrap();
    }
    let dir = std::env::temp_dir().join(format!("phydre-{}-collect-files", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    for (i, bad) in [&b""[..], b"PK\x05\x06", &[0; 5000]].iter().enumerate() {
        let f = dir.join(i.to_string());
        fs::write(&f, bad).unwrap();
        assert!(collect::open(&f).is_err());
    }
    fs::remove_dir_all(dir).unwrap();
}

/// As on Mrvrman's headset (issue #7): system B, 59 bytes of white space before the sum, the release name
/// elsewhere, and no block that 0.98.35 has.
fn nothing_in_common() -> (Table, Disk) {
    let (t, mut d) = invented();
    let prop = [60_000, 60_001];
    let name = d[&(Slot::B.first() + BUILD_PROP[0])];
    for (b, p) in prop.iter().zip([name, [b'\n'; BS]]) {
        d.insert(Slot::B.first() + b, p);
    }
    for b in BUILD_PROP {
        d.insert(Slot::B.first() + b, noise(b ^ 5));
    }
    file_system(&t, &mut d, Slot::B, false, SHIFT, prop);
    for p in t.0.iter().filter(|p| p.group != "old") {
        for b in [p.block, p.block + SHIFT] {
            let page = d.get_mut(&(Slot::B.first() + b)).unwrap();
            p.units.iter().for_each(|u| page[u.at] ^= 0x11);
        }
    }
    d.insert(NOTES, blanks(&notes(&d, Slot::B, 2), &[b'\n'; 59]));
    // System A is whole, too, and nobody must take it for the one that runs.
    for b in collect::likely() {
        d.entry(Slot::A.first() + b).or_insert([0; BS]);
    }
    (t, d)
}

/// Puts these before the sum.
fn blanks(p: &Page, white: &[u8]) -> Page {
    let tag = b"verity_lastsig_system 32\n";
    let at = p.windows(tag.len()).position(|w| w == tag).unwrap() + tag.len();
    let mut v = [&p[..at], white, &p[at..]].concat();
    v.truncate(BS);
    v.try_into().unwrap()
}

#[test]
fn white_space_in_the_notes_does_not_lead_to_the_wrong_system() {
    let (t, d) = nothing_in_common();
    let b = Bench::new("collect-white", t, d.clone());
    let all = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap();
    assert_eq!(all.len(), 1);
    let c = &all[0];
    assert!(c.missing.is_none() && c.text.contains("system    B, the one that the headset starts") && c.text.contains("release   ml/phaedra_full"), "{}", c.text);
    assert!(c.text.contains("0 of 12 changes"), "{}", c.text);
    assert!(c.blocks.iter().all(|(n, p)| d[&(Slot::B.first() + n)] == *p));
    assert!(b.fake.borrow().disk == d);
}

#[test]
fn a_signature_that_slips_still_names_its_system() {
    let (t, mut d) = nothing_in_common();
    let id = Slot::B.first() + table::IDENTITY;
    let sum = loop {
        let page = d.get_mut(&id).unwrap();
        let n = u32::from_le_bytes(page[8..12].try_into().unwrap()).wrapping_add(1);
        page[8..12].copy_from_slice(&n.to_le_bytes());
        let sum = sha_raw(&page[8..264]);
        if sum[0] == b'\n' && !sum[1].is_ascii_whitespace() && sum[1] != 11 {
            break sum;
        }
    };
    let mut lumin = boot_notes::Lumin::new();
    for _ in 0..3 {
        lumin.start(&sum, &[b'v'; 32]);
    }
    d.insert(NOTES, lumin.page());
    let b = Bench::new("collect-slips", t, d);
    assert!(b.with(&mut Person::default(), |e| e.look().err().unwrap()).contains(crate::capture::SLIPS));
    b.fake.borrow_mut().waits = 0;
    let all = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap();
    assert!(all.len() == 1 && all[0].text.contains("system    B, the one that the headset starts"), "{}", all[0].text);
}

#[test]
fn without_notes_both_systems_are_read_and_called_a_guess() {
    let (t, mut d) = nothing_in_common();
    d.insert(NOTES, [0; BS]);
    let b = Bench::new("collect-both", t.clone(), d.clone());
    let all = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap();
    assert!(all.len() == 2 && all.iter().all(|c| c.missing.is_none() && c.text.contains("A GUESS")));
    for (c, slot) in all.iter().zip([Slot::A, Slot::B]) {
        assert!(c.blocks.iter().all(|(n, p)| d[&(slot.first() + n)] == *p), "{slot:?}");
    }
    let said = collect::save(&all, &t, &b.home.join("out")).unwrap();
    assert!(said.contains("-system-a.zip") && said.contains("-system-b.zip") && said.contains("both files"), "{said}");
    assert!(b.fake.borrow().disk == d);
    // Only one of them is a system at all.
    d.insert(Slot::A.first() + table::IDENTITY, [0; BS]);
    let b = Bench::new("collect-only-b", t, d);
    let all = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap();
    assert!(all.len() == 1 && all[0].text.contains("system    B, A GUESS"), "{}", all[0].text);
}

/// Names that another key made. Somebody who has it needs the tables behind them.
#[test]
fn unknown_names_bring_their_tables() {
    let (t, mut d, m) = other(Slot::A);
    let (names, _) = collect::names();
    for b in &m.own {
        let page = d.get_mut(&(Slot::A.first() + b)).unwrap();
        for name in names.iter().filter(|n| n.0.matches('/').count() > 1).map(|n| n.1) {
            while let Some(at) = page.windows(name.len()).position(|w| w == &name[..]) {
                page[at] ^= 0x80;
            }
        }
    }
    let b = Bench::new("collect-names", t, d);
    let c = b.with(&mut Person::default(), |e| e.collect(&[])).unwrap().remove(0);
    assert!(c.missing.is_none() && c.text.contains("its name is encrypted in another way") && c.text.contains("0.98.36"), "{}", c.text);
    assert!(c.blocks.contains_key(&m.own[2]), "the table of files");
}

#[test]
fn block_numbers_from_somebody() {
    assert_eq!(collect::asked(&[]).unwrap(), []);
    assert_eq!(collect::asked(&["7", "5-6", "6-8"]).unwrap(), [5, 6, 7, 8]);
    for bad in ["", "-", "x", "8-7", "2064384", "0-600", "-5", "1-2-3", "0-4294967295"] {
        assert!(collect::asked(&[bad]).is_err(), "{bad}");
    }
    assert_eq!(collect::asked(&["0-599"]).unwrap().len(), collect::MOST_ASKED);
    assert!(collect::asked(&["0-599", "700"]).is_err());
}

/// ML1_IMAGE=<image of a system partition>, ML1_COLLECTED=<folder for the file>. Never part of this repository.
#[test]
fn from_a_real_image() {
    let Some(image) = std::env::var_os("ML1_IMAGE") else { return eprintln!("skipped: ML1_IMAGE is not set") };
    let mut f = fs::File::open(image).unwrap();
    let t = Table::load();
    let mut have = Blocks::new();
    let mut want = t.read_list();
    want.extend(collect::likely());
    let mut jobs = vec![];
    let renamed = std::env::var_os("ML1_RENAMED").is_some();
    while !want.is_empty() {
        jobs.push(want.len());
        for b in want {
            let mut p = [0; BS];
            f.seek(SeekFrom::Start(b as u64 * BS as u64)).unwrap();
            std::io::Read::read_exact(&mut f, &mut p).unwrap();
            // As if another key had made the names.
            for name in collect::names().0.iter().filter(|n| renamed && n.0.matches('/').count() > 1).map(|n| n.1) {
                while let Some(at) = p.windows(name.len()).position(|w| w == &name[..]) {
                    p[at] ^= 0x80;
                }
            }
            have.insert(b, p);
        }
        want = collect::find(&t, &have).need;
    }
    let c = Collection::new(&t, &have, &[], "A", None, None);
    eprintln!("asked for {jobs:?}\n{}\n{}", c.text, collect::draft(&t, &have));
    if let Some(to) = std::env::var_os("ML1_COLLECTED") {
        eprintln!("{}", c.save(&t, &PathBuf::from(to)).unwrap().display());
    }
}
