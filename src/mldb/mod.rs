//! The headset's USB bridge once Lumin runs (MLDB): adb's packets with Magic Leap's own service
//! names. Only the services named in this file can be sent. That is on purpose: one name the
//! headset understands burns a fuse for good, and there is no way to type a name here.
pub mod link;
pub mod shell;
pub mod usb;

use link::Link;
use rsa::{pkcs8::{EncodePrivateKey, LineEnding}, traits::PublicKeyParts, BigUint, RsaPrivateKey};
use shell::Shell;
use std::{fmt, io::{self, Read, Write}, path::{Path, PathBuf}, time::{Duration, Instant, SystemTime}};

#[derive(Debug)]
pub enum Error {
    /// The cable, the driver, a timeout, or nonsense from a cable that was pulled. Whether the headset acted is unknown.
    Io(io::Error),
    /// The headset, or our own checks, said no.
    Refused(String),
}
pub type Res<T> = Result<T, Error>;

pub fn refuse<T>(text: impl Into<String>) -> Res<T> {
    Err(Error::Refused(text.into()))
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "USB: {e}"),
            Error::Refused(t) => f.write_str(t),
        }
    }
}
impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}
impl From<Error> for String {
    fn from(e: Error) -> String {
        e.to_string()
    }
}

/// One pair of USB bulk endpoints. Every call is one transfer.
pub trait Transport {
    fn read(&mut self, max: usize, ms: u64) -> io::Result<Vec<u8>>;
    fn write(&mut self, data: &[u8], ms: u64) -> io::Result<usize>;
}

/// This computer's own key, made at the first pairing.
pub fn key_path() -> PathBuf {
    crate::files::config().join("host-key.pem")
}

pub fn key(path: &Path, create: bool) -> Res<RsaPrivateKey> {
    if !path.exists() && create {
        let k = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).map_err(|e| Error::Refused(e.to_string()))?;
        let pem = k.to_pkcs8_pem(LineEnding::LF).map_err(|e| Error::Refused(e.to_string()))?;
        std::fs::create_dir_all(path.parent().unwrap_or(Path::new(".")))?;
        // Whole or not at all: half a key would be in the way for good.
        let new = path.with_extension("new");
        let _ = std::fs::remove_file(&new);
        let mut f = crate::files::private(&new)?;
        f.write_all(pem.as_bytes()).and_then(|_| f.sync_all())?;
        drop(f);
        std::fs::rename(&new, path)?;
    }
    if !path.exists() {
        return refuse("this computer is not paired with a headset yet");
    }
    link::host_key(path)
}

pub const ONLY_ONE: &str = "connect only one headset";
pub const NOT_OURS: &str = "the headset does not accept this computer's key. Pair again";

/// Trouble on the cable that stays until somebody does something: see `usb::absent`.
pub fn away(why: &str) -> bool {
    ["no headset found", "so it is not running", "Access denied"].iter().any(|t| why.contains(t))
}

/// Keys of this computer that a headset may know: our own, and the one that Android's tools keep,
/// because a headset that was opened with other tools trusts that one. It is only read.
pub fn known_keys() -> Vec<PathBuf> {
    vec![key_path(), crate::files::home().join(".android").join("adbkey")]
}

/// Signs on with the first key that the headset accepts, beginning with the one that `last` says.
/// Only a refused key leads to the next one; a cable that is out does not.
pub fn first_accepted<T>(keys: &[PathBuf], last: &mut usize, mut sign_on: impl FnMut(&RsaPrivateKey) -> Res<T>) -> Res<T> {
    let mut why = Error::Refused("this computer is not paired with a headset yet".into());
    let first = *last;
    for i in (0..keys.len()).map(|i| (first + i) % keys.len()).filter(|i| keys[*i].is_file()) {
        let k = match link::host_key(&keys[i]) {
            Ok(k) => k,
            // Somebody else's file may be of another kind.
            Err(_) if i > 0 => continue,
            Err(e) => return Err(e),
        };
        match sign_on(&k) {
            Ok(t) => {
                *last = i;
                return Ok(t);
            }
            Err(Error::Refused(t)) if t == NOT_OURS => why = Error::Refused(t),
            Err(e) => return Err(e),
        }
    }
    Err(why)
}

