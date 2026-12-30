//! Whole packages: made here, with a key made here.
use crate::{check::*, der::*, sign::*, x509::*, zip, zip::Source};
use rsa::{pkcs1v15::Pkcs1v15Sign, pkcs8::{EncodePrivateKey, LineEnding}, rand_core::OsRng, traits::PublicKeyParts, RsaPrivateKey};
use sha2::{Digest, Sha512};
use std::{fs, path::PathBuf, sync::OnceLock};

const MANIFEST: &str = r#"<manifest xmlns:ml="magicleap" ml:package="com.local.test" ml:version_name="1">
<application ml:visible_name="Test" ml:min_api_level="2"><component ml:name=".u" ml:binary_name="bin/index.js"/>
<uses-privilege ml:name="MagicScript"/></application></manifest>"#;
const INDEX: &[u8] = b"#!/system/bin/script/mxs\nimport './src/main.js';\n";

fn oid(last: u8) -> Vec<u8> {
    put(OID, &[&[0x55, 4, last]])
}

fn name(text: &str) -> Vec<u8> {
    let part = |n: u8, t: &str| put(SET, &[&put(SEQUENCE, &[&oid(n), &put(0x0c, &[t.as_bytes()])])]);
    put(SEQUENCE, &[&part(10, "Tests"), &part(3, text)])
}

/// A certificate for `key`, issued by `by`.
fn cert(subject: &str, serial: u8, key: &RsaPrivateKey, issuer: &str, by: &RsaPrivateKey) -> Vec<u8> {
    cert_with(subject, &[serial], key, issuer, by)
}

fn cert_with(subject: &str, serial: &[u8], key: &RsaPrivateKey, issuer: &str, by: &RsaPrivateKey) -> Vec<u8> {
    let kind = put(SEQUENCE, &[&put(OID, &[&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 0x0d]]), &[NULL, 0]]);
    let numbers = put(SEQUENCE, &[&put(INTEGER, &[&[0], &key.n().to_bytes_be()]), &put(INTEGER, &[&key.e().to_bytes_be()])]);
    let public = put(SEQUENCE, &[&put(SEQUENCE, &[&put(OID, &[&[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1]]), &[NULL, 0]]), &put(3, &[&[0], &numbers])]);
    let dates = put(SEQUENCE, &[&put(0x17, &[b"190101000000Z"]), &put(0x17, &[b"200102000000Z"])]);
    let tbs = put(SEQUENCE, &[&put(0xa0, &[&put(INTEGER, &[&[2]])]), &put(INTEGER, &[serial]), &kind, &name(issuer), &dates, &name(subject), &public]);
    let value = by.sign(Pkcs1v15Sign::new::<Sha512>(), &Sha512::digest(&tbs)).unwrap();
    put(SEQUENCE, &[&tbs, &kind, &put(3, &[&[0], &value])])
}

fn keys() -> &'static [RsaPrivateKey; 2] {
    static KEYS: OnceLock<[RsaPrivateKey; 2]> = OnceLock::new();
    KEYS.get_or_init(|| std::array::from_fn(|_| RsaPrivateKey::new(&mut OsRng, 2048).unwrap()))
}

fn pem(der: &[u8]) -> String {
    let set = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let text: String = der.chunks(3).map(|c| {
        let v = c.iter().fold(0u32, |a, b| a << 8 | *b as u32) << (8 * (3 - c.len()));
        (0..4).map(|i| if i <= c.len() { set[(v >> (18 - 6 * i) & 63) as usize] as char } else { '=' }).collect::<String>()
    }).collect();
    format!("-----BEGIN CERTIFICATE-----\n{text}\n-----END CERTIFICATE-----\n")
}

