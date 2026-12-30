//! Lets this computer use the headset over USB: the udev rule on Linux, the driver on Windows.
//! Both are limited to the headset's own USB numbers.
#[cfg(not(windows))]
use crate::Res;

pub const RULE: &str = include_str!("../data/70-magic-leap-one.rules");
#[cfg(target_os = "linux")]
const RULE_FILE: &str = "/etc/udev/rules.d/70-magic-leap-one.rules";

/// The command line word that does the part for which an administrator is needed.
pub const WORD: &str = "allow-usb";

/// Linux: asks for the password in the desktop's own window and installs the rule.
#[cfg(target_os = "linux")]
pub fn allow() -> Res<()> {
    use std::process::Command;
    // The rule goes along as an argument, so root never reads a file that others could change.
    let script = format!("umask 022; printf %s \"$1\" > {RULE_FILE} && udevadm control --reload && udevadm trigger --action=add --subsystem-match=usb --attr-match=idVendor=2c55");
    let root = Command::new("id").arg("-u").output().is_ok_and(|o| o.stdout == b"0\n");
    let mut tries: Vec<&[&str]> = vec![&["pkexec"], &["sudo"]];
    if root {
        tries = vec![&["env"]];
    }
    for t in tries {
        match Command::new(t[0]).args(["/bin/sh", "-c", &script, "sh", RULE]).status() {
            Ok(s) if s.success() => return Ok(()),
            // 126: the person closed the window.
            Ok(s) if s.code() == Some(126) => return Err("no permission was given; nothing was changed".into()),
            _ => {}
        }
    }
    Err(format!("the rule could not be installed. Do it by hand: copy data/70-magic-leap-one.rules to {RULE_FILE}, then plug the headset in again"))
}

#[cfg(target_os = "linux")]
pub fn allowed() -> bool {
    ["/etc/udev/rules.d", "/usr/lib/udev/rules.d", "/lib/udev/rules.d"]
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .filter_map(|e| std::fs::read_to_string(e.path()).ok())
        .any(|t| ["b100", "a100", "7818"].iter().all(|id| t.contains(&format!("ATTR{{idProduct}}==\"{id}\""))))
}

#[cfg(not(any(target_os = "linux", windows)))]
pub fn allow() -> Res<()> {
    Err("this system needs no permission; plug the headset in again".into())
}
#[cfg(not(target_os = "linux"))]
pub fn allowed() -> bool {
    true
}

#[cfg(windows)]
pub use win::{allow, helping, serve};

/// One of the headset's USB numbers, as Windows remembers it for one port.
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug)]
pub struct Entry {
    pub id: (u16, u16),
    pub mode: crate::usb::Mode,
    /// On the cable now, not only remembered.
    pub here: bool,
    /// What Windows complains about. 28: it has no driver.
    pub problem: u32,
    /// Empty: none.
    pub driver: String,
    /// It has an interface name, by which libusb finds it.
    pub named: bool,
}

impl Entry {
    pub fn ready(&self) -> bool {
        !self.driver.is_empty() && (self.named || !self.driver.eq_ignore_ascii_case("WINUSB"))
    }
}

/// Windows' own list. libusb leaves out what has no driver: Windows does not configure such a
/// device, and libusb ignores it then. Seen on the first real Windows, where recovery mode was
/// there and every try was called a miss. Nothing is asked of the headset itself.
/// `None`: not on Windows, or it did not say.
pub fn entries() -> Option<Vec<Entry>> {
    #[cfg(windows)]
    return win::entries().ok();
    #[cfg(not(windows))]
    None
}