/// The public half in Android's form: size, -1/n mod 2^32, n, 2^4096 mod n, e.
pub fn public_text(k: &RsaPrivateKey) -> Vec<u8> {
    let n = k.n();
    let le = |x: &BigUint| {
        let mut v = x.to_bytes_le();
        v.resize(256, 0);
        v
    };
    let low = u32::from_le_bytes(le(n)[..4].try_into().unwrap());
    let inverse = (0..5).fold(1u32, |x, _| x.wrapping_mul(2u32.wrapping_sub(low.wrapping_mul(x)))).wrapping_neg();
    let square = (BigUint::from(1u8) << 4096) % n;
    let raw = [&64u32.to_le_bytes()[..], &inverse.to_le_bytes(), &le(n), &le(&square), &65537u32.to_le_bytes()].concat();
    let mut text = base64(&raw).into_bytes();
    text.extend(b" ml1-unlock@local\0");
    text
}

fn base64(data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for c in data.chunks(3) {
        let n = (0..3).fold(0u32, |n, i| n << 8 | *c.get(i).unwrap_or(&0) as u32);
        for i in 0..4 {
            out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' });
        }
    }
    out
}

pub struct Device<T> {
    link: Link<T>,
}

/// Said when the headset stays silent after our question.
pub const NO_TRUST: &str = "the headset did not accept pairing. Put it on, keep it awake at the home menu, and try again. \
If no prompt ever appears inside the headset, use Temporary auto-pair mode";
/// A preinstalled app that nobody starts any more: it paired the headset with a program for desktop
/// computers. This computer may read its folder, so the answers of the root commands go there. The
/// app itself is neither changed nor started.
pub const ROOT_APP: &str = "com.magicleap.dcapairing";
/// Where that app sees its own files.
const ROOT_DIR: &str = "/documents/C1";
/// The same folder as root sees it. It is there since the headset's first start.
pub const ROOT_HOME: &str = "/data/user/1/apps/com.magicleap.dcapairing/documents/C1";
/// Up to 0.6.1 the answers lay with this game, whose start picture was changed for it. The store has
/// a full game under the same name, which takes the place of that picture.
const OLD_APP: &str = "com.magicleap.invaders";

const STAGING: &str = "sync:af8816ed-7b4d-4aeb-b87c-79d85f91214e";

/// Safe in a service's name, a path and a root shell's command. Later parts may begin with a digit:
/// the store had such apps, like com.arvizio.mrsimmerse.4.0 (seen on a user's headset, 2026-12-31).
pub fn app_id(name: &str) -> Res<&str> {
    let part = |p: &str| !p.is_empty() && p.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_');
    if name.len() <= 128 && name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.split('.').all(part) {
        Ok(name)
    } else {
        refuse(format!("not a package name: {name}"))
    }
}

fn word(kind: &[u8; 4], n: u32) -> Vec<u8> {
    [&kind[..], &n.to_le_bytes()].concat()
}

impl<T: Transport> Device<T> {
    pub fn new(link: Link<T>) -> Self {
        Device { link }
    }

    /// Asks one service and passes everything it says to `out`.
    fn run(&mut self, service: &str, ms: u64, out: &mut dyn FnMut(&[u8]) -> Res<()>) -> Res<Option<u8>> {
        self.link.open(service)?;
        let mut shell = Shell::default();
        while let Some(part) = self.link.next(ms)? {
            shell.feed(&part, &mut |_, x| out(x))?;
        }
        shell.finish(&mut |_, x| out(x))?;
        Ok(shell.exit)
    }

