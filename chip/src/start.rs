//! From the way in to `main`, and the functions of the BootROM that we use for USB.
use crate::hw::{change, get};
use core::{arch::naked_asm, ptr::write_volatile};

/// All processor modes get the BootROM's own stack.
#[unsafe(naked)]
#[no_mangle]
#[link_section = ".text.start"]
pub unsafe extern "C" fn _start() -> ! {
    naked_asm!(
        "ldr r2, =0x0d484f24",
        "mrs r0, cpsr",
        "bic r0, r0, #0x1f",
        ".irp mode, 0x12, 0x11, 0x17, 0x1b, 0x1f, 0x13",
        "orr r1, r0, #\\mode",
        "msr cpsr_c, r1",
        "mov sp, r2",
        ".endr",
        "bl {go}",
        "b .",
        ".ltorg",
        go = sym go,
    )
}

unsafe extern "C" fn go() -> ! {
    extern "C" {
        static mut __bss_start: u8;
        static mut __bss_end: u8;
    }
    let clear = |from: usize, to: usize| {
        for p in (from..to).step_by(4) {
            write_volatile(p as *mut u32, 0);
        }
    };
    clear(&raw mut __bss_start as usize, &raw mut __bss_end as usize);
    // The BootROM's USB state, so that it can start from new.
    clear(0x0d48_1df0, 0x0d48_2f20);
    // The way in overwrote these four instructions of the BootROM's call dispatcher.
    for (i, code) in [0xe59f_001cu32, 0xe59f_101c, 0xe041_1000, 0xe59f_0018].into_iter().enumerate() {
        write_volatile((0x0d48_1c40 + 4 * i) as *mut u32, code);
    }
    crate::main();
    #[allow(clippy::empty_loop)]
    loop {}
}

/// Calls a BootROM function. They are Thumb code, hence the 1.
macro_rules! rom {
    ($at:literal, $($arg:expr => $t:ty),*) => {
        core::mem::transmute::<usize, extern "C" fn($($t),*) -> u32>($at | 1)($($arg),*)
    };
}

pub fn usb_start() {
    unsafe {
        write_volatile(0x0d00_0108 as *mut u32, 0x30000);
        rom!(0x19450, 1 => u32); // choose the port
        rom!(0x1aa64,); // start the USB device
        rom!(0x1a7ac,); // wait for the computer
        rom!(0x193a4,); // send the chip's number, as in recovery mode
    }
}

/// What the BootROM keeps about the transfer that runs: its size so far, and how many run.
const SIZE: u32 = 0x0d48_2404;
const RUNNING: u32 = 0x0d48_2408;

/// Waits for the transfer that a BootROM function has begun and perhaps not seen through.
/// `r` is what that function said. False: time is up (an hour or so), or the connection is gone.
fn over(mut r: u32) -> bool {
    // The hardware called without news. The BootROM then stops waiting, although the transfer
    // still runs, and does not tell the hardware that it may call again.
    const NO_NEWS: u32 = 8;
    const EVENTS: u32 = 0x0355_0020;
    const CALL_AGAIN: u32 = 1 << 3;
    while matches!(r, 0 | NO_NEWS) && get(RUNNING) != 0 {
        if r == NO_NEWS {
            change(EVENTS, 0, CALL_AGAIN);
        }
        r = unsafe { rom!(0x1a640, !0 => u32) };
    }
    matches!(r, 0 | NO_NEWS)
}

/// Returns when the computer has taken all of it. False: it has not.
pub fn usb_send(from: usize, len: usize) -> bool {
    let mut sent = 0u32;
    over(unsafe { rom!(0x1ab58, from => usize, len as u32 => u32, &raw mut sent => *mut u32) })
}

/// Waits until the computer has sent exactly this much. False: it has not.
pub fn usb_receive(to: usize, len: u32) -> bool {
    let mut got = 0u32;
    over(unsafe { rom!(0x1ab20, to => usize, len => u32, &raw mut got => *mut u32) }) && get(SIZE) == len
}

#[panic_handler]
fn panic(_: &core::panic::PanicInfo) -> ! {
    loop {}
}
