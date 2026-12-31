//! The real engine and the real USB code against `fake-chip` with SYNTHETIC=1, whose made-up blocks
//! the released program refuses. For tests only: it is no part of a release, and it works with nothing
//! but the imitation's serial number.
//!
//! It never asks anything: every plan gets a yes, and a running headset that trusts this computer is
//! sent into recovery mode.
use phydre_unlock::{
    engine::{Engine, Goal, Step, Ui},
    lumin::Cable,
    plan::Plan,
    usb::{Headset, Outcome, Progress, Seen, Usb, LUMIN_STAYS},
    worker, Res,
};
use std::{path::PathBuf, process::ExitCode};
use usb_sim::{synth, SERIAL};

const USAGE: &str = "phydre-sim-harness unlock [--root] | undo [--as-shipped] | status | pairing-help on|off
Works only with fake-chip. PHYDRE_SIM_RECORDS: folder for its records";

/// Nobody's headset. A real one on the cable ends the work before anything is sent to it.
struct Imitation(Usb);

fn nobody(seen: Vec<Seen>) -> Res<Vec<Seen>> {
    if seen.iter().any(|s| !s.serial.is_empty() && s.serial != SERIAL) {
        return Err("this is not the imitation. The harness is only for tests, so it leaves this headset alone".into());
    }
    Ok(seen)
}

impl Headset for Imitation {
    fn seen(&mut self) -> Res<Vec<Seen>> {
        nobody(self.0.seen()?)
    }
    fn session(&mut self, program: &[u8], again: bool, progress: &mut dyn FnMut(Progress)) -> Res<Outcome> {
        self.0.session(program, again, progress)
    }
    fn asked(&self) -> Option<usize> {
        self.0.asked()
    }
    fn leave_lumin(&mut self) {
        self.0.leave_lumin()
    }
    fn back(&mut self) -> Res<bool> {
        self.0.back()
    }
}

/// Says yes to everything.
#[derive(Default)]
struct Yes {
    stop: bool,
}

impl Ui for Yes {
    fn step(&mut self, s: Step) {
        match s {
            // It would be a line for every bit of the 4 GiB.
            Step::Session(..) => return,
            // It was asked, said yes and stayed. A person would look at it now; asking for ever helps nobody.
            Step::Note(ref t) if t.starts_with(LUMIN_STAYS) && t.contains("after a minute") => self.stop = true,
            _ => {}
        }
        println!("{s:?}");
    }
    fn agree(&mut self, p: &Plan) -> bool {
        println!("{}{} blocks to write, mode {:?}", p.text(), p.writes.len() + p.mode.is_some() as usize, p.mode);
        true
    }
    fn stopped(&mut self) -> bool {
        self.stop
    }
    fn from_here(&mut self, _: &str) -> bool {
        Cable.trusts()
    }
}

fn require_guest() -> Res<()> {
    if std::env::var_os("PHYDRE_SIM_GUEST").is_some_and(|v| v == "1") {
        Ok(())
    } else {
        Err("this test harness only runs inside the isolated usb-sim QEMU guest (PHYDRE_SIM_GUEST=1)".into())
    }
}

fn work(words: &[&str]) -> Res<String> {
    let goal = match words {
        ["unlock"] => Some(worker::unlock_goal(true, false)),
        ["unlock", "--root"] => Some(worker::unlock_goal(true, true)),
        ["undo"] => Some(Goal::Undone),
        ["undo", "--as-shipped"] => Some(Goal::AsShipped),
        ["pairing-help", "on"] => Some(Goal::On(vec!["pairing"])),
        ["pairing-help", "off"] => Some(Goal::Off(vec!["pairing"])),
        ["status"] => None,
        _ => return Err(USAGE.into()),
    };
    require_guest()?;
    // Not among the records of the released program.
    let records = std::env::var_os("PHYDRE_SIM_RECORDS").map_or_else(|| std::env::temp_dir().join("phydre-sim"), PathBuf::from);
    let (table, mut headset, mut ui) = (synth::table(), Imitation(Usb::default()), Yes::default());
    let mut e = Engine::new(&mut headset, &mut ui, &table, records);
    match goal {
        Some(g) => e.bring(&g).map(|changed| if changed { "RESULT changed".into() } else { "RESULT nothing to do".into() }),
        None => e.look().and_then(|v| worker::status(&e, &v)).map(|t| format!("{t}RESULT read")),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match work(&args.iter().map(String::as_str).collect::<Vec<_>>()) {
        Ok(t) => {
            println!("{t}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("Stopped: {e}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use phydre_unlock::usb::Mode;

    #[test]
    fn a_real_headset_is_left_alone() {
        let one = |serial: &str| vec![Seen { mode: Mode::Fastboot, name: String::new(), serial: serial.into(), trouble: None }];
        assert!(nobody(one(SERIAL)).is_ok() && nobody(one("")).is_ok());
        assert!(nobody(one("X1")).is_err());
        assert!(nobody([one(SERIAL), one("X1")].concat()).is_err());
    }

    #[test]
    fn refuses_to_run_outside_isolated_guest() {
        if std::env::var_os("PHYDRE_SIM_GUEST").is_none() {
            assert!(require_guest().unwrap_err().contains("PHYDRE_SIM_GUEST=1"));
        }
    }
}