    fn text(&mut self, service: &str, ms: u64) -> Res<(String, Option<u8>)> {
        let mut v = vec![];
        let exit = self.run(service, ms, &mut |x| {
            v.extend(x);
            if v.len() > 8 << 20 { refuse("the answer is too large") } else { Ok(()) }
        })?;
        Ok((String::from_utf8_lossy(&v).trim_end().to_string(), exit))
    }

    pub fn packages(&mut self) -> Res<String> {
        Ok(self.text("packagesv2:", 60_000)?.0)
    }

    pub fn battery(&mut self) -> Res<String> {
        Ok(self.text("batteryv2:", 15_000)?.0)
    }

    /// The full name of the system that runs, with its version.
    pub fn release(&mut self) -> Res<String> {
        Ok(self.text("getprop:ro.build.fingerprint", 15_000)?.0.trim().to_string())
    }

    pub fn log(&mut self) -> Res<String> {
        Ok(self.text("logv2:-d", 60_000)?.0)
    }

    /// Services that must say "Success".
    fn must(&mut self, service: &str, ms: u64) -> Res<String> {
        let (t, exit) = self.text(service, ms)?;
        let good = t.lines().any(|l| l.trim_start().to_lowercase().starts_with("success"));
        if good && exit.unwrap_or(0) == 0 {
            Ok(t)
        } else {
            refuse(if t.is_empty() { "the headset gave no answer".into() } else { t })
        }
    }

    pub fn launch(&mut self, app: &str) -> Res<String> {
        self.must(&format!("launchv2: -f {}", app_id(app)?), 60_000)
    }

    /// The list of running apps.
    pub fn running(&mut self) -> Res<String> {
        Ok(self.text("psv2:", 15_000)?.0)
    }

    pub fn stop(&mut self, app: &str) -> Res<String> {
        Ok(self.text(&format!("terminatev2: -f {}", app_id(app)?), 60_000)?.0)
    }

    pub fn uninstall(&mut self, app: &str) -> Res<String> {
        if app == ROOT_APP {
            return refuse("the root shell answers through this app, so it stays");
        }
        Ok(self.text(&format!("uninstallv2: {}", app_id(app)?), 60_000)?.0)
    }

    /// Uploads a package and installs it. `update` keeps the data of an installed copy.
    pub fn install(&mut self, source: &mut dyn Read, update: bool, sent: &mut dyn FnMut(u64)) -> Res<String> {
        // A name of our own: the file's name could hold anything, also options.
        let name = format!("ml1-{:016x}.mpk", rand::random::<u64>());
        self.upload(source, &name, 0o100644, sent)?;
        let flag = if update { "-u " } else { "" };
        self.must(&format!("installv2: -c {flag}/data/local/tmp/{name}"), 300_000)
    }

    /// Reads one file as the app sees it. Needs the patch EXP-1.
    fn pull(&mut self, app: &str, path: &str) -> Res<Vec<u8>> {
        self.link.open(&format!("sync:{}", app_id(app)?))?;
        self.link.write(&[word(b"RECV", path.len() as u32), path.into()].concat())?;
        let (mut buf, mut out) = (vec![], vec![]);
        while let Some(part) = self.link.next(60_000)? {
            buf.extend(part);
            while buf.len() >= 8 {
                let size = u32::from_le_bytes(buf[4..8].try_into().unwrap()) as usize;
                let kind: [u8; 4] = buf[..4].try_into().unwrap();
                if &kind == b"DONE" {
                    self.link.close()?;
                    return Ok(out);
                }
                if !matches!(&kind, b"DATA" | b"FAIL") || size > 64 << 10 {
                    return refuse("unexpected answer to the read");
                }
                if buf.len() < 8 + size {
                    break;
                }
                let body: Vec<u8> = buf.drain(..8 + size).skip(8).collect();
                if &kind == b"FAIL" {
                    self.link.close()?;
                    return refuse(String::from_utf8_lossy(&body).into_owned());
                }
                out.extend(body);
                if out.len() > 16 << 20 {
                    self.link.close()?;
                    return refuse("the answer is larger than 16 MB");
                }
            }
        }
        refuse("the headset closed the read too early")
    }

