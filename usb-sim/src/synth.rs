//! A made-up system partition, so that the whole unlock can run without a byte of anybody's firmware.
//!
//! The table is the real one: the same places, the same 16-byte pieces before and after, the same
//! check bytes. Only the SHA-256 sums differ, because the rest of each block is noise here. So the
//! released program refuses these blocks, and only `phydre-sim-harness` changes them.
use chip_sim::{partition_table, PARTITIONS};
use phydre_unlock::{
    capture::{Slot, NOTES},
    sha, sha_raw,
    table::{Table, BUILD_PROP, IDENTITY},
    Page, BS,
};
use std::collections::BTreeMap;

pub const RELEASE: &str = "ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys";
/// Of the signed table, as the program expects it. It is the same on every headset.
const SALT: &str = "aee087a5be3b982978c923f566a94613496b417f2af592639bc80d141e34dfe7";

/// What the imitation headset holds.
#[derive(Clone, Debug)]
pub struct Setup {
    /// The system partition that started last.
    pub active: Slot,
    /// `None`: the release name is not where the program looks for it.
    pub release: Option<String>,
}

impl Default for Setup {
    fn default() -> Setup {
        Setup { active: Slot::A, release: Some(RELEASE.into()) }
    }
}

impl Setup {
    /// SLOT=a|b, RELEASE=the full name, NO_BUILD_PROP=1.
    pub fn from_env() -> Setup {
        let active = match std::env::var("SLOT").as_deref() {
            Ok("b") => Slot::B,
            Ok("a") | Err(_) => Slot::A,
            Ok(other) => panic!("SLOT={other} is neither a nor b"),
        };
        let release = std::env::var("RELEASE").unwrap_or(RELEASE.into());
        Setup { active, release: (!crate::on("NO_BUILD_PROP")).then_some(release) }
    }
}

/// The same bytes for the same number on every computer (xorshift).
fn noise(seed: u32) -> Page {
    let mut x = seed.wrapping_mul(2_654_435_761) | 1;
    std::array::from_fn(|_| {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        (x >> 8) as u8
    })
}

/// The real table with the sums of the made-up blocks, and all blocks that a read asks for, by their
/// number in the partition. IDENTITY and BUILD_PROP are still noise.
fn build() -> (Table, BTreeMap<u32, Page>) {
    let mut table = Table::load();
    let mut pages: BTreeMap<u32, Page> = table.read_list().into_iter().map(|b| (b, noise(b))).collect();
    for p in &mut table.0 {
        let page = pages.get_mut(&p.block).expect("the read list has every block of the table");
        p.units.iter().for_each(|u| page[u.at..u.at + 16].copy_from_slice(&u.old));
        p.old_sha = sha(page);
        let mut new = *page;
        p.units.iter().for_each(|u| new[u.at..u.at + 16].copy_from_slice(&u.new));
        p.new_sha = sha(&new);
        if let Some(usual) = p.usual {
            pages.get_mut(&p.parity_block).expect("and every check byte")[p.parity_at..p.parity_at + 2].copy_from_slice(&usual);
        }
    }
    (table, pages)
}

/// The table that fits the made-up blocks.
pub fn table() -> Table {
    build().0
}

/// The signed table of a system partition. Its signature is noise, and another one in each partition:
/// the start-up program's notes name the partition by it.
fn identity(slot: Slot) -> Page {
    let mut p = noise(slot.first() + IDENTITY);
    p[..4].copy_from_slice(&[0x01, 0xB0, 0x01, 0xB0]);
    let text = format!("1 /dev/a /dev/a 4096 4096 2064436 2064436 sha256 {} {SALT}", "0".repeat(64));
    p[264..268].copy_from_slice(&(text.len() as u32).to_le_bytes());
    p[268..268 + text.len()].copy_from_slice(text.as_bytes());
    p
}

fn build_prop(release: &str) -> Page {
    let text = format!("\nro.product.model=Imitation\nro.build.fingerprint={release}\n");
    let mut p = [b'\n'; BS];
    p[64..64 + text.len()].copy_from_slice(text.as_bytes());
    p
}

/// The start-up program's notes: `active` started last, and a changed block means a restart.
fn notes(active: &Page) -> Page {
    let last = sha_raw(&active[8..264]);
    let state: Vec<u8> = [0x83C0_AE9Du32, 1, 2].iter().flat_map(|w| w.to_le_bytes()).collect();
    let mut v = 0x0156_4C54u32.to_le_bytes().to_vec();
    for (tag, value) in [("verity_lastsig_system", &last[..]), ("verity_state_system", &state), ("verity_state_vendor", &state)] {
        v.extend(format!("{tag} {}\n", value.len()).bytes());
        v.extend(value);
    }
    v.resize(BS, 0);
    v.try_into().expect("one page")
}

