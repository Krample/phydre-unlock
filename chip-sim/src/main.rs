//! chip-sim PROGRAM [IMAGE=FIRST_BLOCK ...]: runs a program and shows what it did.
use chip_sim::{partition_table, Chip, Page, PARTITIONS};
use std::{collections::BTreeMap, os::unix::fs::FileExt};

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let mut disk: BTreeMap<u32, Page> = partition_table(&PARTITIONS);
    for x in &a[1..] {
        let (file, rest) = x.split_once('=').expect("IMAGE=FIRST:BLOCK,BLOCK");
        let (first, list) = rest.split_once(':').expect("IMAGE=FIRST:BLOCK,BLOCK");
        let (first, f) = (u32::from_str_radix(first, 16).unwrap(), std::fs::File::open(file).unwrap());
        for b in list.split(',').map(|b| b.parse::<u32>().unwrap()) {
            let mut p = [0; 4096];
            f.read_exact_at(&mut p, b as u64 * 4096).unwrap();
            disk.insert(first + b, p);
        }
    }
    let mut chip = Chip::new(disk);
    let r = chip.run(&std::fs::read(&a[0]).unwrap());
    println!("finished {}, {} USB transfers, {} register writes, {:.1} s", r.finished, r.usb.len(), r.registers.len(), r.clock_us as f64 / 1e6);
    println!("disk: {:?}", r.scsi);
    for t in &r.usb {
        println!("usb {:5}: {}", t.len(), t.iter().take(200).map(|&c| if (32..127).contains(&c) || c == 10 { c as char } else { '.' }).collect::<String>());
    }
    if let Some(out) = std::env::var_os("USB_OUT") {
        std::fs::write(out, r.bytes()).unwrap();
    }
    for e in &r.errors {
        println!("ERROR {e}");
    }
}