fn folder(name: &str) -> PathBuf {
    let p = std::env::temp_dir().join(format!("ml1-mpk-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

fn identity(name: &str) -> Identity {
    let p = folder(name).join("own.pem");
    let key = &keys()[0];
    let text = key.to_pkcs8_pem(LineEnding::LF).unwrap().to_string() + &pem(&cert("Own", 5, key, "Own", key));
    fs::write(&p, text).unwrap();
    let id = Identity::load(&p, &p).unwrap();
    fs::remove_dir_all(p.parent().unwrap()).unwrap();
    id
}

fn package(files: &[(&str, &[u8])]) -> Vec<u8> {
    let (mut data, mut records) = (vec![], vec![]);
    for (name, body) in files {
        zip::append(&mut data, &mut records, name, body, [0, 0, 0x21, 0x5c], 0o644, false);
    }
    zip::finish(data, &records).unwrap()
}

fn script_app() -> Vec<u8> {
    package(&[("manifest.xml", MANIFEST.as_bytes()), ("bin/index.js", INDEX), ("bin/src/main.js", b"print('hello');"), ("res/a.png", b"picture")])
}

/// All lines that say BAD, and the verdict.
fn bad(file: &Vec<u8>, roots: &[Cert]) -> String {
    let r = check(file, roots).unwrap();
    assert_eq!(r.good(), !r.verdict.starts_with("will not"), "{}", r.verdict);
    r.lines.iter().filter(|l| l.0 == Level::Bad).map(|l| l.1.clone() + "\n").collect()
}

#[test]
fn a_signed_script_app_passes_and_signing_again_changes_nothing() {
    let id = identity("again");
    assert!(bad(&script_app(), &[]).contains("not signed"));
    let once = sign(&script_app(), &id).unwrap();
    assert_eq!(bad(&once, &[]), "");
    assert_eq!(sign(&once, &id).unwrap(), once);
}

#[test]
fn every_change_after_signing_is_noticed() {
    let file = sign(&script_app(), &identity("change")).unwrap();
    for i in (0..file.len()).step_by(7) {
        let mut other = file.clone();
        other[i] ^= 1;
        // The number of the signer in the last block is information only.
        if check(&other, &[]).is_ok_and(|r| r.good()) {
            let end = file.len() - crate::tail::MAGIC.len() - 12;
            assert!((end - 256 - 4..end - 256).contains(&i) || (end + 5..end + 8).contains(&i), "byte {i} of {}", file.len());
        }
    }
}

#[test]
fn a_list_with_other_files_means_a_black_screen() {
    // What the kit's own signer does: it lists every file.
    let id = identity("list");
    let sum = |d: &[u8]| Sha512::digest(d).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let with = |list: Vec<u8>| package(&[("manifest.xml", MANIFEST.as_bytes()), ("bin/index.js", INDEX), ("bin/src/main.js", b"1"), (LIST, &list)]);
    let line = |d: &[u8], n: &str| format!("{}  {n}\n", sum(d)).into_bytes();
    let good = [line(INDEX, "bin/index.js"), line(b"1", "bin/src/main.js")].concat();
    let whole = |lines: &[u8], end: &[u8]| [LIST_START, lines, end].concat();
    let look = |list| bad(&with(list), &[]);
    assert_eq!(look(whole(&good, b"#\0x")), "not signed\n");
    assert!(look(whole(&[line(MANIFEST.as_bytes(), "manifest.xml"), good.clone()].concat(), b"#\0x")).contains("it names manifest.xml"));
    assert!(look(whole(&good, b"#\0")).contains("signature is missing"));
    assert!(look(whole(&good, b"")).contains("end mark"));
    assert!(look([&good[..], b"#\0x"].concat()).contains("does not start"));
    let capitals = look(whole(format!("{}  bin/index.js\n", sum(INDEX).to_uppercase()).as_bytes(), b"#\0x"));
    assert!(capitals.contains("end mark") || capitals.contains("is broken"), "{capitals}");
    assert!(look(whole(&line(b"other", "bin/index.js"), b"#\0x")).contains("differ from their list: bin/index.js"));
    assert!(look(whole(&line(b"1", "bin/src/main.js"), b"#\0x")).contains("first script is not in the list"));
    assert!(look(whole(&[good.clone(), line(b"1", "bin/gone.js")].concat(), b"#\0x")).contains("bin/gone.js (missing)"));
    // Not listed and not the first one: only a hint.
    let r = check(&with(whole(&line(INDEX, "bin/index.js"), b"#\0x")), &[]).unwrap();
    assert!(r.lines.iter().any(|l| l.0 == Level::Note && l.1.contains("bin/src/main.js")));
    // Signing puts it right.
    let kit = with(whole(&[line(MANIFEST.as_bytes(), "manifest.xml"), good].concat(), b"#\0x"));
    assert_eq!(bad(&sign(&kit, &id).unwrap(), &[]), "");
}

/// A native app in the form of Magic Leap's own tools.
fn native(developer: &[u8], key: &RsaPrivateKey, spoil: bool, bare: bool) -> Vec<u8> {
    let c = Cert::from_der(developer).unwrap();
    let block = |data: &[u8]| {
        let s = sign_detached(data, &c, key).unwrap();
        [&s[..], &[0, 0, 2, 0, 0, 0, 0, 0], &(s.len() as u32).to_be_bytes(), crate::tail::MAGIC].concat()
    };
    let mut elf = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0\x03\0\xb7\0".to_vec();
    elf.extend(vec![1; 3 << 20]);
    let sign = if bare { vec![] } else { block(&elf) };
    elf.extend(sign);
    if spoil {
        elf[2_000_000] ^= 1;
    }
    let text = MANIFEST.replace("bin/index.js", "bin/app");
    let zip = package(&[("manifest.xml", text.as_bytes()), ("bin/app", &elf)]);
    let all = [zip, pem(developer).into_bytes(), vec![0; 89]].concat();
    let end = block(&all);
    [all, end].concat()
}

#[test]
fn native_apps_need_a_known_issuer_and_whole_programs() {
    let [dev, root] = keys();
    let roots = [Cert::from_der(&cert("Root", 1, root, "Root", root)).unwrap()];
    let good = cert("Dev", 2, dev, "Root", root);
    let r = check(&native(&good, dev, false, false), &roots).unwrap();
    assert!(r.good() && r.app == App::Native && r.verdict.contains("trust Tests"), "{:?}", r.lines);
    assert!(bad(&native(&good, dev, true, false), &roots).contains("changed after signing: bin/app"));
    assert!(bad(&native(&good, dev, false, true), &roots).contains("without a signature: bin/app"));
    let own = cert("Dev", 2, dev, "Dev", dev);
    assert!(bad(&native(&own, dev, false, false), &roots).contains("self-made certificate (Dev)"));
    // The names are right, but the root did not sign it.
    let forged = cert("Dev", 2, dev, "Root", dev);
    assert!(bad(&native(&forged, dev, false, false), &roots).contains("issued by Root, which"));
    let copy = cert("Root", 1, dev, "Root", dev);
    assert!(bad(&native(&copy, dev, false, false), &roots).contains("copies the name of Root"));
    // Without the kernel's list there is no promise.
    assert!(check(&native(&good, dev, false, false), &[]).unwrap().verdict.starts_with("cannot say"));
    assert!(sign(&native(&good, dev, false, false), &identity("native")).unwrap_err().0.contains("native app"));
}

#[test]
fn a_too_high_api_level_is_refused() {
    let text = MANIFEST.replace("min_api_level=\"2\"", "min_api_level=\"11\"");
    let file = package(&[("manifest.xml", text.as_bytes()), ("bin/index.js", INDEX)]);
    assert!(bad(&sign(&file, &identity("api")).unwrap(), &[]).contains("API level 11"));
}

#[test]
fn a_folder_is_packed_the_same_way_every_time() {
    let (id, p) = (identity("pack"), folder("pack-in"));
    fs::create_dir_all(p.join("bin/src")).unwrap();
    for (name, body) in [("bin/src/main.js", &b"1"[..]), ("manifest.xml", MANIFEST.as_bytes()), ("bin/index.js", INDEX), (".hidden", b"x"), (LIST, b"old")] {
        fs::write(p.join(name), body).unwrap();
    }
    let one = sign(&pack(&p).unwrap(), &id).unwrap();
    assert_eq!(one, sign(&pack(&p).unwrap(), &id).unwrap());
    assert_eq!(bad(&one, &[]), "");
    let names = |d: &Vec<u8>| zip::Archive::open(d, d.size().unwrap()).unwrap().entries.iter().map(|e| e.name.clone()).collect::<Vec<_>>();
    assert_eq!(names(&one), ["manifest.xml", "bin/index.js", "bin/src/main.js", LIST]);
    // On Windows only an administrator can make a link.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("/etc/passwd", p.join("link.js")).unwrap();
        assert!(pack(&p).is_err());
    }
    fs::remove_dir_all(p).unwrap();
}

#[test]
fn a_store_app_can_be_packed_again_and_a_developers_cannot() {
    let [dev, root] = keys();
    let root_cert = cert("Root", 1, root, "Root", root);
    let roots = [Cert::from_der(&root_cert).unwrap()];
    let id = identity("store");
    for (own, key, good) in [(&root_cert, root, true), (&cert("Dev", 2, dev, "Root", root), dev, false)] {
        let file = native(own, key, false, false);
        let z = zip::Archive::open(&file, file.len() as u64 - 2000).unwrap();
        let p = folder("store-in");
        fs::create_dir_all(p.join("bin")).unwrap();
        for e in &z.entries {
            fs::write(p.join(&e.name), z.read(e, 1 << 30).unwrap()).unwrap();
        }
        let again = sign(&pack(&p).unwrap(), &id).unwrap();
        fs::remove_dir_all(p).unwrap();
        let r = check(&again, &roots).unwrap();
        assert_eq!(r.good(), good, "{:?}", r.lines);
        assert!(if good { r.verdict.contains("Magic Leap itself") } else { bad(&again, &roots).contains("look for the original") });
    }
}

/// Most people have no list of the kernel's certificates. An app from the store must not be refused
/// for that; one that a developer signed, and whose certificate is gone, still is.
#[test]
fn without_the_kernels_list_a_store_app_is_no_error() {
    let [dev, root] = keys();
    let id = identity("nolist");
    let (world, store) = ("Magic Leap Root World", &[0, 0xe2, 0x73, 0xa2, 0x32, 0x5b, 0x10, 0x37, 0x85][..]);
    // The third is a developer's: Magic Leap's root issued the certificate, but did not sign the program.
    for (name, number, key, good) in [(world, store, root, true), ("Some Developer", &[1], dev, false), (world, &[0x49, 0x0a], dev, false)] {
        for spoil in [false, true] {
            let file = native(&cert_with(name, number, key, name, key), key, spoil, false);
            let z = zip::Archive::open(&file, file.len() as u64 - 2000).unwrap();
            let p = folder("nolist-in");
            fs::create_dir_all(p.join("bin")).unwrap();
            for e in &z.entries {
                fs::write(p.join(&e.name), z.read(e, 1 << 30).unwrap()).unwrap();
            }
            let again = sign(&pack(&p).unwrap(), &id).unwrap();
            fs::remove_dir_all(p).unwrap();
            let r = check(&again, &[]).unwrap();
            assert_eq!(r.good(), good, "{name}: {:?}", r.lines);
            // It promises nothing: whether the program was changed is not known here.
            assert!(!good || r.verdict.starts_with("cannot say"), "{}", r.verdict);
        }
    }
    // A program without any signature is refused with or without the list.
    let bare = native(&cert("Magic Leap Root World", 1, root, "Magic Leap Root World", root), root, false, true);
    assert!(bad(&bare, &[]).contains("without a signature"));
}

#[test]
fn a_new_identity_works() {
    let (cert, key) = Identity::create("somebody").unwrap();
    let c = Cert::from_pem(cert.as_bytes()).unwrap();
    assert!(c.issued(&c));
    let dir = std::env::temp_dir().join(format!("ml1-new-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("c"), &cert).unwrap();
    std::fs::write(dir.join("k"), &key).unwrap();
    let id = Identity::load(&dir.join("c"), &dir.join("k")).unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(check(&sign(&script_app(), &id).unwrap(), &[]).unwrap().good());
    // For a look with openssl from outside.
    if let Some(p) = std::env::var_os("ML1_CERT_OUT") {
        std::fs::write(p, cert).unwrap();
    }
}

#[test]
fn peek_manifest_skips_large_payloads() {
    use std::cell::Cell;
    struct Counting<'a> {
        data: &'a Vec<u8>,
        read_bytes: Cell<usize>,
    }
    impl Source for Counting<'_> {
        fn size(&self) -> crate::Res<u64> {
            self.data.size()
        }
        fn read(&self, at: u64, buf: &mut [u8]) -> crate::Res<()> {
            self.read_bytes.set(self.read_bytes.get() + buf.len());
            self.data.read(at, buf)
        }
    }
    let big_asset = vec![0x55u8; 2 * 1024 * 1024];
    let raw = package(&[("manifest.xml", MANIFEST.as_bytes()), ("bin/index.js", INDEX), ("assets/big.bin", &big_asset)]);
    let signed = sign(&raw, &identity("peek")).unwrap();
    let counting = Counting { data: &signed, read_bytes: Cell::new(0) };
    let m = crate::check::peek_manifest(&counting).unwrap();
    assert_eq!(m.package, "com.local.test");
    assert_eq!(m.title, "Test");
    assert!(counting.read_bytes.get() < 256 * 1024, "peek_manifest must not read the whole archive (read {} bytes)", counting.read_bytes.get());
}

/// Whatever a download does to a package, the answer is a sentence and never a crash, and nothing
/// that its signature covers may change unnoticed.
#[test]
fn damaged_packages_never_crash_the_check() {
    use rand::{rngs::StdRng, Rng, SeedableRng};
    let [dev, root] = keys();
    let roots = [Cert::from_der(&cert("Root", 1, root, "Root", root)).unwrap()];
    let id = identity("damage");
    let seeds = [sign(&script_app(), &id).unwrap(), native(&cert("Dev", 2, dev, "Root", root), dev, false, false)];
    let mut r = StdRng::seed_from_u64(7);
    for n in 0..2000 {
        let seed = &seeds[(n % 20 == 0) as usize];
        let mut d = seed.clone();
        // The end holds the directory, the certificate and the signature.
        let from = if n % 3 == 0 { 0 } else { d.len().saturating_sub(3000) };
        for _ in 0..r.gen_range(1..5) {
            if d.is_empty() {
                break;
            }
            let i = r.gen_range(from.min(d.len() - 1)..d.len());
            match r.gen_range(0..5) {
                0 => d[i] ^= 1 << r.gen_range(0..8),
                1 => d[i..].iter_mut().take(8).for_each(|b| *b = 0xff),
                2 => d[i..].iter_mut().take(4).for_each(|b| *b = 0),
                3 => drop(d.drain(i..(i + 9).min(d.len()))),
                _ => d.truncate(i.max(1)),
            }
        }
        let signed = tail_start(seed);
        let _ = (peek_manifest(&d), sign(&d, &id));
        if let Ok(report) = check(&d, &roots) {
            assert!(!report.good() || d.get(..signed) == Some(&seed[..signed]), "damage number {n} went unnoticed");
        }
    }
}

fn tail_start(file: &[u8]) -> usize {
    let end = &file[file.len().saturating_sub(crate::tail::LONGEST)..];
    file.len() - crate::tail::read(end).unwrap().unwrap().length
}
