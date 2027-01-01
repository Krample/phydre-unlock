//! Against an imitation headset that follows the rules seen on real ones.
use super::*;
use rsa::{Pkcs1v15Sign, RsaPublicKey};
use std::collections::VecDeque;

#[derive(Default)]
struct Fake {
    out: VecDeque<Vec<u8>>,
    head: Option<Vec<u8>>,
    trusted: Option<RsaPublicKey>,
    agrees: bool,
    services: Vec<String>,
    file: Vec<u8>,
    refused_sums: u32,
    /// Takes a service and does not end its answer: `says`, then nothing. Or it `refuses` all.
    silent: bool,
    says: &'static str,
    refuses: bool,
    /// Answers an offered key with one more question for a signature.
    turns_down: bool,
}

impl Fake {
    fn reply(&mut self, cmd: &[u8; 4], a: u32, b: u32, data: &[u8]) {
        let c = u32::from_le_bytes(*cmd);
        let s: u32 = data.iter().map(|x| *x as u32).sum();
        self.out.push_back([c, a, b, data.len() as u32, s, !c].iter().flat_map(|w| w.to_le_bytes()).collect());
        if !data.is_empty() {
            self.out.push_back(data.to_vec());
        }
    }

    fn packet(&mut self, h: &[u8], d: &[u8]) {
        let w = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
        // The real one drops such a packet without a word.
        if w(4) != d.iter().map(|x| *x as u32).sum::<u32>() {
            self.refused_sums += 1;
            return;
        }
        let token = [7u8; 20];
        match &h[..4] {
            b"CNXN" => self.reply(b"AUTH", 1, 0, &token),
            b"AUTH" if w(1) == 2 => {
                let how = Pkcs1v15Sign { hash_len: Some(20), prefix: link::SHA1_PREFIX.into() };
                match self.trusted.as_ref().is_some_and(|k| k.verify(how, &token, d).is_ok()) {
                    true => self.reply(b"CNXN", 0x0100_0000, 4096, b"device::\0"),
                    false => self.reply(b"AUTH", 1, 0, &token),
                }
            }
            b"AUTH" if w(1) == 3 && self.agrees => {
                self.trusted = Some(parse_public(d));
                self.reply(b"CNXN", 0x0100_0000, 4096, b"device::\0");
            }
            b"AUTH" if self.turns_down => self.reply(b"AUTH", 1, 0, &token),
            b"AUTH" => {}
            b"OPEN" => {
                let name = String::from_utf8_lossy(&d[..d.len() - 1]).into_owned();
                if self.refuses {
                    return self.reply(b"CLSE", 0, w(1), b"");
                }
                self.reply(b"OKAY", 9, w(1), b"");
                if self.silent {
                    if !self.says.is_empty() {
                        self.reply(b"WRTE", 9, w(1), self.says.as_bytes());
                    }
                } else if !name.starts_with("sync:") {
                    let text = if name.starts_with("installv2:") { "Successfully installed com.x.y\n" } else { "Success\n" };
                    self.reply(b"WRTE", 9, w(1), &[&[1][..], &(text.len() as u32).to_le_bytes(), text.as_bytes(), &[3, 1, 0, 0, 0, 0]].concat());
                    self.reply(b"CLSE", 9, w(1), b"");
                }
                self.services.push(name);
            }
            b"WRTE" => {
                self.reply(b"OKAY", 9, w(1), b"");
                match &d[..4] {
                    b"DATA" => self.file.extend(&d[8..]),
                    b"DONE" => {
                        self.reply(b"WRTE", 9, w(1), b"OKAY\0\0\0\0");
                        self.reply(b"CLSE", 9, w(1), b"");
                    }
                    _ => {}
                }
            }
            _ => {}
        }
    }
}