/// Why nobody can talk to a running headset that is on the cable. Windows gives a device its driver
/// by what it looks like, and the running headset has one USB interface after its start and two after
/// the first computer signed on. A real one also names WinUSB as its driver (`MS_COMP_WINUSB`), so
/// Windows takes that by itself, also after a restart (seen on one computer, 2026-12-28). An imitation
/// without that name had no driver after every restart. So this is for a Windows that does not find it.
pub fn missing() -> Option<String> {
    missing_in(&entries()?)
}
fn missing_in(all: &[Entry]) -> Option<String> {
    all.iter().any(|e| e.here && e.mode == crate::usb::Mode::Lumin && !e.ready()).then(|| NO_DRIVER.into())
}
const NO_DRIVER: &str = "Windows has no driver for the headset at the moment. Usually it finds one by itself a few seconds after the headset was plugged in or restarted. \
If not, a person has to allow it: \"Allow USB access\" in the window, or `phydre allow-usb` in a terminal. Leave that open, and try again";

/// Did Windows ever meet a chip in recovery mode, at any port? It asks a new one a question more.
pub fn met() -> bool {
    #[cfg(windows)]
    return win::met();
    #[cfg(not(windows))]
    true
}

/// Does the helper of this program run?
#[cfg(not(windows))]
pub fn helping() -> bool {
    false
}

/// What the helper on Windows did. It runs apart and unseen, so without this nobody would learn
/// why the driver did not go on. Only for people to read: the helper never acts on what is in it.
fn note_file() -> Option<std::path::PathBuf> {
    cfg!(windows).then(|| std::path::Path::new(&std::env::var_os("ProgramData").unwrap_or("C:\\ProgramData".into())).join("Phydre Unlock driver.txt"))
}

/// For the report.
pub fn notes() -> Option<String> {
    std::fs::read_to_string(note_file()?).ok()
}

/// For the report: which Windows this is, and which driver each of the headset's USB numbers has.
#[cfg(windows)]
pub fn state() -> Option<String> {
    Some(win::state())
}
#[cfg(not(windows))]
pub fn state() -> Option<String> {
    None
}

/// Why the helper of this very program has no success at the moment.
pub fn failed() -> Option<String> {
    trouble(&notes()?, std::process::id())
}

fn trouble(notes: &str, id: u32) -> Option<String> {
    let mut lines = notes.lines();
    if lines.next()? != headline(id) {
        return None;
    }
    lines.last()?.strip_prefix(FAILED).map(str::to_string)
}

fn headline(id: u32) -> String {
    format!("driver helper for {id}")
}
const FAILED: &str = "failed: ";

/// Every change once: the helper looks more than once a second.
#[cfg_attr(not(windows), allow(dead_code))]
struct Notes {
    file: Option<std::path::PathBuf>,
    text: String,
    last: String,
}

