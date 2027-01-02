//! Start-up notes with white space where a value begins, against an imitation of what Lumin does with them.
use super::{everything, invented, notes, Bench, Disk, Person};
use crate::{
    capture::{verity, Slot, System, Verity, NOTES, SLIPS},
    engine::Goal,
    plan::Plan,
    sha_raw,
    table::IDENTITY,
    Page, BS,
};

const MAGIC: [u8; 4] = 0x0156_4C54u32.to_le_bytes();
const WHITE: [u8; 6] = [9, 10, 11, 12, 13, 32];

fn white(b: u8) -> bool {
    WHITE.contains(&b)
}

fn state(mode: u32) -> Vec<u8> {
    [0x83C0_AE9D, 1, mode].iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The notes as `init` of 0.98.35 treats them (functions at 0x2581d0, 0x2598b0 and 0x2599f0 of the program
/// in its start-up image): `fscanf("%63s %u\n")` to find a value, `fprintf("%s %u\n")` and `"eod 0\n"` to add one.
pub(super) struct Lumin(Vec<u8>);

impl Lumin {
    /// A partition that was never used, or one that begins like this.
    fn with(page: &Page) -> Lumin {
        let mut v = page.to_vec();
        v.resize(3 * BS, 0);
        Lumin(v)
    }
    pub(super) fn new() -> Lumin {
        let mut p = [0; BS];
        p[..4].copy_from_slice(&MAGIC);
        Lumin::with(&p)
    }
    pub(super) fn page(&self) -> Page {
        self.0[..BS].try_into().unwrap()
    }
    fn skip(&self, mut p: usize) -> usize {
        while self.0.get(p).is_some_and(|b| white(*b)) {
            p += 1;
        }
        p
    }

    /// Where the value is, and whether it was there before.
    fn find(&mut self, want: &str, size: usize) -> (usize, bool) {
        let mut start = 4;
        loop {
            let a = self.skip(start);
            let mut b = a;
            while b - a < 63 && self.0.get(b).is_some_and(|x| !white(*x)) {
                b += 1;
            }
            // C compares up to the first zero.
            let tag = self.0[a..b].split(|x| *x == 0).next().unwrap().to_vec();
            let mut d = self.skip(b);
            d += usize::from(self.0.get(d) == Some(&b'+'));
            let digits = self.0[d..].iter().take_while(|x| x.is_ascii_digit()).count();
            if a == b || digits == 0 || tag == b"eod" {
                break;
            }
            let len = std::str::from_utf8(&self.0[d..d + digits]).unwrap().parse::<usize>().unwrap();
            let at = self.skip(d + digits);
            if tag == want.as_bytes() && len == size {
                return (at, true);
            }
            start = at + len;
        }
        let head = format!("{want} {size}\n").into_bytes();
        let at = start + head.len();
        self.0[start..at].copy_from_slice(&head);
        self.0[at + size..at + size + 6].copy_from_slice(b"eod 0\n");
        (at, false)
    }

    /// One start of the headset. The mode that the system and the vendor partition get.
    pub(super) fn start(&mut self, system: &[u8; 32], vendor: &[u8; 32]) -> [u32; 2] {
        [("system", system), ("vendor", vendor)].map(|(name, sum)| {
            let (s, _) = self.find(&format!("verity_state_{name}"), 12);
            let (l, _) = self.find(&format!("verity_lastsig_{name}"), 32);
            let known = self.0[l..l + 32] == sum[..];
            self.0[l..l + 32].copy_from_slice(sum);
            if !known || self.0[s..s + 4] != state(2)[..4] {
                self.0[s..s + 12].copy_from_slice(&state(2));
            }
            self.0[s + 8] as u32
        })
    }
}

/// Invented sums of signatures. `first`: how they begin.
fn sum(first: &[u8], seed: u8) -> [u8; 32] {
    let mut s = sha_raw(&[seed]);
    s[0] = b'x';
    s[..first.len()].copy_from_slice(first);
    s[first.len()] |= 0x80;
    s
}

/// An entry, with white space before its value.
fn entry(tag: &str, blanks: &[u8], value: &[u8]) -> Vec<u8> {
    [format!("{tag} {}\n", value.len()).as_bytes(), blanks, value].concat()
}

fn page(entries: &[Vec<u8>]) -> Page {
    let mut v = [&MAGIC[..], &entries.concat(), b"eod 0\n"].concat();
    v.resize(BS, 0);
    v.try_into().unwrap()
}

fn no(p: &Page) -> String {
    verity(p).err().expect("must be refused")
}

/// What `judge` and `Plan::job` ask for, without a whole system.
fn proven(v: &Verity, sum: &[u8; 32]) -> bool {
    v.last == *sum
}

/// Writes the mode as the unlock does, and starts the headset a few times.
fn stays_allowed(v: &Verity, system: &[u8; 32], vendor: &[u8; 32]) -> bool {
    let after = v.with_mode(1);
    let changed: Vec<usize> = (0..BS).filter(|&i| after[i] != v.page[i]).collect();
    assert_eq!(changed, if v.mode == 1 { vec![] } else { vec![v.mode_at] }, "one byte");
    let mut l = Lumin::with(&after);
    assert_eq!(l.find("verity_state_system", 12), (v.mode_at - 8, true), "where Lumin looks");
    (0..20).all(|_| l.start(system, vendor)[0] == 1)
}

#[test]
fn usual_notes_are_where_real_headsets_have_them() {
    let (s, v) = (sum(b"", 1), sum(b"", 2));
    let mut l = Lumin::new();
    for _ in 0..3 {
        assert_eq!(l.start(&s, &v), [2, 2]);
        let n = verity(&l.page()).unwrap();
        // As in the captures: MDA + 0x4023 and + 0x4040.
        assert_eq!((n.mode, n.mode_at, n.blanks), (2, 0x23, 0));
        assert_eq!(l.page()[0x40..0x60], s);
        assert!(proven(&n, &s) && stays_allowed(&n, &s, &v));
    }
}

/// The sum itself begins with white space. Lumin writes it again and again, one place further on each
/// time, and forbids changed blocks at every start. Nothing that we write would stay.
#[test]
fn a_sum_that_begins_with_white_space_never_settles() {
    for first in WHITE.iter().map(|b| vec![*b]).chain([vec![b' ', b'\n'], vec![9, 9, 13]]) {
        let (s, v) = (sum(&first, 3), sum(b"", 4));
        let mut l = Lumin::new();
        for i in 0..40 {
            assert_eq!(l.start(&s, &v)[0], 2);
            let n = verity(&l.page()).unwrap();
            assert!(!proven(&n, &s), "start {i}");
            assert!(n.last.starts_with(&s[first.len()..]), "start {i}: this is how `slips` knows it");
            assert!(!stays_allowed(&n, &s, &v), "start {i}");
        }
    }
}

/// An earlier release had such a sum, the update has a usual one. The white space stays, and all is well.
#[test]
fn white_space_left_by_an_earlier_release_is_passed() {
    for (first, starts) in [(&b" "[..], 2), (b"\n", 5), (b"\x0b", 60), (b" \t", 30)] {
        let (old, new, v) = (sum(first, 5), sum(b"", 6), sum(b"", 7));
        let mut l = Lumin::new();
        for _ in 0..starts {
            l.start(&old, &v);
        }
        for i in 0..4 {
            l.start(&new, &v);
            let n = verity(&l.page()).unwrap();
            assert!(n.blanks >= starts - 1, "{} after {starts}", n.blanks);
            assert_eq!(n.mode_at, 0x23, "the place to write never moved");
            assert!(proven(&n, &new) && stays_allowed(&n, &new, &v), "start {i}");
        }
    }
}

/// The same for the vendor partition. That comes after both notes of the system and cannot move them.
#[test]
fn white_space_in_the_notes_of_the_vendor_partition_does_no_harm() {
    let (s, v) = (sum(b"", 8), sum(b" ", 9));
    let mut l = Lumin::new();
    for _ in 0..40 {
        l.start(&s, &v);
        let n = verity(&l.page()).unwrap();
        assert!(n.mode_at == 0x23 && n.blanks == 0);
        assert!(proven(&n, &s) && stays_allowed(&n, &s, &v));
    }
}

#[test]
fn white_space_anywhere_else_is_refused() {
    let s = sum(b"", 10);
    let (st, last) = (|b: &[u8]| entry("verity_state_system", b, &state(2)), |b: &[u8]| entry("verity_lastsig_system", b, &s));
    for b in WHITE {
        for many in [1, 2, 7] {
            let b = vec![b; many];
            let n = verity(&page(&[st(b""), last(&b)])).unwrap();
            assert_eq!((n.blanks, n.last, n.mode_at), (many, s, 0x23));
            assert!(no(&page(&[st(&b), last(b"")])).contains("reliably"), "before the state");
            assert!(no(&page(&[last(&b), st(&b)])).contains("reliably"), "before both");
            assert!(no(&page(&[entry("other", &b, b"12345"), st(b""), last(b"")])).contains("reliably"), "before another one in front");
            assert!(no(&page(&[st(b""), entry("other", &b, b"12345"), last(b"")])).contains("reliably"), "and between them");
        }
    }
    // Both orders are read alike.
    let n = verity(&page(&[last(b"\n "), st(b"")])).unwrap();
    assert_eq!((n.blanks, n.last, n.mode), (2, s, 2));
}

#[test]
fn malformed_notes_are_refused() {
    let s = sum(b"", 11);
    let (st, last) = (entry("verity_state_system", b"", &state(2)), entry("verity_lastsig_system", b"", &s));
    let good = page(&[st.clone(), last.clone()]);
    assert!(verity(&good).is_ok());
    let twice = "has not written";
    assert!(no(&page(&[st.clone(), st.clone(), last.clone()])).contains(twice));
    assert!(no(&page(&[st.clone(), last.clone(), st.clone()])).contains(twice));
    assert!(no(&page(&[st.clone(), last.clone(), last.clone()])).contains(twice));
    assert!(no(&page(&[st.clone()])).contains(twice) && no(&page(&[last.clone()])).contains(twice));
    assert!(no(&page(&[])).contains(twice) && no(&[0; BS]).contains(twice));
    assert!(no(&page(&[st.clone(), b"eod 0\n".to_vec(), last.clone()])).contains(twice), "nothing counts after the end");
    // Lumin reads these two differently from how they look.
    assert!(no(&page(&[st.clone(), b"a\xC2\x85 3\nabc".to_vec(), last.clone()])).contains(twice));
    assert!(no(&page(&[st.clone(), [&b"a".repeat(64)[..], b" 3\nabc"].concat(), last.clone()])).contains(twice));
    for (at, x) in [(0x1b, 1), (0x1f, 1), (0x23, 1), (0x24, 1), (0x26, 1)] {
        let mut p = good;
        p[at] ^= x;
        assert!(no(&p).contains("unknown format"), "{at:#x}");
    }
    let long = |n: &str| page(&[st.clone(), format!("other {n}\n").into_bytes()]);
    for n in ["4097", "4060", "99999999", "18446744073709551615"] {
        assert!(no(&long(n)).contains("damaged"), "{n}");
    }
    assert!(no(&long("18446744073709551616")).contains(twice));
    // White space up to the very end: no panic, nothing behind the block is read.
    let mut p = good;
    p[0x40..].fill(b' ');
    assert!(no(&p).contains("damaged"));
}

/// Values that end with the block, and one byte later.
#[test]
fn values_at_the_end_of_the_block() {
    let s = sum(b"", 12);
    for (state_last, blanks) in [(false, 0), (false, 1), (false, 5), (true, 0)] {
        for over in [0, 1] {
            let mut v = MAGIC.to_vec();
            let st = entry("verity_state_system", b"", &state(2));
            let last = entry("verity_lastsig_system", &vec![b' '; blanks], &s);
            let (a, b) = if state_last { (last, st) } else { (st, last) };
            v.extend(a);
            let head = "other 1234\n".len();
            let fill = BS - v.len() - b.len() - head + over;
            v.extend(format!("other {fill}\n").bytes());
            assert!(fill >= 1000);
            v.resize(v.len() + fill, b'z');
            v.extend(b);
            assert_eq!(v.len(), BS + over);
            v.truncate(BS);
            let r = verity(&v.try_into().unwrap());
            if over == 1 {
                assert!(r.err().unwrap().contains("damaged"));
            } else {
                let n = r.unwrap();
                assert!(proven(&n, &s) && n.blanks == blanks);
                assert_eq!(n.mode_at, if state_last { BS - 4 } else { 0x23 });
                assert_eq!(n.with_mode(1)[n.mode_at..n.mode_at + 4], [1, 0, 0, 0]);
            }
        }
    }
}

/// Any damage to any notes: what passes both checks is read by Lumin at the same places, and the change of
/// one byte there stays.
#[test]
fn a_write_never_lands_in_a_wrong_place() {
    let mut x = 0x2545_F491u32;
    let mut dice = |n: usize| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as usize % n
    };
    let (mut passed, mut with_blanks, mut refused) = (0, 0, 0);
    for round in 0..40_000 {
        let firsts: [&[u8]; 5] = [b"", b"", b" ", b"\n", b"\t\r"];
        let (old, s, v) = (sum(firsts[dice(5)], 20), sum(firsts[dice(5)], 21), sum(firsts[dice(5)], 22));
        let mut l = Lumin::new();
        for _ in 0..dice(5) {
            l.start(&old, &v);
        }
        for _ in 0..1 + dice(4) {
            l.start(&s, &v);
        }
        let mut p = l.page().to_vec();
        for _ in 0..dice(4) {
            let at = 4 + dice(230);
            let one = [WHITE[dice(6)], b"0129+-e\0z"[dice(9)], dice(256) as u8][dice(3)];
            match dice(3) {
                0 => p[at] = one,
                1 => p.insert(at, one),
                _ => drop(p.remove(at)),
            }
        }
        p.resize(BS, 0);
        match verity(&p.try_into().unwrap()) {
            Ok(n) if proven(&n, &s) => {
                // The unlock never touches a headset with a storage error.
                if n.mode != 0 {
                    assert!(stays_allowed(&n, &s, &v), "round {round}");
                }
                passed += 1;
                with_blanks += (n.blanks > 0) as usize;
            }
            _ => refused += 1,
        }
    }
    assert!(passed > 5000 && with_blanks > 500 && refused > 5000, "{passed} {with_blanks} {refused}");
}

/// A system whose sum begins with white space, or not, and a headset that started it so many times.
fn disk_with(slipping: bool, blanks: usize) -> (crate::table::Table, Disk) {
    let (t, mut d) = invented();
    let id = d.get_mut(&(Slot::A.first() + IDENTITY)).unwrap();
    let sum = (0u32..)
        .find_map(|i| {
            id[8..12].copy_from_slice(&i.to_le_bytes());
            let s = sha_raw(&id[8..264]);
            (white(s[0]) == slipping).then_some(s)
        })
        .unwrap();
    let mut l = Lumin::new();
    for _ in 0..blanks {
        l.start(&self::sum(b" ", 30), &self::sum(b"", 31));
    }
    l.start(&sum, &self::sum(b"", 31));
    l.start(&sum, &self::sum(b"", 31));
    d.insert(NOTES, l.page());
    (t, d)
}

#[test]
fn the_engine_unlocks_over_old_white_space_and_undoes_it() {
    let (t, d) = disk_with(false, 9);
    let b = Bench::new("blanks", t, d.clone());
    assert!(b.bring(&everything()).unwrap());
    let after = b.disk();
    let changed: Vec<usize> = (0..BS).filter(|&i| after[&NOTES][i] != d[&NOTES][i]).collect();
    assert_eq!((changed, after[&NOTES][0x23]), (vec![0x23], 1));
    let j = std::fs::read_to_string(b.home.join("G0000M000000/journal.txt")).unwrap();
    assert!(j.contains("blanks before the signature, mode 2"), "{j}");
    assert!(b.bring(&Goal::AsShipped).unwrap());
    assert!(b.disk() == d);
}

#[test]
fn the_engine_never_writes_if_lumin_cannot_keep_its_notes() {
    for blanks in [0, 1, 9] {
        let (t, d) = disk_with(true, blanks);
        let b = Bench::new(&format!("slips{blanks}"), t, d.clone());
        for goal in [everything(), Goal::Undone, Goal::AsShipped, Goal::On(vec!["pairing"])] {
            let e = b.with(&mut Person::default(), |e| {
                e.allow_untested = true;
                e.bring(&goal)
            });
            let e = e.unwrap_err();
            assert!(e.contains(SLIPS) && e.contains(crate::about::FINAL), "{e}");
            b.fake.borrow_mut().waits = 0;
        }
        assert!(b.disk() == d && b.fake.borrow().changes == 0);
    }
}

/// The last gate, whoever made the plan.
#[test]
fn no_job_without_the_proof() {
    let (t, d) = invented();
    let blocks = t.read_list().iter().map(|b| (*b, d[&(Slot::A.first() + b)])).collect();
    let system = System { slot: Slot::A, blocks };
    let plan = |p: &Page| Plan { system: system.clone(), notes: verity(p).unwrap(), mode: Some(1), writes: vec![], more: false };
    assert!(plan(&notes(&d, Slot::A, 2)).job().is_ok());
    assert!(plan(&notes(&d, Slot::B, 2)).job().err().unwrap().contains("do not belong"));
}
