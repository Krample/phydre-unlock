#![cfg_attr(all(windows, feature = "window"), windows_subsystem = "windows")]
//! Without a command: the window. With one: the command line. Built without the window, it is a
//! plain console program: Windows gets both, since its shells do not wait for the other kind.
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Programs with a window have no console of their own; use the one we were started from.
    #[cfg(all(windows, feature = "window"))]
    unsafe {
        use windows_sys::Win32::System::Console::*;
        match args.first().map(String::as_str) {
            // These ask questions. The shell we were started from would not leave us its keyboard.
            Some("unlock" | "undo" | "pairing-help") => {
                AllocConsole();
            }
            Some(_) => {
                AttachConsole(ATTACH_PARENT_PROCESS);
            }
            None => {}
        }
    }
    #[cfg(feature = "window")]
    if args.is_empty() {
        // A crash at the start would vanish as silently as an error, see below.
        #[cfg(windows)]
        {
            let usual = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |p| {
                usual(p);
                if std::thread::current().name() == Some("main") {
                    tell(&format!("The window stopped with a fault: {p}\n\n{INSTEAD}"));
                }
            }));
        }
        return match phydre_unlock::window::open() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("{e}");
                // A program with a window has no console, so on Windows nobody would see this:
                // a double-click would seem to do nothing (an old or missing graphics driver
                // is the likely cause; the window needs OpenGL).
                #[cfg(windows)]
                tell(&format!("Stopped: {e}.\n\n{INSTEAD}"));
                ExitCode::FAILURE
            }
        };
    }
    let code = match phydre_unlock::cli::run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("\nStopped: {e}");
            ExitCode::FAILURE
        }
    };
    if cfg!(all(windows, feature = "window")) && matches!(args[..].first().map(String::as_str), Some("unlock" | "undo" | "pairing-help")) {
        let _ = phydre_unlock::cli::ask("\nPress Enter to close this window. ");
    }
    code
}

#[cfg(all(windows, feature = "window"))]
const INSTEAD: &str = "The same can be done with phydre.exe, from the download with 'command-line' in its name. The window needs a graphics driver with OpenGL 2 or newer.";

/// A box with a message, for a program that has no console.
#[cfg(all(windows, feature = "window"))]
fn tell(text: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        MessageBoxW(std::ptr::null_mut(), wide(text).as_ptr(), wide("Phydre Unlock").as_ptr(), MB_OK | MB_ICONERROR);
    }
}
