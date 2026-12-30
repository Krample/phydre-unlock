//! Registers, time, memory.
use core::{arch::asm, ptr::{read_volatile, write_volatile}};

const TIMER_US: u32 = 0x0c2e_0000;

pub fn get(at: u32) -> u32 {
    unsafe { read_volatile(at as *const u32) }
}
pub fn put(at: u32, v: u32) {
    unsafe { write_volatile(at as *mut u32, v) }
}
pub fn byte(at: u32) -> u8 {
    unsafe { read_volatile(at as *const u8) }
}
pub fn put_byte(at: u32, v: u8) {
    unsafe { write_volatile(at as *mut u8, v) }
}
/// Clears, then sets bits.
pub fn change(at: u32, clear: u32, set: u32) {
    put(at, get(at) & !clear | set);
}

pub fn now() -> u32 {
    get(TIMER_US)
}
pub fn sleep(us: u32) {
    let start = now();
    while now().wrapping_sub(start) < us {}
}
/// Looks every 10 us until the condition holds. False: it did not within the time.
pub fn wait(us: u32, mut good: impl FnMut() -> bool) -> bool {
    let start = now();
    while !good() {
        if now().wrapping_sub(start) > us {
            return false;
        }
        sleep(10);
    }
    true
}

/// The BootROM's memory map does not contain the storage controller and its neighbours.
/// It is switched off for each single access to them.
fn off_map<T>(f: impl FnOnce() -> T) -> T {
    let old: u32;
    unsafe { asm!("mrc p15, 0, {}, c1, c0, 0", out(reg) old) }
    let set = |v: u32| {
        if old & 1 != 0 {
            unsafe { asm!("dsb", "mcr p15, 0, {}, c1, c0, 0", "dsb", "isb", in(reg) v) }
        }
    };
    set(old & !1);
    let r = f();
    set(old);
    r
}
pub fn get_far(at: u32) -> u32 {
    off_map(|| get(at))
}
pub fn put_far(at: u32, v: u32) {
    off_map(|| put(at, v))
}
pub fn change_far(at: u32, clear: u32, set: u32) {
    let v = get_far(at);
    put_far(at, v & !clear | set);
}