    /// Whether a root command was ever answered here, by this version or by an older one. Quick, and
    /// nothing changes: a headset without the root shell need not be asked for long.
    pub fn had_root(&mut self) -> bool {
        [ROOT_APP, OLD_APP].iter().any(|a| self.pull(a, &format!("{ROOT_DIR}/rS")).is_ok())
    }

    /// Reads one file from the folder where the root shell leaves its answers.
    pub fn answer_file(&mut self, name: &str) -> Res<Vec<u8>> {
        // Two levels at most, and only names that our own scripts make.
        let good = |p: &str| !p.is_empty() && !p.starts_with('.') && p.bytes().all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b));
        if name.split('/').count() > 2 || !name.split('/').all(good) {
            return refuse(format!("not a name of ours: {name}"));
        }
        self.pull(ROOT_APP, &format!("{ROOT_DIR}/{name}"))
    }

    /// Leaves a file for the root shell in /data/local/tmp. Apps can read it there, not change it.
    pub fn leave_file(&mut self, data: &[u8], name: &str) -> Res<()> {
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'.') || name.starts_with('.') {
            return refuse(format!("not a name of ours: {name}"));
        }
        self.upload(&mut &data[..], name, 0o100400, &mut |_| ())
    }

    /// Asks for a normal restart. Nothing may stand after the colon: that would mean another mode.
    pub fn restart(&mut self) -> Res<()> {
        self.reboot("reboot:")
    }

    fn reboot(&mut self, service: &'static str) -> Res<()> {
        // It hangs up in the middle of its answer, see `link::broken`. A service that it does not
        // take, or a word instead of a restart, is a no.
        match self.text(service, 90_000) {
            Ok((t, _)) if !t.trim().is_empty() => refuse(t),
            Err(Error::Refused(t)) => refuse(t),
            _ => Ok(()),
        }
    }

    /// Asks for a restart into the chip's recovery mode, which leaves the display dark. The same word
    /// as `ml1 reboot forced-recovery`, seen to work on one headset. The service knows four words;
    /// this program only ever says this one and none.
    pub fn recovery(&mut self) -> Res<()> {
        self.reboot("reboot:forced-recovery")
    }

    /// Runs one shell command as root. The headset looks for one every ten seconds and runs it
    /// at most once.
    pub fn root(&mut self, command: &str, seconds: u64) -> Res<String> {
        self.root_with(command, &mut |start: Instant| {
            std::thread::sleep(Duration::from_secs(2));
            start.elapsed().as_secs() < seconds
        })
    }

    fn root_with(&mut self, command: &str, again: &mut dyn FnMut(Instant) -> bool) -> Res<String> {
        if command.trim().is_empty() || command.contains('\0') || command.len() > 8192 {
            return refuse("give one command of at most 8192 bytes");
        }
        // The answer starts with this word, so an old answer is never taken for the new one.
        let id = format!("ra1-{:016x}", rand::random::<u64>());
        self.upload(&mut root_file(&id, command).as_bytes(), "ra1c", 0o100644, &mut |_| ())?;
        let start = Instant::now();
        loop {
            let more = again(start);
            match self.pull(ROOT_APP, &format!("{ROOT_DIR}/ra1o")) {
                Ok(o) if o.starts_with(format!("{id}\n").as_bytes()) => return Ok(String::from_utf8_lossy(&o[id.len() + 1..]).into_owned()),
                Err(Error::Io(e)) => return Err(e.into()),
                _ if more => {}
                _ => return refuse("no answer from the root channel"),
            }
        }
    }

    fn upload(&mut self, source: &mut dyn Read, name: &str, mode: u32, sent: &mut dyn FnMut(u64)) -> Res<()> {
        self.link.open(STAGING)?;
        let dest = format!("{name},{mode}");
        self.link.write(&[word(b"SEND", dest.len() as u32), dest.into_bytes()].concat())?;
        let (mut buf, mut total) = (vec![0; self.link.limit() - 8], 0u64);
        while !self.link.interrupted() {
            let mut n = 0;
            while n < buf.len() {
                match source.read(&mut buf[n..])? {
                    0 => break,
                    k => n += k,
                }
            }
            if n == 0 {
                let now = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).map_or(0, |t| t.as_secs() as u32);
                self.link.write(&word(b"DONE", now))?;
                break;
            }
            self.link.write(&[&word(b"DATA", n as u32)[..], &buf[..n]].concat())?;
            total += n as u64;
            sent(total);
        }
        let mut reply = vec![];
        while let Some(part) = self.link.next(60_000)? {
            reply.extend(part);
            if reply.len() > 65536 {
                return refuse("the answer to the upload is too large");
            }
            if reply.len() >= 8 && reply.len() >= 8 + u32::from_le_bytes(reply[4..8].try_into().unwrap()) as usize {
                break;
            }
        }
        if reply != b"OKAY\0\0\0\0" {
            return refuse(format!("upload failed: {}", String::from_utf8_lossy(reply.get(8..).unwrap_or(b"no reason given"))));
        }
        Ok(())
    }
}

