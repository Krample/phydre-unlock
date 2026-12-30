//! Will a headset with the kit's patches take this package? The rules come from
//! the 0.98.35 programs themselves; README.md says where each one was seen.
use crate::{fail, manifest::{self, Manifest}, tail::{self, Kind}, x509::*, zip::{Archive, Entry, Source}, Res};
use sha2::{Digest, Sha512};
use std::collections::HashSet;

/// `ro.ml.shipping.api.level` of 0.98.35, also fixed in its libml_platform.so.
pub const API_LEVEL: u32 = 10;
pub const LIST: &str = "digest.sha512.signed";
pub const LIST_START: &[u8] = b"#\xc2\xa1\x7fsha512sum -c\n";
/// Name and number of the certificates in the kernel of 0.98.35 (read from our own headset's image).
const STORE: [(&str, &str); 5] = [
    ("Magic Leap Root World", "e273a2325b103785"),
    ("Magic Leap Root Dev", "20fd7ab6da00abc3"),
    ("Magic Leap Root Dev", "e6d6f59065e5fba1"),
    ("Magic Leap Root Provisioned Sideload", "224255616f2db3d7"),
    ("Magic Leap Internal", "88f6822ad9928704"),
];
const SHEBANG: &[u8] = b"#!/system/bin/script/mxs";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Level {
    Ok,
    Note,
    Bad,
}

#[derive(Debug, PartialEq)]
pub enum App {
    Script,
    Native,
    Unknown,
}

pub struct Report {
    pub app: App,
    pub manifest: Manifest,
    pub lines: Vec<(Level, String)>,
    pub verdict: String,
    /// Who made it, if the headset has to ask its wearer about that at the first install.
    pub asks_for: Option<String>,
}

impl Report {
    pub fn good(&self) -> bool {
        self.app != App::Unknown && self.lines.iter().all(|l| l.0 != Level::Bad)
    }
}

/// The rule of the script runtime for a path in the list.
pub fn list_path_ok(path: &str) -> bool {
    path.len() >= 4 && path.ends_with(".js") && !path.starts_with(['/', '\\', '.']) && !path.contains("/./") && !path.contains("/../")
}

/// The list of scripts as (sum, path). The runtime ends itself at the first thing it does not like.
pub fn read_list(data: &[u8]) -> Res<Vec<(String, String)>> {
    let Some(mut rest) = data.strip_prefix(LIST_START) else { return fail("it does not start as it must") };
    let mut all = vec![];
    while rest.first().is_some_and(|b| b"0123456789abcdef".contains(b)) {
        let n = rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
        let line = String::from_utf8_lossy(&rest[..n]).into_owned();
        rest = rest.get(n + 1..).unwrap_or_default();
        let sum = line.bytes().take_while(|b| b"0123456789abcdef".contains(b)).count();
        if sum != 128 || line.len() < 131 || !matches!(&line.as_bytes()[128..130], b"  " | b" *") {
            return fail(format!("a line in it is broken: {}", line.chars().take(40).collect::<String>()));
        }
        let path = line[130..].to_string();
        if !list_path_ok(&path) {
            return fail(format!("it names {path}, and the runtime accepts only .js files inside the package"));
        }
        all.push((line[..128].to_string(), path));
    }
    match rest.strip_prefix(b"#\0") {
        None => fail("its end mark is missing"),
        Some([]) => fail("its signature is missing"),
        Some(_) => Ok(all),
    }
}

fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// SHA-512 or SHA-256 of the first `length` bytes.
fn sum_of(source: &dyn Source, length: u64, hash: Hash) -> Res<Vec<u8>> {
    let (mut long, mut short, mut at) = (Sha512::new(), sha2::Sha256::new(), 0);
    let mut buf = vec![0; 1 << 20];
    while at < length {
        let n = (length - at).min(buf.len() as u64) as usize;
        source.read(at, &mut buf[..n])?;
        if hash == Hash::Sha512 { long.update(&buf[..n]) } else { short.update(&buf[..n]) }
        at += n as u64;
    }
    Ok(if hash == Hash::Sha512 { long.finalize().to_vec() } else { short.finalize().to_vec() })
}

/// What a program's signature says.
enum Program {
    Good(Signature),
    Changed,
    Unsigned,
}