/// A disk as the storage program finds it: the list of partitions, both systems and the notes.
pub fn disk(setup: &Setup) -> BTreeMap<u32, Page> {
    let (_, pages) = build();
    let mut disk = partition_table(&PARTITIONS);
    for slot in [Slot::A, Slot::B] {
        disk.extend(pages.iter().map(|(b, p)| (slot.first() + b, *p)));
        disk.insert(slot.first() + IDENTITY, identity(slot));
        if let Some(r) = &setup.release {
            disk.insert(slot.first() + BUILD_PROP[0], build_prop(r));
        }
    }
    disk.insert(NOTES, notes(&identity(setup.active)));
    disk
}

#[cfg(test)]
mod tests {
    use super::*;
    use phydre_unlock::{capture::{verity, System}, hex, plan};

    /// In the form of `data/patches-0.98.35.txt`, because only `Table::parse` runs the table's own checks.
    fn text(t: &Table) -> String {
        let mut out = String::new();
        for p in &t.0 {
            out += &format!("patch {} {} {}\nfile {} 0\nblock {} {} {}\n", p.name, p.group, p.what, p.file, p.block, p.old_sha, p.new_sha);
            for u in &p.units {
                out += &format!("unit {:#x} {} {}\n", u.at, hex::to(&u.old), hex::to(&u.new));
            }
            out += &format!("parity {} {:#x} {}\n", p.parity_block, p.parity_at, p.usual.map_or("-".into(), |u| hex::to(&u)));
        }
        out
    }

    fn system(disk: &BTreeMap<u32, Page>, slot: Slot) -> System {
        System { slot, blocks: Table::load().read_list().into_iter().map(|b| (b, disk[&(slot.first() + b)])).collect() }
    }

    #[test]
    fn synthetic_table_differs_only_in_hashes() {
        let (real, made) = (Table::load(), table());
        assert_eq!(real.0.len(), made.0.len());
        for (r, m) in real.0.iter().zip(&made.0) {
            assert_eq!((&r.name, &r.group, &r.what, &r.file), (&m.name, &m.group, &m.what, &m.file));
            assert_eq!((r.block, r.parity_block, r.parity_at, r.usual), (m.block, m.parity_block, m.parity_at, m.usual), "{}", r.name);
            let units = |p: &phydre_unlock::table::Patch| p.units.iter().map(|u| (u.at, u.old, u.new)).collect::<Vec<_>>();
            assert_eq!(units(r), units(m), "{}", r.name);
            assert!(r.old_sha != m.old_sha && r.new_sha != m.new_sha && m.old_sha != m.new_sha, "{}", r.name);
        }
        let parsed = Table::parse(&text(&made)).expect("the table's own checks");
        assert_eq!(text(&parsed), text(&made));
    }

    #[test]
    fn every_patch_goes_on_and_comes_off_again() {
        for slot in [Slot::A, Slot::B] {
            let s = system(&disk(&Setup::default()), slot);
            for p in &table().0 {
                let new = p.patched(&s.blocks[&p.block]).unwrap();
                assert_eq!(p.stock(&new).unwrap(), s.blocks[&p.block]);
                assert_eq!(plan::state(&s, p, &plan::Kept::new()).unwrap(), plan::State::Stock);
            }
            // The released program knows none of these blocks.
            assert_eq!(plan::strangers(&s, &Table::load()).len(), Table::load().0.len());
        }
    }

    #[test]
    fn the_program_understands_the_disk() {
        for active in [Slot::A, Slot::B] {
            let d = disk(&Setup { active, ..Default::default() });
            let v = verity(&d[&NOTES]).unwrap();
            assert_eq!(v.mode, 2);
            for slot in [Slot::A, Slot::B] {
                let s = system(&d, slot);
                s.check().unwrap();
                assert_eq!(s.runs(&v), slot == active);
                assert_eq!((s.release().as_deref(), s.model().as_deref()), (Some(RELEASE), Some("Imitation")));
            }
        }
        let other = |release: Option<&str>| system(&disk(&Setup { release: release.map(Into::into), ..Default::default() }), Slot::A);
        assert_eq!(other(Some("a/b/c:1/2")).release().as_deref(), Some("a/b/c:1/2"));
        assert_eq!(other(None).release(), None);
        other(None).check().unwrap();
    }
}