/// What the headset's script takes and runs. The first line tells it that this is for it.
pub fn root_file(id: &str, command: &str) -> String {
    format!("#ra1b\n{}\n{}\necho {id}\n{command}\n", mark(), hand_over(id))
}

/// The headset's script copies each answer beside every file called rS, and looks for those only
/// after the command. So a command can make that file itself, and its own answer already arrives.
/// It gets its name last, when owner and label are right. Without the app's folder nothing is made:
/// before somebody signs on in the headset, /data/user/1 is locked.
fn mark() -> String {
    format!(
        "(cd {ROOT_HOME}&&[ ! -f rS ]&&echo phydre >rS.new&&chown $(stat -c %u:%u .) rS.new&&\
         chcon $(ls -Zd .|cut -d' ' -f1) rS.new&&chmod 600 rS.new&&mv rS.new rS)</dev/null >/dev/null 2>&1"
    )
}

/// Runs beside the command: waits for its answer and gives it to the app, which alone can
/// hand it to us.
fn hand_over(id: &str) -> String {
    format!(
        "(cd {ROOT_HOME}||exit;i=0;while [ $i -lt 180 ];do i=$((i+1));sleep 1;\
         [ -f ra1o ]&&read l <ra1o&&[ \"$l\" = {id} ]&&\
         {{ chown $(stat -c %u:%g rS) ra1o;chcon $(ls -Z rS|cut -d' ' -f1) ra1o;chmod 644 ra1o;exit;}};\
         done)</dev/null >/dev/null 2>&1 &"
    )
}

/// Asks the headset to trust this computer. The person wearing it may have to agree.
pub fn pair(k: &RsaPrivateKey, patience: u64) -> Res<()> {
    let no_driver = crate::driver::missing().is_some();
    // Once it trusts us the headset leaves the bus for a moment; the check below decides.
    let absent = match usb::once(k, Some(patience)) {
        Ok(_) => false,
        // It was not there to begin with, so nobody was asked.
        Err(Error::Io(e)) => no_driver || e.kind() == io::ErrorKind::NotFound,
        Err(e) => return Err(e),
    };
    std::thread::sleep(Duration::from_secs(8));
    // It comes back with one interface more, and Windows then looks for its driver again. On a busy
    // computer that took 16 seconds (seen on Windows 11 with an imitation, 2026-12-28).
    let more = Duration::from_secs(if absent { 0 } else { 25 });
    while_away(more, || usb::connect(k).map(drop))
}

/// Tries again as long as the cable or the driver is the trouble. A no of the headset is final.
fn while_away<R>(limit: Duration, mut attempt: impl FnMut() -> Res<R>) -> Res<R> {
    let start = Instant::now();
    loop {
        match attempt() {
            Err(Error::Io(_)) if start.elapsed() < limit => {}
            r => return r,
        }
    }
}

#[cfg(test)]
mod tests;