/// Unpacks a program once and checks its signature with whichever of `keys` it names.
fn program(z: &Archive, e: &Entry, keys: &[&Cert]) -> Res<(Program, Option<String>)> {
    let (mut hash, mut held) = (Sha512::new(), Vec::<u8>::new());
    z.stream(e, &mut |piece| {
        held.extend(piece);
        // the last bytes stay behind: they may be the signature
        if held.len() > 1 << 20 {
            let n = held.len() - tail::LONGEST;
            hash.update(&held[..n]);
            held.drain(..n);
        }
        true
    })?;
    let end = &held[held.len().saturating_sub(tail::LONGEST)..];
    let Some(t) = tail::read(end)? else { return Ok((Program::Unsigned, None)) };
    let content = &held[..held.len() - t.length];
    let profile = tail::profile(content);
    if t.kind != Kind::Pkcs7 {
        return Ok((Program::Changed, profile));
    }
    let s = Signature::from_der(&t.signature)?;
    hash.update(content);
    let digest = match s.hash {
        Hash::Sha512 => hash.finalize().to_vec(),
        Hash::Sha256 => s.hash.of(&{
            let mut all = z.read(e, 1 << 30)?;
            all.truncate(all.len() - t.length);
            all
        }),
    };
    let fits = keys.iter().filter(|k| s.names(k)).any(|k| s.fits(&digest, k));
    let known = keys.iter().any(|k| s.names(k));
    Ok((if fits || !known { Program::Good(s) } else { Program::Changed }, profile))
}

fn listing(names: &[String]) -> String {
    let more = names.len().saturating_sub(3);
    names[..names.len().min(3)].join(", ") + &if more > 0 { format!(" and {more} more") } else { String::new() }
}

struct Check<'a> {
    lines: Vec<(Level, String)>,
    roots: &'a [Cert],
}

impl Check<'_> {
    fn say(&mut self, level: Level, text: impl Into<String>) {
        self.lines.push((level, text.into()));
    }

    /// The certificate in the package: who made it, and does the kernel accept it? Returns the root's name.
    fn certificate(&mut self, cert: &Cert, app: &App) -> Option<String> {
        let name = |c: &Cert| name_part(&c.subject, 3).unwrap_or("?".into());
        // It matters for programs only: the script runtime's check is one of those that are patched.
        let level = if *app == App::Native { Level::Bad } else { Level::Note };
        if self.roots.is_empty() {
            self.say(Level::Note, format!("certificate of {} (number {}, valid until {}); its issuer was not checked: that needs the kernel's certificate list (`phydre roots`)", cert.owner(), cert.serial_hex(), cert.until));
            return None;
        }
        if let Some(root) = self.roots.iter().find(|r| r.issued(cert)) {
            self.say(Level::Ok, format!("certificate of {} (number {}), issued by {}. It ended {}, which the kernel ignores", cert.owner(), cert.serial_hex(), name(root), cert.until));
            return Some(name(root));
        }
        let copied = self.roots.iter().any(|r| name(r) == name(cert));
        let what = if copied {
            format!("self-made certificate that copies the name of {}, but not its key", name(cert))
        } else if cert.issued(cert) {
            format!("self-made certificate ({})", name(cert))
        } else {
            format!("certificate of {}, issued by {}, which the headset's kernel does not know", cert.owner(), name_part(&cert.issuer, 3).unwrap_or("?".into()))
        };
        self.say(level, what + if *app == App::Native { "" } else { ". Fine for a script app on a patched headset" });
        None
    }

    fn scripts(&mut self, z: &Archive, m: &Manifest) -> Res<()> {
        if !m.privileges.iter().any(|p| p == "MagicScript") {
            self.say(Level::Bad, "the manifest does not ask for the MagicScript privilege");
        }
        let Some(e) = z.find(LIST) else {
            self.say(Level::Bad, format!("{LIST} is missing: the install fails"));
            return Ok(());
        };
        let list = match read_list(&z.read(e, 16 << 20)?) {
            Ok(list) => list,
            Err(e) => {
                self.say(Level::Bad, format!("list of scripts: {e}. The app ends at its start (black screen)"));
                return Ok(());
            }
        };
        let mut changed = vec![];
        for (sum, path) in &list {
            match z.find(path) {
                None => changed.push(format!("{path} (missing)")),
                Some(e) if hex(&Sha512::digest(z.read(e, 256 << 20)?)) != *sum => changed.push(path.clone()),
                Some(_) => {}
            }
        }
        let listed: HashSet<&str> = list.iter().map(|l| &l.1[..]).collect();
        if changed.is_empty() {
            self.say(Level::Ok, format!("{} listed scripts, all unchanged", list.len()));
        } else {
            self.say(Level::Bad, format!("scripts that differ from their list: {}. The app ends at its start", listing(&changed)));
        }
        let absent: Vec<String> = z.entries.iter().filter(|e| e.name.ends_with(".js") && !listed.contains(&e.name[..])).map(|e| e.name.clone()).collect();
        let (needed, other): (Vec<_>, Vec<_>) = absent.into_iter().partition(|n| m.components.iter().any(|c| c.1 == *n));
        if !needed.is_empty() {
            self.say(Level::Bad, format!("the app's first script is not in the list: {}", listing(&needed)));
        }
        if !other.is_empty() {
            self.say(Level::Note, format!("scripts that are not in the list: {}. The app ends if it loads one of them", listing(&other)));
        }
        Ok(())
    }

    /// Whether a signature says that Magic Leap itself made it, as with apps from the store. Only the
    /// name and number: without the kernel's list nothing here can prove it, and the kernel decides
    /// in the end. The name alone is not enough: a root also issues the developers' certificates.
    fn says_store(s: &Signature) -> bool {
        let number = hex(&s.serial).trim_start_matches('0').to_string();
        name_part(&s.issuer, 3).is_some_and(|n| STORE.contains(&(&n[..], &number[..])))
    }

    /// Returns whether Magic Leap's own roots signed all of them, as with apps from the store.
    fn programs(&mut self, z: &Archive, programs: &[&Entry], cert: Option<&Cert>) -> Res<bool> {
        let keys: Vec<&Cert> = cert.into_iter().chain(self.roots).collect();
        let (mut good, mut unsigned, mut changed, mut others) = (0, vec![], vec![], vec![]);
        let mut unproven = vec![];
        let (mut store, mut signers) = (0, vec![]);
        let mut profiles = vec![];
        for e in programs {
            let (state, profile) = program(z, e, &keys)?;
            match state {
                Program::Good(s) if keys.iter().any(|k| s.names(k)) => {
                    good += 1;
                    let root = self.roots.iter().find(|k| s.names(k));
                    store += root.is_some() as usize;
                    let name = root.or(cert).map_or("?".into(), |c| if root.is_some() { name_part(&c.subject, 3).unwrap_or("?".into()) } else { c.owner() });
                    if !signers.contains(&name) {
                        signers.push(name);
                    }
                }
                Program::Good(s) if self.roots.is_empty() && Self::says_store(&s) => unproven.push(e.name.clone()),
                Program::Good(_) => others.push(e.name.clone()),
                Program::Unsigned => unsigned.push(e.name.clone()),
                Program::Changed => changed.push(e.name.clone()),
            }
            profiles.extend(profile.filter(|p| !profiles.contains(p)));
        }
        if good > 0 {
            self.say(Level::Ok, format!("{good} of {} programs and libraries carry a good signature of {}", programs.len(), signers.join(" and ")));
        }
        if !unproven.is_empty() {
            self.say(Level::Note, format!("{} of {} programs and libraries say that Magic Leap itself signed them, as in apps from its store. Not checked: that needs the kernel's certificate list (`phydre roots`)", unproven.len(), programs.len()));
        }
        let stranger = if cert.is_some() { "signed by somebody else" } else { "signed by a developer whose certificate is not in the package (look for the original)" };
        for (names, text) in [(unsigned, "without a signature"), (changed, "changed after signing"), (others, stranger)] {
            if !names.is_empty() {
                self.say(Level::Bad, format!("{text}: {}. The kernel refuses to load them", listing(&names)));
            }
        }
        Ok(store > 0 && store == programs.len())
    }
}