fn parse_public(d: &[u8]) -> RsaPublicKey {
    let text = std::str::from_utf8(d).unwrap().split(' ').next().unwrap();
    let val = |c: u8| match c { b'A'..=b'Z' => c - 65, b'a'..=b'z' => c - 71, b'0'..=b'9' => c + 4, b'+' => 62, _ => 63 } as u32;
    let raw: Vec<u8> = text.trim_end_matches('=').as_bytes().chunks(4).flat_map(|c| {
        let n = c.iter().fold(0, |n, x| n << 6 | val(*x)) << (6 * (4 - c.len()));
        n.to_be_bytes()[1..c.len()].to_vec()
    }).collect();
    assert_eq!(raw.len(), 524);
    let n = BigUint::from_bytes_le(&raw[8..264]);
    let inverse = u32::from_le_bytes(raw[4..8].try_into().unwrap());
    assert_eq!(inverse.wrapping_mul(u32::from_le_bytes(raw[8..12].try_into().unwrap())).wrapping_add(1), 0);
    assert_eq!(BigUint::from_bytes_le(&raw[264..520]), (BigUint::from(1u8) << 4096) % &n);
    RsaPublicKey::new(n, BigUint::from(65537u32)).unwrap()
}

impl Transport for &mut Fake {
    fn read(&mut self, _: usize, _: u64) -> io::Result<Vec<u8>> {
        self.out.pop_front().ok_or(io::ErrorKind::TimedOut.into())
    }
    fn write(&mut self, data: &[u8], _: u64) -> io::Result<usize> {
        match self.head.take() {
            None if data[12..16] != [0; 4] => self.head = Some(data.to_vec()),
            None => self.packet(data, b""),
            Some(h) => self.packet(&h, data),
        }
        Ok(data.len())
    }
}

#[test]
fn pairs_then_installs() {
    let k = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
    let mut f = Fake::default();
    // Unknown key: no trust without asking, and silence when nobody agrees.
    assert!(Link::new(&mut f).connect(&k, false).is_err());
    assert!(Link::new(&mut f).connect(&k, true).unwrap_err().to_string().contains("did not accept pairing"));
    f.agrees = true;
    Link::new(&mut f).connect(&k, true).unwrap();
    let mut link = Link::new(&mut f);
    link.connect(&k, false).unwrap();
    let mut d = Device::new(link);
    let file: Vec<u8> = (0..20_000u32).map(|i| i as u8).collect();
    assert!(d.install(&mut &file[..], true, &mut |_| ()).unwrap().contains("installed"));
    d.launch("com.x.y").unwrap();
    for bad in ["-f", "1.x", "a b", "", "a;b"] {
        assert!(d.launch(bad).is_err());
    }
    drop(d);
    assert_eq!(f.file, file);
    assert_eq!(f.refused_sums, 0);
    assert!(f.services[1].starts_with("installv2: -c -u /data/local/tmp/ml1-"), "{:?}", f.services);
    assert_eq!(f.services[2], "launchv2: -f com.x.y");
}

/// One word after this colon would mean another mode, and another service burns a fuse.
#[test]
fn a_restart_is_exactly_that() {
    let k = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
    let mut f = Fake { agrees: true, ..Default::default() };
    Link::new(&mut f).connect(&k, true).unwrap();
    let mut link = Link::new(&mut f);
    link.connect(&k, false).unwrap();
    let mut d = Device::new(link);
    let _ = d.restart();
    d.leave_file(b"x", "ml1rs.0").unwrap();
    for bad in ["", "../x", "a/b", "a,b", ".x", "a b"] {
        assert!(d.leave_file(b"x", bad).is_err(), "{bad}");
    }
    for bad in ["", "../x", "a/../b", "a/b/c", "/x", "bk/.x", "a b"] {
        assert!(d.answer_file(bad).is_err(), "{bad}");
    }
    let _ = d.recovery();
    drop(d);
    assert_eq!(f.services, ["reboot:", STAGING, "reboot:forced-recovery"]);
}

#[test]
fn base64_lengths() {
    assert_eq!([base64(b"a"), base64(b"ab"), base64(b"abc")], ["YQ==", "YWI=", "YWJj"]);
}

/// The same key through Android's own tool: ADB_KEY=<private key> cargo test, with the .pub beside it.
#[test]
fn public_half_is_adbs() {
    let Some(p) = std::env::var_os("ADB_KEY") else { return eprintln!("skipped: ADB_KEY is not set") };
    let k = super::link::host_key(std::path::Path::new(&p)).unwrap();
    let theirs = std::fs::read_to_string(std::path::Path::new(&p).with_extension("pub")).unwrap();
    let ours = String::from_utf8(super::public_text(&k)).unwrap();
    assert_eq!(ours.split(' ').next(), theirs.split(' ').next());
}

