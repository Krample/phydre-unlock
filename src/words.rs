//! What we tell the person at the headset. The window and the command line say the same.
use crate::{engine::{Goal, Need, Step}, plan::Plan, usb::{Progress, Trouble}};

/// Seconds that the way into recovery mode takes, until this computer's own speed is known.
/// Linux: 98 to 99, three times on one laptop. Windows: whole missed tries took 161 to 170 on one
/// PC; how much of that was sending is not known, so 160 is on the safe side.
const WAY_IN: f32 = if cfg!(windows) { 160.0 } else { 100.0 };

/// When the way in began, so that the time left comes from the real speed of this computer.
static WAY_IN_BEGAN: std::sync::Mutex<Option<std::time::Instant>> = std::sync::Mutex::new(None);

/// Called when the way in starts sending.
pub fn way_in_began() {
    if let Ok(mut g) = WAY_IN_BEGAN.lock() {
        *g = Some(std::time::Instant::now());
    }
}

/// Seconds still to go, when `f` (0 to 1) of the way in is sent. After the first few percent the
/// measured speed counts; before that, or when nothing was started, the usual time.
fn way_in_left(f: f32) -> u32 {
    let began = WAY_IN_BEGAN.lock().ok().and_then(|g| *g);
    left_by(f, began.map(|b| b.elapsed().as_secs_f32()))
}

fn left_by(f: f32, elapsed: Option<f32>) -> u32 {
    let left = match elapsed {
        Some(t) if f >= 0.03 && t > 2.0 => t * (1.0 - f) / f,
        _ => (1.0 - f) * WAY_IN,
    };
    left.ceil().max(1.0) as u32
}

pub const RISK: &str = "Setup modifies system software and could permanently stop the headset from turning on, and Magic Leap no longer repairs them. \
These patches have worked on eight headsets, three of them unlocked with Phydre. Only continue on a headset you own.";

pub const UNLOCKED: &str = "The headset is unlocked and restarting automatically. This takes 1 to 2 minutes. \
If the display is still dark after 2 minutes, press Power once briefly, then put the headset on and wait for the home menu.";

/// Before files are collected.
pub const COLLECT: &str = "This helps to make Phydre work with other Lumin OS versions. It only reads: some of the headset's system files, nothing of yours, and no serial number. \
It enters recovery mode at least once and up to about five times, 2 to 3 minutes each. It asks for the two buttons again only after a miss.";

/// What to do with the file.
pub fn collected(files: &[std::path::PathBuf], missing: Option<&str>) -> String {
    let more = missing.map_or(String::new(), |w| format!("\nIt is not complete ({}). It can help all the same; or try again.", w.trim_end_matches('.')));
    let names: Vec<String> = files.iter().map(|f| f.display().to_string()).collect();
    let (both, these, them) = if files.len() > 1 { ("\nThe headset does not tell which of its two systems it starts, so there is one file for each.", "both files", "They hold") } else { ("", "this file", "It holds") };
    format!("Nothing was changed. Saved as {}{both}{more}\nSend {these} to the person who asked you for it, in a private message. {them} parts of Magic Leap's software, so please do not publish {}.", names.join("\nand ") , if files.len() > 1 { "them" } else { "it" })
}

/// Nothing had to be written, so the headset still waits in recovery mode.
pub const ALREADY: &str = "Everything is already in place, so nothing was written. The headset is waiting with a dark display: hold Power for 15 seconds, then press Power once briefly to start it.";

/// What an undo does to the apps. Seen on one headset: Desk Timer and Desk Board went, a game from the
/// store and an app of another developer stayed and still opened.
pub const UNDO_APPS: &str = "At its next start the headset deletes the script apps that Phydre signed, such as Desk Timer, with everything saved in them. On the one headset where this was tried, a store app and another developer's native app stayed and still worked.";

pub const UNDONE: &str = "The headset is restarting automatically. If the display is still dark after 2 minutes, press Power once briefly. \
To install apps, back up, or use root access again, run setup again.";

pub const BACKUP: &str = "•  Restores deleted or damaged files: settings, app data, and this headset's factory calibration.\n\
•  Cannot repair a headset that will not turn on. Restoring requires a running headset with root access.\n\
•  Never restores encryption keys. After a reset the headset creates new keys, and overwriting them with old keys can lock out your data.\n\
•  Partition images are saved for safekeeping only. Phydre does not write them back because a single bad block can prevent the headset from starting. To revert system changes, use \"Undo the unlock\".\n\
•  So far Phydre has backed up two real headsets and restored one file on one of them. Multi-file restores have only been tested in a virtual machine.";

