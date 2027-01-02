//! Which headset this is: what it says about itself on USB, and what was read from it before.
use crate::files;
use std::{fs, path::{Path, PathBuf}};

/// The maker's name for all of them. Used until the headset says more.
pub const USUAL: &str = "Magic Leap One";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub name: String,
    pub serial: String,
    /// The system's own full name, once somebody read it. USB does not tell it.
    pub release: Option<String>,
    /// Percent. Only asked while Lumin runs and trusts this computer; never kept.
    pub battery: Option<u8>,
    /// It answered this computer before, so a question does not surprise its owner.
    pub trusts: bool,
    /// Whether its root shell answered since it was plugged in. Never kept: an undo removes it.
    pub root: Option<bool>,
}

impl About {
    /// Unlocked and paired already: the root shell only answers when all of that is done.
    pub fn is_set_up(&self) -> bool {
        self.trusts && self.root == Some(true) && self.release.as_deref().is_some_and(fits)
    }
}

/// The one release that all changes were made for.
pub fn fits(release: &str) -> bool {
    release.contains(":0.98.35/A4C.220708.01")
}

/// Said after "Only 0.98.35 ..." to somebody whose headset has that number, too. Magic Leap made a business
/// edition with builds called A4D; its update file does not open with the keys of ours.
pub fn other_edition(release: &str) -> &'static str {
    if release.contains(":0.98.35/") && !fits(release) {
        ", and only the build A4C.220708.01 of the Creator Edition. The business edition (A4D) has the same number, but these changes were not made for it"
    } else if release.contains("/A4D.") {
        ", and only the build A4C.220708.01 of the Creator Edition. This one is a build of the business edition (A4D)"
    } else {
        ""
    }
}

/// In every refusal that lies in the headset's system. The window then offers no second try.
pub const FINAL: &str = "Phydre cannot unlock this headset as it is, and trying again will not change that. \
To help us support it, collect files from it: Help and recovery > Collect files, or the command phydre collect. That only reads";

/// Why this program changes nothing on a headset with this release.
pub fn refusal(release: &str) -> String {
    format!("this headset runs {release}. Only 0.98.35 is supported{}. Nothing was changed. {FINAL}", other_edition(release))
}

/// "0.98.35" and "A4C.220708.01" from ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/...
pub fn version(release: &str) -> Option<(&str, &str)> {
    let mut w = release.split_once(':')?.1.split('/');
    Some((w.next()?, w.next()?)).filter(|(a, b)| !a.is_empty() && !b.is_empty())
}

/// The names of these become folder names.
pub fn usable(serial: &str) -> bool {
    !serial.is_empty() && serial.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// The first number before a percent sign.
pub fn percent(text: &str) -> Option<u8> {
    let (before, _) = text.split_once('%')?;
    let before = before.trim_end();
    let digits = before.len() - before.bytes().rev().take_while(u8::is_ascii_digit).count();
    before[digits..].parse().ok().filter(|n| *n <= 100)
}

impl About {
    fn file(home: &Path, serial: &str) -> PathBuf {
        home.join(serial).join("about.txt")
    }

    /// `name`: what it says on USB, if anything.
    pub fn load(home: &Path, serial: &str, name: &str) -> About {
        let mut a = About { serial: serial.into(), ..Default::default() };
        let text = if usable(serial) { fs::read_to_string(Self::file(home, serial)).unwrap_or_default() } else { String::new() };
        for (k, v) in text.lines().filter_map(|l| l.split_once('=')) {
            match k {
                "name" => a.name = v.into(),
                "release" => a.release = Some(v.into()),
                "trusts" => a.trusts = v == "yes",
                _ => {}
            }
        }
        // In other modes the chip's maker signs on with a name of its own.
        if name.starts_with("Magic Leap") {
            a.name = name.into();
        } else if a.name.is_empty() {
            a.name = USUAL.into();
        }
        a
    }

    /// Only a convenience: if it fails, the details are read again next time.
    pub fn save(&self, home: &Path) {
        if !usable(&self.serial) {
            return;
        }
        let line = |t: &str| t.replace(['\n', '\r'], " ");
        let mut t = format!("name={}\n", line(&self.name));
        if let Some(r) = &self.release {
            t += &format!("release={}\n", line(r));
        }
        if self.trusts {
            t += "trusts=yes\n";
        }
        let _ = files::replace(&Self::file(home, &self.serial), &t);
    }

    pub fn system(&self) -> Option<String> {
        let r = self.release.as_ref()?;
        Some(version(r).map_or(r.clone(), |(v, b)| format!("Lumin OS {v} ({b})")))
    }

    /// In one line.
    pub fn line(&self) -> String {
        let mut t = format!("{}, serial number {}", self.name, self.serial);
        for more in [self.system(), self.battery.map(|b| format!("battery {b}%"))].into_iter().flatten() {
            t += &format!(", {more}");
        }
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const R: &str = "ml/phaedra_full/phaedra:0.98.35/A4C.220708.01/78:user/release-keys";

    #[test]
    fn reads_versions_and_percent() {
        assert_eq!(version(R), Some(("0.98.35", "A4C.220708.01")));
        assert!(fits(R) && !fits("ml/phaedra_full/phaedra:0.98.30/A4C.1/1:user/release-keys"));
        assert_eq!(other_edition(R), "");
        assert_eq!(other_edition("ml/phaedra_full/phaedra:0.98.30/A4C.1/1:user/release-keys"), "");
        assert!(refusal("ml/phaedrax_full/phaedra:0.98.36/A4D.220708.04/81:user/release-keys").contains("build of the business edition"));
        assert!(other_edition("ml/phaedra_full/phaedra:0.98.35/A4D.220708.01/78:user/release-keys").contains("business edition"));
        for bad in ["", "ml", "ml:", "ml:0.98.35", "ml:/x"] {
            assert_eq!(version(bad), None, "{bad}");
        }
        assert_eq!([percent("\tcharge: 87%\n"), percent("Level 100 % of"), percent("%"), percent("999%"), percent("x")], [Some(87), Some(100), None, None, None]);
    }

    #[test]
    fn keeps_what_it_knows() {
        let home = std::env::temp_dir().join(format!("ml1-about-{}", std::process::id()));
        let _ = fs::remove_dir_all(&home);
        let new = About::load(&home, "G0000M000000", "");
        assert_eq!((&new.name[..], &new.release, new.trusts), (USUAL, &None, false));
        About { name: "Magic Leap One Creator Edition".into(), release: Some(R.into()), battery: Some(50), trusts: true, ..new }.save(&home);
        let a = About::load(&home, "G0000M000000", "APX");
        assert_eq!(a.line(), "Magic Leap One Creator Edition, serial number G0000M000000, Lumin OS 0.98.35 (A4C.220708.01)");
        assert!(a.trusts);
        // Another one, and one whose name would lead out of the folder.
        assert_eq!(About::load(&home, "G0000M000001", "").release, None);
        About { serial: "../x".into(), ..a }.save(&home);
        assert!(!home.join("../x").exists());
        fs::remove_dir_all(&home).unwrap();
    }
}
