//! Signing and packing. Programs themselves are never signed here: the kernel
//! wants a certificate from Magic Leap for those. A native app from the store can
//! be packed again, because its programs carry Magic Leap's own signature.
use crate::{check::{self, LIST, LIST_START}, fail, manifest, tail, x509::*, zip::{self, Archive, Source}, Error, Res};
use rsa::{pkcs1::DecodeRsaPrivateKey, pkcs8::{DecodePrivateKey, EncodePrivateKey, LineEnding}, RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha512};
use std::{fs, path::Path};

pub struct Identity {
    cert: Cert,
    key: RsaPrivateKey,
}

impl Identity {
    /// Our own certificate, or else the one the devkit made.
    pub fn usual() -> Res<Identity> {
        let home = Path::new(&std::env::var_os("HOME").unwrap_or_default()).to_path_buf();
        let (own, kit) = (home.join(".ml1-dev"), home.join(".ml1dev/signing.pem"));
        if own.join("key.pem").exists() {
            Identity::load(&own.join("cert.pem"), &own.join("key.pem"))
        } else if kit.exists() {
            Identity::load(&kit, &kit)
        } else {
            fail("no certificate to sign with; give --cert and --key")
        }
    }

    /// A new key with its own certificate for twenty years, both as PEM.
    pub fn create(name: &str) -> Res<(String, String)> {
        let key = RsaPrivateKey::new(&mut rand::thread_rng(), 2048).map_err(|e| Error(format!("RSA key: {e}")))?;
        let pem = key.to_pkcs8_pem(LineEnding::LF).map_err(|e| Error(format!("RSA key: {e}")))?;
        let cert = pem_text("CERTIFICATE", &self_signed(name, &key)?);
        Ok((cert, pem.to_string()))
    }

    /// PEM files; both may be the same file.
    pub fn load(cert: &Path, key: &Path) -> Res<Identity> {
        let read = |p: &Path| fs::read_to_string(p).map_err(|e| Error(format!("{}: {e}", p.display())));
        let cert = Cert::from_pem(read(cert)?.as_bytes())?;
        let text = read(key)?;
        let part = |name: &str| {
            let (a, b) = (format!("-----BEGIN {name}-----"), format!("-----END {name}-----"));
            text.find(&a).and_then(|i| text[i..].find(&b).map(|n| text[i..i + n + b.len()].to_string() + "\n"))
        };
        let key = match (part("PRIVATE KEY"), part("RSA PRIVATE KEY")) {
            (Some(p), _) => RsaPrivateKey::from_pkcs8_pem(&p).ok(),
            (_, Some(p)) => RsaPrivateKey::from_pkcs1_pem(&p).ok(),
            _ => None,
        };
        let Some(key) = key else { return fail("no usable RSA key without a password in the key file") };
        if RsaPublicKey::from(&key) != cert.key {
            return fail("the key does not belong to the certificate");
        }
        Ok(Identity { cert, key })
    }
}

/// The list of all scripts with its signature. Only .js files: the runtime refuses anything else.
fn list(z: &Archive, id: &Identity) -> Res<Vec<u8>> {
    let mut names: Vec<_> = z.entries.iter().filter(|e| e.name.ends_with(".js")).collect();
    names.sort_by(|a, b| a.name.cmp(&b.name));
    let mut out = LIST_START.to_vec();
    for e in names {
        if !check::list_path_ok(&e.name) {
            return fail(format!("the runtime would refuse this script's name: {}", e.name));
        }
        let sum = Sha512::digest(z.read(e, 256 << 20)?);
        out.extend(sum.iter().flat_map(|b| format!("{b:02x}").into_bytes()));
        out.extend(format!("  {}\n", e.name).into_bytes());
    }
    out.extend(b"#\0");
    let signature = sign_detached(&out, &id.cert, &id.key)?;
    out.extend(signature);
    Ok(out)
}

/// A signed copy. An old list and an old signature are left out.
pub fn sign(source: &dyn Source, id: &Identity) -> Res<Vec<u8>> {
    let size = source.size()?;
    let n = size.min(tail::LONGEST as u64);
    let content = size - tail::read(&source.part(size - n, n as usize)?)?.map_or(0, |t| t.length as u64);
    let z = Archive::open(source, content)?;
    let manifest = z.find("manifest.xml").ok_or(Error("no manifest.xml: not a Magic Leap package".into()))?;
    let m = manifest::parse(&z.read(manifest, 1 << 20)?)?;
    let between = source.part(z.end, (content - z.end) as usize)?;
    let script = m.components.iter().all(|c| c.1.ends_with(".js"));
    if !script && between.starts_with(b"-----BEGIN CERTIFICATE-----") {
        return fail("this is a native app. Signing it again would remove the developer's certificate, which the headset needs. Install the original");
    }
    let (mut data, mut records) = z.without(LIST)?;
    if script {
        zip::append(&mut data, &mut records, LIST, &list(&z, id)?, manifest.time, 0o600, true);
    }
    let mut out = zip::finish(data, &records)?;
    let name = name_part(&id.cert.issuer, 3).unwrap_or_default();
    let number: Vec<u8> = id.cert.serial.iter().copied().skip_while(|b| *b == 0).collect();
    let block = tail::plain(name.as_bytes(), &number, &sign_raw(&out, &id.key)?)?;
    out.extend(block);
    Ok(out)
}

fn collect(folder: &Path, inside: &str, out: &mut Vec<String>) -> Res<()> {
    for item in fs::read_dir(folder.join(inside))? {
        let item = item?;
        let name = item.file_name().into_string().map_err(|_| Error("a file name is not UTF-8".into()))?;
        let path = if inside.is_empty() { name.clone() } else { format!("{inside}/{name}") };
        let kind = item.file_type()?;
        if name.starts_with('.') {
            eprintln!("left out: {path}");
        } else if kind.is_dir() {
            collect(folder, &path, out)?;
        } else if kind.is_file() {
            out.push(path);
        } else {
            return fail(format!("{path} is neither a file nor a folder"));
        }
    }
    Ok(())
}

/// An unsigned package from a folder with manifest.xml. The same folder always gives the same bytes.
pub fn pack(folder: &Path) -> Res<Vec<u8>> {
    let mut names = vec![];
    collect(folder, "", &mut names)?;
    let read = |n: String| Ok((n.clone(), fs::read(folder.join(&n)).map_err(|e| Error(format!("{n}: {e}")))?));
    pack_files(names.into_iter().map(read).collect::<Res<_>>()?)
}

/// The same from names and contents.
pub fn pack_files(mut files: Vec<(String, Vec<u8>)>) -> Res<Vec<u8>> {
    files.retain(|f| f.0 != LIST);
    files.sort_by_key(|f| (f.0 != "manifest.xml", f.0.clone()));
    let m = match files.first() {
        Some((n, text)) if n == "manifest.xml" => manifest::parse(text)?,
        _ => return fail("manifest.xml is missing"),
    };
    let (mut data, mut records) = (vec![], vec![]);
    for (name, content) in files {
        let first = m.components.iter().any(|c| c.1 == name);
        // 2026-01-01, 00:00
        let time = [0, 0, 0x21, 0x5c];
        zip::append(&mut data, &mut records, &name, &content, time, 0o100000 | if first { 0o755 } else { 0o644 }, false);
        if data.len() > 1 << 30 {
            return fail("the folder is too large");
        }
    }
    zip::finish(data, &records)
}