#[cfg_attr(not(windows), allow(dead_code))]
impl Notes {
    fn new(file: Option<std::path::PathBuf>, id: u32) -> Self {
        let mut n = Self { file, text: String::new(), last: String::new() };
        n.add(headline(id));
        n
    }
    fn add(&mut self, line: String) {
        let line = line.replace(['\r', '\n'], " ");
        // A fault that comes and goes must not fill the disk.
        if line == self.last || self.text.len() > 20_000 {
            return;
        }
        self.text += &format!("{line}\n");
        self.last = line;
        if let Some(f) = &self.file {
            let _ = std::fs::write(f, &self.text);
        }
    }
    fn look(&mut self, r: Result<usize, String>) {
        match r {
            // Nothing to do: an earlier fault stays the last word only while it lasts.
            Ok(0) if self.last.starts_with(FAILED) => self.add("nothing left to do".into()),
            Ok(0) => {}
            Ok(n) => self.add(format!("{n} device(s) got the driver")),
            Err(e) => self.add(format!("{FAILED}{e}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As Windows had them after a pairing, and after the restart of the headset that followed.
    #[test]
    fn a_restarted_headset_needs_its_driver_again() {
        let e = |here, driver: &str, named| Entry { id: (0x2c55, 0xa100), mode: crate::usb::Mode::Lumin, here, problem: 0, driver: driver.into(), named };
        let paired = [e(true, "USBCCGP", false), e(true, "WINUSB", true), e(true, "WinUSB", true)];
        assert_eq!(missing_in(&paired), None);
        assert!(missing_in(&[e(true, "USBCCGP", false), e(true, "", false)]).is_some(), "its new second part");
        assert!(missing_in(&[e(true, "", false), e(false, "WINUSB", true), e(false, "WINUSB", true)]).is_some());
        assert_eq!(missing_in(&[e(false, "", false)]), None, "not on the cable");
    }

    #[test]
    fn the_helper_says_why() {
        let f = std::env::temp_dir().join(format!("ml1-driver-{}.txt", std::process::id()));
        let read = || std::fs::read_to_string(&f).unwrap();
        let mut n = Notes::new(Some(f.clone()), 7);
        assert_eq!(trouble(&read(), 7), None);
        n.look(Ok(0));
        for _ in 0..3 {
            n.look(Err("DiInstallDevice: Windows error 0x5\nmore".into()));
        }
        assert_eq!(read().lines().count(), 2, "once is enough");
        assert_eq!(trouble(&read(), 7).unwrap(), "DiInstallDevice: Windows error 0x5 more");
        assert_eq!(trouble(&read(), 8), None, "from an earlier start of the program");
        n.look(Ok(1));
        assert_eq!(trouble(&read(), 7), None);
        n.look(Err("again".into()));
        n.look(Ok(0));
        assert_eq!(trouble(&read(), 7), None);
        for i in 0..5_000 {
            n.look(Err(format!("fault {i}")));
        }
        assert!(read().len() < 21_000);
        std::fs::remove_file(f).unwrap();
        assert_eq!(trouble("", 7), None);
    }
}

/// The headset shows itself under up to three USB numbers, each new to Windows. Its recovery mode
/// only stays for a session. So one helper with administrator rights watches as long as the main
/// program runs, and gives each of them the driver that is part of Windows (winusb.inf).
#[cfg(windows)]
mod win {
    use crate::{usb::IDS, Res};
    use std::{mem::{size_of, zeroed}, ptr::{null, null_mut}, sync::Mutex, time::Duration};
    use windows_sys::{
        core::GUID,
        Win32::{
            Devices::DeviceAndDriverInstallation::*,
            Foundation::{CloseHandle, GetLastError, HANDLE, INVALID_HANDLE_VALUE, WAIT_ABANDONED, WAIT_OBJECT_0, WAIT_TIMEOUT},
            System::{Registry::*, SystemInformation::GetWindowsDirectoryW, Threading::*},
            UI::{Shell::*, WindowsAndMessaging::SW_HIDE},
        },
    };

    /// The helper that runs already. A second one would get in its way.
    static HELPER: Mutex<usize> = Mutex::new(0);

    /// Our name for the headset's interface, by which libusb finds it.
    const INTERFACE: &str = "{6f3c1f0a-52c5-4b0e-9a36-6d1c0f5e2a71}";
    const USB_CLASS: &str = "{88bae032-5a81-49f0-bc3d-a4ff138216d6}";

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().chain([0]).collect()
    }
    fn text(w: &[u16]) -> String {
        String::from_utf16_lossy(w).split('\0').next().unwrap_or("").to_string()
    }
    fn last(what: &str) -> String {
        format!("{what}: Windows error {:#x}", unsafe { GetLastError() })
    }

    /// Starts the helper. Windows asks the person first.
    pub fn allow() -> Res<()> {
        let mut helper = HELPER.lock().unwrap_or_else(|e| e.into_inner());
        if *helper != 0 && unsafe { WaitForSingleObject(*helper as _, 0) } == WAIT_TIMEOUT {
            return Ok(());
        }
        let me = std::env::current_exe().map_err(|e| e.to_string())?;
        let (verb, file) = (wide("runas"), wide(&me.to_string_lossy()));
        let args = wide(&format!("{} {}", super::WORD, std::process::id()));
        unsafe {
            let mut i: SHELLEXECUTEINFOW = zeroed();
            i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
            i.fMask = SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS;
            (i.lpVerb, i.lpFile, i.lpParameters, i.nShow) = (verb.as_ptr(), file.as_ptr(), args.as_ptr(), SW_HIDE);
            if ShellExecuteExW(&mut i) == 0 {
                return Err(last("no permission was given"));
            }
            if *helper != 0 {
                CloseHandle(*helper as _);
            }
            *helper = i.hProcess as usize;
        }
        Ok(())
    }

    /// The helper itself: until the main program ends, or once without one.
    pub fn serve(parent: Option<u32>) -> Res<()> {
        let Some(id) = parent else {
            let n = bind_all()?;
            println!("{n} device(s) got the driver");
            return Ok(());
        };
        unsafe {
            let p = OpenProcess(PROCESS_SYNCHRONIZE, 0, id);
            if p.is_null() {
                return Err(last("the main program is gone"));
            }
            let mut notes = super::Notes::new(super::note_file(), id);
            while WaitForSingleObject(p, 700) == WAIT_TIMEOUT {
                // Tried again at the next look.
                notes.look(bind_all());
            }
            CloseHandle(p);
        }
        Ok(())
    }

    struct Set(HDEVINFO);
    impl Drop for Set {
        fn drop(&mut self) {
            unsafe { SetupDiDestroyDeviceInfoList(self.0) };
        }
    }

    fn property(set: &Set, d: &SP_DEVINFO_DATA, which: SETUP_DI_REGISTRY_PROPERTY) -> String {
        let mut b = [0u16; 512];
        let ok = unsafe { SetupDiGetDeviceRegistryPropertyW(set.0, d, which, null_mut(), b.as_mut_ptr().cast(), 1022, null_mut()) };
        if ok == 0 { String::new() } else { text(&b) }
    }

    pub fn helping() -> bool {
        let helper = HELPER.lock().unwrap_or_else(|e| e.into_inner());
        *helper != 0 && unsafe { WaitForSingleObject(*helper as _, 0) } == WAIT_TIMEOUT
    }

    /// Only asks Windows what it remembers: nothing is opened, nothing goes to the headset.
    pub fn entries() -> Res<Vec<super::Entry>> {
        let mut all = vec![];
        unsafe {
            let set = Set(SetupDiGetClassDevsW(null(), wide("USB").as_ptr(), null_mut(), DIGCF_ALLCLASSES));
            if set.0 == INVALID_HANDLE_VALUE as HDEVINFO {
                return Err(last("cannot list the USB devices"));
            }
            for i in 0.. {
                let mut d: SP_DEVINFO_DATA = zeroed();
                d.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
                if SetupDiEnumDeviceInfo(set.0, i, &mut d) == 0 {
                    break;
                }
                let name = property(&set, &d, SPDRP_HARDWAREID).to_uppercase();
                let Some(x) = IDS.iter().find(|x| name.starts_with(&format!("USB\\VID_{:04X}&PID_{:04X}", x.0, x.1))) else { continue };
                let (mut status, mut problem) = (0, 0);
                // Fails for a device that is only remembered.
                let here = CM_Get_DevNode_Status(&mut status, &mut problem, d.DevInst, 0) == CR_SUCCESS;
                all.push(super::Entry { id: (x.0, x.1), mode: x.2, here, problem, driver: property(&set, &d, SPDRP_SERVICE), named: named(&set, &d) });
            }
        }
        Ok(all)
    }

    /// Windows notes there for each kind of device how it answered (value "osvc").
    pub fn met() -> bool {
        let x = IDS.iter().find(|x| x.2 == crate::usb::Mode::Recovery).unwrap();
        let start = format!("{:04X}{:04X}", x.0, x.1);
        unsafe {
            let mut all: HKEY = null_mut();
            if RegOpenKeyExW(HKEY_LOCAL_MACHINE, wide("SYSTEM\\CurrentControlSet\\Control\\usbflags").as_ptr(), 0, KEY_READ, &mut all) != 0 {
                // The usual case, if it does not say.
                return true;
            }
            let there = (0..).map_while(|i| {
                let (mut b, mut n) = ([0u16; 256], 256);
                (RegEnumKeyExW(all, i, b.as_mut_ptr(), &mut n, null(), null_mut(), null_mut(), null_mut()) == 0).then(|| text(&b))
            })
            .filter(|name| name.to_uppercase().starts_with(&start))
            .any(|name| RegGetValueW(all, wide(&name).as_ptr(), wide("osvc").as_ptr(), RRF_RT_ANY, null_mut(), null_mut(), null_mut()) == 0);
            RegCloseKey(all);
            there
        }
    }

    pub fn state() -> String {
        let version = |name| {
            let (mut b, mut n) = ([0u16; 128], 256);
            let r = unsafe {
                RegGetValueW(HKEY_LOCAL_MACHINE, wide("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion").as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, null_mut(), b.as_mut_ptr().cast(), &mut n)
            };
            if r == 0 { text(&b) } else { "unknown".into() }
        };
        let mut out = format!("version {}, build {}\n", version("DisplayVersion"), version("CurrentBuildNumber"));
        out += if met() { "met the chip in recovery mode before\n" } else { "never met the chip in recovery mode\n" };
        match entries() {
            Err(e) => out += &format!("{e}\n"),
            Ok(all) if all.is_empty() => out += "Windows knows no Magic Leap USB device\n",
            // Never the device's own name in Windows: it holds the serial number.
            Ok(all) => all.iter().for_each(|e| {
                out += &format!(
                    "{:04X}:{:04X} {}, driver {}, interface name {}{}\n",
                    e.id.0,
                    e.id.1,
                    if e.here { "plugged in" } else { "seen before" },
                    if e.driver.is_empty() { "none" } else { &e.driver },
                    if e.named { "set" } else { "missing" },
                    if e.here && e.problem != 0 { format!(", Windows problem {}", e.problem) } else { String::new() },
                )
            }),
        }
        out
    }

    #[test]
    fn the_report_names_this_windows() {
        let s = state();
        // Wine may not have the numbers.
        assert!(s.starts_with("version ") && s.lines().count() >= 2, "{s}");
    }

    /// Only one program at a time gives out drivers: a window and a terminal may both have a helper.
    /// Two at once would make Windows greet recovery mode more often than the way in counts.
    struct Alone(HANDLE);
    impl Alone {
        fn wait() -> Res<Self> {
            unsafe {
                let m = CreateMutexW(null(), 0, wide("Global\\Phydre Unlock driver").as_ptr());
                if m.is_null() {
                    return Err(last("the lock for the driver"));
                }
                match WaitForSingleObject(m, 60_000) {
                    // The second: another helper ended in the middle. What it left is looked at anew.
                    WAIT_OBJECT_0 | WAIT_ABANDONED => Ok(Self(m)),
                    _ => {
                        CloseHandle(m);
                        Err("another program still gives the headset its driver".into())
                    }
                }
            }
        }
    }
    impl Drop for Alone {
        fn drop(&mut self) {
            unsafe {
                ReleaseMutex(self.0);
                CloseHandle(self.0);
            }
        }
    }

    #[test]
    fn helpers_take_turns() {
        let first = Alone::wait().unwrap();
        let second = std::thread::spawn(|| {
            let start = std::time::Instant::now();
            let _turn = Alone::wait().unwrap();
            start.elapsed()
        });
        std::thread::sleep(Duration::from_millis(600));
        drop(first);
        assert!(second.join().unwrap() >= Duration::from_millis(400));
    }

    fn bind_all() -> Res<usize> {
        // Before the list: what the other one did then stands in it.
        let _alone = Alone::wait()?;
        unsafe {
            let set = Set(SetupDiGetClassDevsW(null(), wide("USB").as_ptr(), null_mut(), DIGCF_PRESENT | DIGCF_ALLCLASSES));
            if set.0 == INVALID_HANDLE_VALUE as HDEVINFO {
                return Err(last("cannot list the USB devices"));
            }
            let (mut done, mut fault) = (0, None);
            for i in 0.. {
                let mut d: SP_DEVINFO_DATA = zeroed();
                d.cbSize = size_of::<SP_DEVINFO_DATA>() as u32;
                if SetupDiEnumDeviceInfo(set.0, i, &mut d) == 0 {
                    break;
                }
                let name = property(&set, &d, SPDRP_HARDWAREID).to_uppercase();
                let ours = IDS.iter().any(|x| name.starts_with(&format!("USB\\VID_{:04X}&PID_{:04X}", x.0, x.1)));
                if !ours {
                    continue;
                }
                let r = match property(&set, &d, SPDRP_SERVICE).to_uppercase().as_str() {
                    "" => bind(&set, &mut d),
                    // Broken off after the driver and before the name: nobody would find it.
                    "WINUSB" if !named(&set, &d) => name_interface(&set, &d).and_then(|_| restart(&set, &d)),
                    // The second one is Windows' own, for a device with several parts.
                    "WINUSB" | "USBCCGP" => continue,
                    // Left alone. The window shows this only if the program cannot use it.
                    other => Err(format!("another driver has it ({other})")),
                };
                match r {
                    Ok(()) => done += 1,
                    // The others get theirs all the same.
                    Err(e) => fault = Some(format!("{name}: {e}")),
                }
            }
            fault.map_or(Ok(done), Err)
        }
    }

    unsafe fn bind(set: &Set, d: &mut SP_DEVINFO_DATA) -> Res<()> {
        // winusb.inf is written for this class of devices.
        let class = wide(USB_CLASS);
        SetupDiSetDeviceRegistryPropertyW(set.0, d, SPDRP_CLASSGUID, class.as_ptr().cast(), class.len() as u32 * 2);
        d.ClassGuid = GUID::from_u128(0x88bae032_5a81_49f0_bc3d_a4ff138216d6);

        let mut dir = [0u16; 260];
        GetWindowsDirectoryW(dir.as_mut_ptr(), 260);
        let inf = wide(&format!("{}\\INF\\winusb.inf", text(&dir)));
        let mut p: SP_DEVINSTALL_PARAMS_W = zeroed();
        p.cbSize = size_of::<SP_DEVINSTALL_PARAMS_W>() as u32;
        if SetupDiGetDeviceInstallParamsW(set.0, d, &mut p) == 0 {
            return Err(last("SetupDiGetDeviceInstallParams"));
        }
        p.Flags |= DI_ENUMSINGLEINF;
        p.FlagsEx |= DI_FLAGSEX_ALLOWEXCLUDEDDRVS;
        let mut path = [0u16; 260];
        path[..inf.len()].copy_from_slice(&inf);
        p.DriverPath = path;
        if SetupDiSetDeviceInstallParamsW(set.0, d, &p) == 0 {
            return Err(last("SetupDiSetDeviceInstallParams"));
        }
        if SetupDiBuildDriverInfoList(set.0, d, SPDIT_CLASSDRIVER) == 0 {
            return Err(last("SetupDiBuildDriverInfoList"));
        }
        // The name first: then the driver finds it at its first start. Every restart makes Windows
        // greet the headset again, and in recovery mode the way in counts greetings.
        let before = name_interface(set, d);
        let result = choose(set, d);
        SetupDiDestroyDriverInfoList(set.0, d, SPDIT_CLASSDRIVER);
        result?;
        if before.is_ok() && named(set, d) {
            return Ok(());
        }
        name_interface(set, d)?;
        restart(set, d)
    }

    /// The file also lists phones and other things. Only its plain entry is right.
    unsafe fn choose(set: &Set, d: &mut SP_DEVINFO_DATA) -> Res<()> {
        for i in 0.. {
            let mut v: SP_DRVINFO_DATA_V2_W = zeroed();
            v.cbSize = size_of::<SP_DRVINFO_DATA_V2_W>() as u32;
            if SetupDiEnumDriverInfoW(set.0, d, SPDIT_CLASSDRIVER, i, &mut v) == 0 {
                return Err("winusb.inf has no plain entry".into());
            }
            // The entry's hardware name follows the fixed part of the details.
            let mut room = [0u64; 512];
            let detail = room.as_mut_ptr().cast::<SP_DRVINFO_DETAIL_DATA_W>();
            (*detail).cbSize = size_of::<SP_DRVINFO_DETAIL_DATA_W>() as u32;
            let got = SetupDiGetDriverInfoDetailW(set.0, d, &v, detail, size_of_val(&room) as u32, null_mut());
            let from = std::mem::offset_of!(SP_DRVINFO_DETAIL_DATA_W, HardwareID) / 2;
            let names = std::slice::from_raw_parts(room.as_ptr().cast::<u16>().add(from), 400);
            let plain = got != 0 && String::from_utf16_lossy(names).to_uppercase().contains("USB\\MS_COMP_WINUSB");
            if !plain && !text(&v.Description).eq_ignore_ascii_case("WinUsb Device") {
                continue;
            }
            if SetupDiSetSelectedDriverW(set.0, d, &mut v) == 0 {
                return Err(last("SetupDiSetSelectedDriver"));
            }
            let mut again = 0;
            if DiInstallDevice(null_mut(), set.0, d, &v, 0, &mut again) == 0 {
                return Err(last("DiInstallDevice"));
            }
            return Ok(());
        }
        unreachable!()
    }

    /// Has it an interface name, ours or that of another tool?
    unsafe fn named(set: &Set, d: &SP_DEVINFO_DATA) -> bool {
        let key = SetupDiOpenDevRegKey(set.0, d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_QUERY_VALUE);
        if key == INVALID_HANDLE_VALUE as HKEY {
            return false;
        }
        let there = ["DeviceInterfaceGUIDs", "DeviceInterfaceGUID"]
            .iter()
            .any(|n| RegQueryValueExW(key, wide(n).as_ptr(), null(), null_mut(), null_mut(), null_mut()) == 0);
        RegCloseKey(key);
        there
    }

    unsafe fn name_interface(set: &Set, d: &SP_DEVINFO_DATA) -> Res<()> {
        let mut key = SetupDiOpenDevRegKey(set.0, d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, KEY_SET_VALUE);
        if key == INVALID_HANDLE_VALUE as HKEY {
            key = SetupDiCreateDevRegKeyW(set.0, d, DICS_FLAG_GLOBAL, 0, DIREG_DEV, null(), null());
        }
        if key == INVALID_HANDLE_VALUE as HKEY {
            return Err(last("the device's registry key"));
        }
        let mut value = wide(INTERFACE);
        value.push(0);
        let r = RegSetValueExW(key, wide("DeviceInterfaceGUIDs").as_ptr(), 0, REG_MULTI_SZ, value.as_ptr().cast(), value.len() as u32 * 2);
        RegCloseKey(key);
        if r == 0 { Ok(()) } else { Err(format!("the interface's name: Windows error {r:#x}")) }
    }

    /// Only a restarted device shows its new interface name.
    unsafe fn restart(set: &Set, d: &SP_DEVINFO_DATA) -> Res<()> {
        let mut p: SP_PROPCHANGE_PARAMS = zeroed();
        p.ClassInstallHeader.cbSize = size_of::<SP_CLASSINSTALL_HEADER>() as u32;
        p.ClassInstallHeader.InstallFunction = DIF_PROPERTYCHANGE;
        (p.StateChange, p.Scope) = (DICS_PROPCHANGE, DICS_FLAG_CONFIGSPECIFIC);
        let ok = SetupDiSetClassInstallParamsW(set.0, d, &p.ClassInstallHeader, size_of::<SP_PROPCHANGE_PARAMS>() as u32) != 0
            && SetupDiCallClassInstaller(DIF_PROPERTYCHANGE, set.0, d) != 0;
        std::thread::sleep(Duration::from_millis(200));
        if ok { Ok(()) } else { Err(last("the device could not be restarted; plug it in again")) }
    }
}