#[test]
fn a_key_that_the_headset_knows_from_other_tools() {
    let dir = std::env::temp_dir().join(format!("ml1-keys-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let keys = [dir.join("own.pem"), dir.join("adbkey")];
    let mut last = 0;
    let mut tried = 0;
    assert!(first_accepted(&keys, &mut last, |_| Ok(())).unwrap_err().to_string().contains("not paired"));
    // Something else under that name is passed over. What a cut-off pairing left is not in the way.
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(keys[0].with_extension("new"), "-----BEGIN PRIV").unwrap();
    key(&keys[0], true).unwrap();
    assert!(!keys[0].with_extension("new").exists());
    std::fs::write(&keys[1], "not a key").unwrap();
    assert_eq!(first_accepted(&keys, &mut last, |_| { tried += 1; refuse::<()>(NOT_OURS) }).unwrap_err().to_string(), NOT_OURS);
    assert_eq!(tried, 1);
    std::fs::remove_file(&keys[1]).unwrap();
    let theirs = key(&keys[1], true).unwrap();
    let knows = |k: &RsaPrivateKey| if *k == theirs { Ok(()) } else { refuse(NOT_OURS) };
    first_accepted(&keys, &mut last, knows).unwrap();
    assert_eq!(last, 1);
    // From now on it comes first, and the own one still gets its turn.
    tried = 0;
    first_accepted(&keys, &mut last, |k| { tried += 1; knows(k) }).unwrap();
    assert_eq!(tried, 1);
    first_accepted(&keys, &mut last, |k| if *k == theirs { refuse(NOT_OURS) } else { Ok(()) }).unwrap();
    assert_eq!(last, 0);
    // A pulled cable says nothing about keys.
    tried = 0;
    assert!(matches!(first_accepted(&keys, &mut last, |_| { tried += 1; Err::<(), _>(io::Error::other("x").into()) }), Err(Error::Io(_))));
    assert_eq!(tried, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn a_new_key_goes_to_the_program_that_can_ask() {
    use super::usb::pick;
    for (all, ask, want) in [(&[0x45][..], true, 0), (&[0x45], false, 0), (&[0x44, 0x45], false, 0), (&[0x44, 0x45], true, 1), (&[0x44], true, 0)] {
        assert_eq!(pick(all, ask), want, "{all:?} {ask}");
    }
}

/// After the yes the headset leaves the cable, and Windows needs a while until it has its driver again.
#[test]
fn waits_for_a_headset_that_comes_back() {
    let away = || Error::Io(io::Error::new(io::ErrorKind::NotFound, "no headset found"));
    let attempt = |limit, back_after: u32, no: bool| {
        let mut n = 0;
        let r = while_away(Duration::from_millis(limit), || {
            n += 1;
            std::thread::sleep(Duration::from_millis(5));
            if n <= back_after { Err(away()) } else if no { refuse(NOT_OURS) } else { Ok(()) }
        });
        (r.map_err(|e| e.to_string()), n)
    };
    assert_eq!(attempt(60_000, 4, false), (Ok(()), 5));
    assert_eq!(attempt(60_000, 1, true), (Err(NOT_OURS.into()), 2), "a no is final");
    let (r, n) = attempt(30, u32::MAX, false);
    assert!(r.unwrap_err().contains("no headset found") && n > 1);
    assert_eq!(attempt(0, 1, false).1, 1, "never there: only the usual tries");
}

/// A headset that leaves the cable. On the first real Windows computer (2026-12-28) the read that
/// was waiting then brought 24 bytes that made no sense, or a packet that nobody had asked for.
struct Leaves<'a> {
    fake: &'a mut Fake,
    /// What comes once, when the imitation has nothing more to say. Then it is gone.
    last: Option<Vec<u8>>,
}
impl Transport for Leaves<'_> {
    fn read(&mut self, max: usize, ms: u64) -> io::Result<Vec<u8>> {
        // Only a small read waits for a packet. The big one clears away old ones at the start.
        match (&mut &mut *self.fake).read(max, ms) {
            Err(_) if max == 24 => self.last.take().ok_or(io::ErrorKind::NotConnected.into()),
            r => r,
        }
    }
    fn write(&mut self, data: &[u8], ms: u64) -> io::Result<usize> {
        (&mut &mut *self.fake).write(data, ms)
    }
}

fn header(cmd: &[u8; 4], a: u32, b: u32) -> Vec<u8> {
    let c = u32::from_le_bytes(*cmd);
    [c, a, b, 0, 0, !c].iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// "USB: " is what a backup or a restore waits for, and `pair` for the same kind of error.
fn is_the_cable(e: &Error) -> bool {
    matches!(e, Error::Io(e) if e.kind() != io::ErrorKind::TimedOut) && e.to_string().starts_with("USB: ")
}

#[test]
fn nonsense_from_a_headset_that_leaves_is_no_refusal() {
    let k = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
    for last in [Some(vec![0; 24]), Some(vec![7; 24]), None] {
        // While somebody agrees to the pairing.
        let mut f = Fake::default();
        let e = Link::new(Leaves { fake: &mut f, last }).connect(&k, true).unwrap_err();
        assert!(is_the_cable(&e), "{e}");
    }
    // In the middle of an answer.
    for last in [vec![0; 24], header(b"OKAY", 9, 1), header(b"WRTE", 8, 1), header(b"SYNC", 9, 1)] {
        let mut f = Fake { agrees: true, silent: true, ..Default::default() };
        Link::new(&mut f).connect(&k, true).unwrap();
        let mut link = Link::new(Leaves { fake: &mut f, last: Some(last.clone()) });
        link.connect(&k, false).unwrap();
        let e = Device::new(link).battery().unwrap_err();
        assert!(is_the_cable(&e), "{last:x?}: {e}");
    }
}

#[test]
fn a_restart_may_end_in_nonsense_but_not_in_a_no() {
    let k = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
    let restart = |last: Option<Vec<u8>>, says: &'static str, refuses: bool| {
        let mut f = Fake { agrees: true, silent: true, says, refuses, ..Default::default() };
        Link::new(&mut f).connect(&k, true).unwrap();
        let mut link = Link::new(Leaves { fake: &mut f, last });
        link.connect(&k, false).unwrap();
        Device::new(link).restart().map_err(|e| e.to_string())
    };
    for last in [None, Some(vec![0; 24]), Some(header(b"OKAY", 9, 1)), Some(header(b"CLSE", 9, 1))] {
        assert_eq!(restart(last.clone(), "", false), Ok(()), "{last:x?}");
    }
    assert!(restart(Some(header(b"CLSE", 9, 1)), "not allowed", false).unwrap_err().contains("not allowed"));
    assert!(restart(None, "", true).unwrap_err().contains("refused the service"));
}

/// Both came from the store and were on a user's headset (31 December 2026).
#[test]
fn names_of_apps() {
    for good in ["com.a.b", "release.5.0.mrsimmerse.arvizio.io", "com.arvizio.mrsimmerse.4.0", "a_b.c_1", "a"] {
        assert_eq!(app_id(good).unwrap(), good);
    }
    for bad in ["", ".", "a.", ".a", "a..b", "../x", "a/b", "-f", "a.-f", "a b", "a;b", "a'b", "a$b", "a\nb", "1.a", "_a", "ä.b", &"a".repeat(129)] {
        assert!(app_id(bad).is_err(), "{bad}");
    }
}

/// A user's new headset asked for a signature again within seconds, with nobody asked. That is no
/// "pair again": the person needs the way to the pairing help.
#[test]
fn a_new_key_that_is_turned_down_at_once() {
    let k = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).unwrap();
    let mut f = Fake { turns_down: true, ..Default::default() };
    assert_eq!(Link::new(&mut f).connect(&k, true).unwrap_err().to_string(), NO_TRUST);
    assert_eq!(Link::new(&mut f).connect(&k, false).unwrap_err().to_string(), NOT_OURS);
}

#[test]
fn a_headset_that_does_not_run_is_not_called_absent() {
    use super::usb::absent;
    use crate::{engine::DO_NOT_START, usb::Mode};
    assert!(absent(&[], true).contains("no headset found"));
    let (fast, dark) = (absent(&[Mode::Fastboot], false), absent(&[Mode::Recovery], false));
    assert!(fast.contains("fastboot") && fast.contains("press Power"));
    assert!(dark.contains("recovery mode") && dark.contains("Check it first") && !dark.contains("press Power"));
    // Half changed, it must stay off.
    for m in [Mode::Fastboot, Mode::Recovery] {
        let t = absent(&[m], true);
        assert!(t.contains(DO_NOT_START) && !t.contains("press Power"), "{t}");
    }
}