/// Reads only the ZIP directory and `manifest.xml` without reading or hashing the rest of a package.
pub fn peek_manifest(source: &dyn Source) -> Res<Manifest> {
    let size = source.size()?;
    let end = source.part(size - size.min(tail::LONGEST as u64), size.min(tail::LONGEST as u64) as usize)?;
    let signature = tail::read(&end)?;
    let content = size - signature.as_ref().map_or(0, |t| t.length as u64);
    let z = Archive::open(source, content)?;
    let Some(e) = z.find("manifest.xml") else { return fail("no manifest.xml: not a Magic Leap package") };
    manifest::parse(&z.read(e, 1 << 20)?)
}

pub fn check(source: &dyn Source, roots: &[Cert]) -> Res<Report> {
    use Level::*;
    let size = source.size()?;
    let end = source.part(size - size.min(tail::LONGEST as u64), size.min(tail::LONGEST as u64) as usize)?;
    let signature = tail::read(&end)?;
    let content = size - signature.as_ref().map_or(0, |t| t.length as u64);
    let z = Archive::open(source, content)?;
    let mut c = Check { lines: vec![], roots };

    let mut seen = HashSet::new();
    for e in &z.entries {
        let odd = e.name.trim_end_matches('/').split('/').any(|p| matches!(p, "" | "." | "..")) || e.name.contains('\\');
        if odd || !seen.insert(e.name.to_lowercase()) {
            c.say(Bad, format!("a strange or repeated file name: {}", e.name.escape_debug()));
        }
    }
    let Some(e) = z.find("manifest.xml") else { return fail("no manifest.xml: not a Magic Leap package") };
    let m = manifest::parse(&z.read(e, 1 << 20)?)?;

    let (mut programs, mut foreign) = (vec![], vec![]);
    let mut app = App::Unknown;
    for e in z.entries.iter().filter(|e| !e.is_dir() && e.size > 0) {
        let mut head = vec![];
        z.stream(e, &mut |p| {
            head.extend(&p[..p.len().min(64)]);
            head.len() < 32
        })?;
        let first = m.components.iter().any(|c| c.1 == e.name);
        if head.starts_with(b"\x7fELF") {
            // 64-bit (2), little-endian (1), ARM (183)
            let ours = head.len() >= 20 && head[4..6] == [2, 1] && head[18..20] == [183, 0];
            if ours { programs.push(e) } else { foreign.push(e.name.clone()) }
            if first {
                app = App::Native;
                if !ours {
                    c.say(Bad, format!("{} is not a program for the headset's processor (64-bit ARM)", e.name));
                }
            }
        } else if first && head.starts_with(SHEBANG) && app == App::Unknown {
            app = App::Script;
        }
    }
    if !foreign.is_empty() {
        c.say(Note, format!("{} programs for other computers, of no use here: {}", foreign.len(), listing(&foreign)));
    }
    for (name, program) in &m.components {
        if z.find(program).is_none() {
            c.say(Bad, format!("component {name} names a program that is not there: {program}"));
        }
    }
    match m.api {
        Some(n) if n > API_LEVEL => c.say(Bad, format!("wants API level {n}, but Lumin 0.98.35 has {API_LEVEL}: the install is refused")),
        Some(0) => c.say(Bad, "API level 0 is refused at the install"),
        _ => {}
    }

    // Behind the archive, Magic Leap's own tools put the certificate as text, then TAILDATA.
    let between = source.part(z.end, (content - z.end) as usize)?;
    let cert = if between.starts_with(b"-----BEGIN CERTIFICATE-----") { Some(Cert::from_pem(&between)?) } else { None };
    match &signature {
        None => c.say(Bad, "not signed"),
        Some(t) => match (&t.kind, &cert) {
            (Kind::Pkcs7, Some(cert)) => {
                let s = Signature::from_der(&t.signature)?;
                if s.names(cert) && s.fits(&sum_of(source, content, s.hash)?, cert) {
                    c.say(Ok, "the package is as its signer left it");
                } else {
                    c.say(Bad, "the package was changed after signing, or the download is damaged");
                }
            }
            (Kind::Pkcs7, None) => c.say(Note, "signed, but without the signer's certificate: not checked"),
            // The certificate is not in the package itself; a script app has it in the list's signature.
            (Kind::Plain { name, number }, _) => {
                let inner = z.find(LIST).and_then(|e| z.read(e, 16 << 20).ok()).and_then(|d| list_cert(&d));
                let digest = sum_of(source, content, Hash::Sha512)?;
                match inner {
                    Some(cert) if raw_fits(&digest, &t.signature, &cert) => {
                        c.say(Ok, "the package is as its signer left it");
                        c.certificate(&cert, &app);
                    }
                    Some(_) => c.say(Bad, "the package was changed after signing, or the download is damaged"),
                    None => {
                        // Then the archive's own checksums have to do.
                        for e in &z.entries {
                            z.stream(e, &mut |_| true)?;
                        }
                        let who = if name.is_empty() { "somebody without a name".into() } else { String::from_utf8_lossy(name) };
                        c.say(Note, format!("signed again by {who} (number {}), whose certificate is not in the package. Not checked, but no file is damaged", hex(number)));
                    }
                }
            }
        },
    }
    let root = cert.as_ref().and_then(|cert| c.certificate(cert, &app));
    let mut store = false;
    match app {
        App::Script => c.scripts(&z, &m)?,
        App::Native => store = c.programs(&z, &programs, cert.as_ref())?,
        App::Unknown => c.say(Bad, "neither a script app nor a program for the headset"),
    }

    let bad = c.lines.iter().any(|l| l.0 == Bad);
    let asks_for = cert.as_ref().filter(|_| app == App::Native && !store).map(Cert::owner);
    let verdict = match app {
        _ if bad => "will not work as it is".to_string(),
        App::Script => "should install and start (needs the patches MXS-1 and MXS-2)".into(),
        App::Native if store => "should install and start: Magic Leap itself signed the programs (needs the patches MXS-1 and MXS-2)".into(),
        App::Native if root.is_some() => format!("should install and start (needs MXS and NAT patches). Wear the headset: it asks once whether to trust {}", cert.map_or("?".into(), |c| c.owner())),
        App::Native => "cannot say for sure: who signed the programs was not checked. The headset decides when the app starts".into(),
        App::Unknown => "unknown".into(),
    };
    std::result::Result::Ok(Report { app, manifest: m, lines: c.lines, verdict, asks_for })
}

/// The signer's certificate from the signature at the end of a script list.
fn list_cert(data: &[u8]) -> Option<Cert> {
    let at = data.windows(2).position(|w| w == b"#\0")? + 2;
    embedded_cert(&data[at..])
}