pub const NO_DRIVER: &str = "The headset is in recovery mode, but Windows does not have a driver assigned yet. Nothing was tried, so this does not count as a missed attempt.";

/// The offer to do it without the buttons.
pub const FROM_HERE: &str = "This headset trusts this computer, so Phydre can send it into recovery mode over the cable, without the buttons. Its display goes dark and stays dark until Phydre is done. On one real headset recovery mode came this way every time, but Phydre then got in only two times in six. After a miss you need the two buttons, as usual.";
pub const LUMIN_STAYS: &str = "Nothing was tried, so this does not count as a missed attempt.";

/// Also inside the program, because the one for Windows is a single file.
pub const LICENSE: &str = include_str!("../LICENSE");
/// Made by `./build.sh licenses`.
pub const THIRD_PARTY: &str = include_str!("../docs/THIRD-PARTY.txt");

/// Headline and what to do.
pub fn need(n: Need) -> (&'static str, &'static str) {
    match n {
        Need::Fastboot => ("Hold two buttons on the Lightpack", "1. Leave the cable plugged in. If the headset is on, hold Power until it turns off.\n2. Hold Volume Down and Power together for 15 seconds, then let go. The Lightpack lights will sweep blue in a line and then go completely dark. That is normal.\n\nSetup continues automatically as soon as the headset is detected."),
        Need::OffFromRecovery => ("Hold the two buttons again", "The headset display is dark. Do not turn it on normally.\n1. Hold Power alone for 15 seconds, then let go.\n2. Hold Volume Down and Power together for 15 seconds, then let go. The Lightpack lights will sweep blue in a line and then go completely dark."),
        Need::OffFromLumin => ("Turn off the headset, then hold two buttons", "The headset is running normally right now.\n\n1. Hold Power until it turns off. Leave the cable plugged in.\n2. Hold Volume Down and Power together for 15 seconds, then let go. The Lightpack lights will sweep blue in a line and then go completely dark. That is normal."),
        Need::OnlyOne => ("Connect only one headset", "Multiple headsets are connected. Unplug the others so Phydre modifies the right one."),
        Need::Help(Trouble::Permission) => ("Linux USB permission needed", "Linux needs a one-time USB rule so Phydre can access this headset. It only applies to the Magic Leap One."),
        Need::Help(Trouble::Driver) => ("Windows USB driver needed", "Windows already includes the driver, but an administrator needs to allow it for recovery mode (and possibly again if you switch USB ports). Keep Phydre open and accept the prompt if Windows asks. This only affects this headset."),
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Now {
    pub title: String,
    pub text: String,
    /// 0 to 1.
    pub done: Option<f32>,
    pub pace: Option<Pace>,
}

/// How a long copy gets on, in words. "–" where it is not known yet.
#[derive(Clone, Debug, PartialEq)]
pub struct Pace {
    pub amount: String,
    pub speed: String,
    pub left: String,
}

pub fn progress(p: Progress, changes: bool) -> Now {
    let (title, text, done) = match p {
        Progress::Entering => ("Headset detected".to_string(), "If you are holding the buttons, you can let go now. Any blue lights will turn off and the headset will stay dark for a moment. That is normal; it is not powered off.".to_string(), None),
        Progress::Opening(f) => (
            if changes { "Entering recovery mode to apply changes" } else { "Entering recovery mode to check headset" }.into(),
            format!("About {} left. Lights and display will stay dark. Do not touch or unplug the headset, Lightpack, or cable.", minutes(way_in_left(f))),
            Some(f),
        ),
        Progress::Running(_) if changes => ("Applying and verifying changes".into(), "Do not touch or unplug the headset, Lightpack, or cable. This takes a few seconds.".into(), None),
        Progress::Running(_) => ("Checking headset".into(), "Reading system state only. Nothing is being changed. This takes a few seconds.".into(), None),
    };
    Now { title, text, done, pace: None }
}

/// The cable comes and goes. A hub helped one user (2026-12-31); the way in was never tried through one.
pub const SHAKY: &str = "The USB connection keeps dropping. Try another cable and another USB port. For one user a USB hub helped: that is fine for apps and backups, but for setup, undo and Check the headset, plug the headset directly into the computer.";

/// "45 seconds", "2 min 5 s".
fn minutes(s: u32) -> String {
    if s < 60 { format!("{s} second{}", if s == 1 { "" } else { "s" }) } else { format!("{} min {} s", s / 60, s % 60) }
}

/// Before the first try.
pub const TRIES: &str = "Each try takes 2 to 3 minutes because 4 GB of data has to be sent over USB. Needing several tries (even 4 or 5 in a row) is normal and harmless.";

pub fn missed(n: usize) -> String {
    let more = if n >= 4 { " If it keeps missing, try a different USB port directly on the computer, a shorter cable, and no USB hub." } else { "" };
    format!("This is normal, and even 4 or 5 misses in a row can happen. Nothing was read or written. Each attempt requires holding the two buttons again.{more}")
}

/// For the command line and the log.
pub fn step(s: &Step) -> Option<String> {
    Some(match s {
        Step::Need(n) => {
            let (a, b) = need(*n);
            format!("\n== {a}\n{b}")
        }
        // Several hundred of these.
        Step::Session(Progress::Opening(_), _) => return None,
        Step::Session(p, c) => {
            let n = progress(*p, *c);
            format!("{}: {}", n.title, n.text)
        }
        Step::Missed(n, _) => missed(*n),
        Step::Note(t) => t.clone(),
    })
}

/// Plain-English summary of what the upcoming write changes, keeps safe, and touches.
pub fn plan(p: &Plan, goal: &Goal) -> String {
    let what = match goal {
        Goal::On(g) if g[..] == ["pairing"] => "Temporarily lets the headset trust any computer over USB without prompting.",
        Goal::On(g) if g.contains(&"root") => "Skips the setup wall, lets you install any app, and turns on root access.",
        Goal::On(_) => "Skips the setup wall and lets you install any app.",
        Goal::Off(_) => "Reverts this change.",
        Goal::Undone if p.writes.is_empty() => "Nothing that Phydre knows is changed on this headset. This only lets the headset start again if it keeps restarting because another tool changed something. If your headset starts normally, cancel: this would only make its startup check less strict.",
        Goal::Undone => "Takes back everything that Phydre changed. The headset goes on accepting changed system blocks, so it also starts if another tool changed something.",
        Goal::AsShipped => "Takes back everything that Phydre changed, and forbids changed system blocks again, as Magic Leap shipped it.",
    };
    let gone = match goal {
        Goal::Undone | Goal::AsShipped if !p.writes.is_empty() => format!(" {UNDO_APPS} You will not be able to manage apps, back up, or restore until you run setup again. If you want to keep anything, cancel and make a backup first."),
        _ => String::new(),
    };
    let size = match p.writes.len() {
        0 => "1 verification byte in boot settings".to_string(),
        1 => format!("1 block (4 kB) in system partition {}{}", p.system.slot.letter().to_uppercase(), if p.mode.is_some() { " and 1 verification byte" } else { "" }),
        n => format!("{n} blocks (4 kB each) in system partition {}{}", p.system.slot.letter().to_uppercase(), if p.mode.is_some() { " and 1 verification byte" } else { "" }),
    };
    let alone = if *goal == Goal::AsShipped && p.mode.is_some() { "\n\nWarning: only continue if a system check found that nothing else was changed. If another tool changed anything, the headset keeps restarting. \"Undo the unlock\" without this option ends that." } else { "" };
    // One system B was changed so far (a user's report, 31 December 2026).
    let other = if p.system.slot == crate::capture::Slot::B { "\n\nNote: this headset starts from its system partition B. Phydre has changed one headset like this so far: it started normally and paired. The blocks are the same as on A and are checked the same way." } else { "" };
    let more = if p.more { " Any unfinished changes from an earlier run will also be cleaned up." } else { "" };
    format!("{what}{gone}{more}\n\nYour personal data, calibration, and boot files are not touched. A copy of the original system blocks is saved on this computer so this can be undone.{alone}{other}\n\nWrites: {size}.")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_left_follows_the_measured_speed() {
        // Nothing measured yet: the usual time.
        assert_eq!(left_by(0.5, None), (WAY_IN * 0.5).ceil() as u32);
        // A slow computer: 40 % in 100 s means 150 s more, not what the usual time says.
        assert_eq!(left_by(0.4, Some(100.0)), 150);
        // Never "0 seconds left" while it still runs.
        assert_eq!(left_by(1.0, Some(160.0)), 1);
        // Too early for a measurement.
        assert_eq!(left_by(0.01, Some(1.0)), (WAY_IN * 0.99).ceil() as u32);
    }

    #[test]
    fn long_times_are_in_minutes() {
        assert_eq!((minutes(1), minutes(45)), ("1 second".into(), "45 seconds".into()));
        assert_eq!(minutes(125), "2 min 5 s");
    }
}
