//! Certificates and detached signatures (PKCS#7), RSA only, as Lumin uses them.
use crate::{der::*, fail, Error, Res};
use rsa::{pkcs1v15::Pkcs1v15Sign, traits::PublicKeyParts, BigUint, RsaPrivateKey, RsaPublicKey};
use sha2::{Digest, Sha256, Sha512};

const SHA256: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 1];
const SHA512: &[u8] = &[0x60, 0x86, 0x48, 1, 0x65, 3, 4, 2, 3];
const RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 1];
const SHA256_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 0x0b];
const SHA512_RSA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 1, 0x0d];
const DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 1];
const SIGNED_DATA: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 7, 2];
const MESSAGE_DIGEST: &[u8] = &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 1, 9, 4];

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hash {
    Sha256,
    Sha512,
}

impl Hash {
    fn from_oid(oid: &[u8]) -> Res<Hash> {
        match oid {
            SHA256 | SHA256_RSA => Ok(Hash::Sha256),
            SHA512 | SHA512_RSA => Ok(Hash::Sha512),
            _ => fail("a kind of signature this tool does not know"),
        }
    }

    pub fn of(self, data: &[u8]) -> Vec<u8> {
        match self {
            Hash::Sha256 => Sha256::digest(data).to_vec(),
            Hash::Sha512 => Sha512::digest(data).to_vec(),
        }
    }

    fn scheme(self) -> Pkcs1v15Sign {
        match self {
            Hash::Sha256 => Pkcs1v15Sign::new::<Sha256>(),
            Hash::Sha512 => Pkcs1v15Sign::new::<Sha512>(),
        }
    }
}

#[derive(Clone)]
pub struct Cert {
    pub raw: Vec<u8>,
    signed: Vec<u8>,
    pub serial: Vec<u8>,
    pub issuer: Vec<u8>,
    pub subject: Vec<u8>,
    /// Last valid day, YYYY-MM-DD.
    pub until: String,
    pub key: RsaPublicKey,
    hash: Hash,
    signature: Vec<u8>,
}

fn day(time: &Item) -> String {
    let t = String::from_utf8_lossy(time.body);
    // UTCTime has two digits for the year: 50 to 99 mean 19xx
    let t = if time.tag == 0x17 { format!("{}{t}", if &*t >= "50" { "19" } else { "20" }) } else { t.into_owned() };
    match (t.get(..4), t.get(4..6), t.get(6..8)) {
        (Some(y), Some(m), Some(d)) => format!("{y}-{m}-{d}"),
        _ => "?".into(),
    }
}

fn bits<'a>(item: &Item<'a>) -> Res<&'a [u8]> {
    match item.body {
        [0, rest @ ..] => Ok(rest),
        _ => fail("broken certificate"),
    }
}

/// An attribute of a name, for example the common name (3) or the organisation (10).
pub fn name_part(name: &[u8], which: u8) -> Option<String> {
    let mut sets = expect(&mut &name[..], SEQUENCE).ok()?.body;
    while let Ok(set) = take(&mut sets) {
        let mut pair = expect(&mut &set.body[..], SEQUENCE).ok()?.body;
        if expect(&mut pair, OID).ok()?.body == [0x55, 4, which] {
            return Some(String::from_utf8_lossy(take(&mut pair).ok()?.body).into_owned());
        }
    }
    None
}

impl Cert {
    pub fn from_der(raw: &[u8]) -> Res<Cert> {
        let mut parts = expect(&mut &raw[..], SEQUENCE)?.body;
        let tbs = expect(&mut parts, SEQUENCE)?;
        let hash = Hash::from_oid(expect(&mut expect(&mut parts, SEQUENCE)?.body, OID)?.body)?;
        let signature = bits(&expect(&mut parts, 3)?)?.to_vec();
        let mut t = tbs.body;
        optional(&mut t, 0xa0)?;
        let serial = expect(&mut t, INTEGER)?.body.to_vec();
        expect(&mut t, SEQUENCE)?;
        let issuer = expect(&mut t, SEQUENCE)?.raw.to_vec();
        let mut dates = expect(&mut t, SEQUENCE)?.body;
        take(&mut dates)?;
        let until = day(&take(&mut dates)?);
        let subject = expect(&mut t, SEQUENCE)?.raw.to_vec();
        let mut key = expect(&mut t, SEQUENCE)?.body;
        if expect(&mut expect(&mut key, SEQUENCE)?.body, OID)?.body != RSA {
            return fail("the certificate has no RSA key");
        }
        let mut numbers = expect(&mut bits(&expect(&mut key, 3)?)?, SEQUENCE)?.body;
        let n = BigUint::from_bytes_be(expect(&mut numbers, INTEGER)?.body);
        let e = BigUint::from_bytes_be(expect(&mut numbers, INTEGER)?.body);
        let key = RsaPublicKey::new(n, e).map_err(|e| Error(format!("RSA key: {e}")))?;
        Ok(Cert { raw: raw.to_vec(), signed: tbs.raw.to_vec(), serial, issuer, subject, until, key, hash, signature })
    }

    /// The first certificate in a PEM text.
    pub fn from_pem(text: &[u8]) -> Res<Cert> {
        let text = String::from_utf8_lossy(text);
        let body = text.split("-----BEGIN CERTIFICATE-----").nth(1).and_then(|t| t.split("-----END CERTIFICATE-----").next());
        Cert::from_der(&base64(body.ok_or(Error("no certificate in this file".into()))?)?)
    }

    pub fn issued(&self, child: &Cert) -> bool {
        child.issuer == self.subject && self.key.verify(child.hash.scheme(), &child.hash.of(&child.signed), &child.signature).is_ok()
    }

    pub fn serial_hex(&self) -> String {
        self.serial.iter().skip_while(|b| **b == 0).map(|b| format!("{b:02X}")).collect()
    }

    /// The organisation, else the common name.
    pub fn owner(&self) -> String {
        name_part(&self.subject, 10).or(name_part(&self.subject, 3)).unwrap_or("?".into())
    }
}

fn base64(text: &str) -> Res<Vec<u8>> {
    let (mut out, mut store, mut have) = (vec![], 0u32, 0);
    for c in text.bytes().filter(|c| !c.is_ascii_whitespace() && *c != b'=') {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return fail("broken PEM text"),
        };
        store = store << 6 | v as u32;
        have += 6;
        if have >= 8 {
            have -= 8;
            out.push((store >> have) as u8);
        }
    }
    Ok(out)
}

/// The certificates of the kernel's own list: DER, one after the other.
pub fn cert_list(mut data: &[u8]) -> Res<Vec<Cert>> {
    let mut all = vec![];
    while !data.is_empty() {
        all.push(Cert::from_der(take(&mut data)?.raw)?);
    }
    Ok(all)
}

/// A detached signature.
pub struct Signature {
    pub issuer: Vec<u8>,
    pub serial: Vec<u8>,
    pub hash: Hash,
    /// Signed attributes, if any: then they are what the key signed.
    attributes: Option<Vec<u8>>,
    value: Vec<u8>,
}

impl Signature {
    pub fn from_der(raw: &[u8]) -> Res<Signature> {
        let mut outer = expect(&mut &raw[..], SEQUENCE)?.body;
        if expect(&mut outer, OID)?.body != SIGNED_DATA {
            return fail("not a signature");
        }
        let mut d = expect(&mut expect(&mut outer, 0xa0)?.body, SEQUENCE)?.body;
        expect(&mut d, INTEGER)?;
        expect(&mut d, SET)?;
        expect(&mut d, SEQUENCE)?;
        optional(&mut d, 0xa0)?;
        optional(&mut d, 0xa1)?;
        let mut s = expect(&mut expect(&mut d, SET)?.body, SEQUENCE)?.body;
        expect(&mut s, INTEGER)?;
        let mut who = expect(&mut s, SEQUENCE)?.body;
        let issuer = expect(&mut who, SEQUENCE)?.raw.to_vec();
        let serial = expect(&mut who, INTEGER)?.body.to_vec();
        let hash = Hash::from_oid(expect(&mut expect(&mut s, SEQUENCE)?.body, OID)?.body)?;
        let attributes = optional(&mut s, 0xa0)?.map(|a| put(SET, &[a.body]));
        expect(&mut s, SEQUENCE)?;
        let value = expect(&mut s, OCTETS)?.body.to_vec();
        Ok(Signature { issuer, serial, hash, attributes, value })
    }

    pub fn names(&self, cert: &Cert) -> bool {
        self.issuer == cert.issuer && self.serial == cert.serial
    }

    /// `digest`: of the signed content, made with `self.hash`.
    pub fn fits(&self, digest: &[u8], cert: &Cert) -> bool {
        let signed = match &self.attributes {
            None => digest.to_vec(),
            Some(set) if stated_digest(set).as_deref() == Some(digest) => self.hash.of(set),
            Some(_) => return false,
        };
        cert.key.verify(self.hash.scheme(), &signed, &self.value).is_ok()
    }
}

/// The first certificate that a signature brings along.
pub fn embedded_cert(raw: &[u8]) -> Option<Cert> {
    let mut outer = expect(&mut &raw[..], SEQUENCE).ok()?.body;
    expect(&mut outer, OID).ok()?;
    let mut d = expect(&mut expect(&mut outer, 0xa0).ok()?.body, SEQUENCE).ok()?.body;
    (0..3).try_for_each(|_| take(&mut d).map(|_| ())).ok()?;
    let mut certs = optional(&mut d, 0xa0).ok()??.body;
    Cert::from_der(take(&mut certs).ok()?.raw).ok()
}

fn stated_digest(set: &[u8]) -> Option<Vec<u8>> {
    let mut list = expect(&mut &set[..], SET).ok()?.body;
    while let Ok(item) = take(&mut list) {
        let mut pair = item.body;
        if expect(&mut pair, OID).ok()?.body == MESSAGE_DIGEST {
            return Some(expect(&mut expect(&mut pair, SET).ok()?.body, OCTETS).ok()?.body.to_vec());
        }
    }
    None
}

/// The raw RSA signature (SHA-512) of `data`.
pub fn sign_raw(data: &[u8], key: &RsaPrivateKey) -> Res<Vec<u8>> {
    key.sign(Pkcs1v15Sign::new::<Sha512>(), &Sha512::digest(data)).map_err(|e| Error(format!("signing: {e}")))
}

/// Whether `value` is the raw RSA signature (SHA-512) with this digest.
pub fn raw_fits(digest: &[u8], value: &[u8], cert: &Cert) -> bool {
    cert.key.verify(Pkcs1v15Sign::new::<Sha512>(), digest, value).is_ok()
}

/// The detached signature of `data`, the same bytes as
/// `openssl cms -sign -binary -md sha512 -noattr -outform DER`.
pub fn sign_detached(data: &[u8], cert: &Cert, key: &RsaPrivateKey) -> Res<Vec<u8>> {
    let sha = put(SEQUENCE, &[&put(OID, &[SHA512])]);
    let rsa = put(SEQUENCE, &[&put(OID, &[RSA]), &[NULL, 0]]);
    let one = put(INTEGER, &[&[1]]);
    let who = put(SEQUENCE, &[&cert.issuer, &put(INTEGER, &[&cert.serial])]);
    let signer = put(SEQUENCE, &[&one, &who, &sha, &rsa, &put(OCTETS, &[&sign_raw(data, key)?])]);
    let content = put(SEQUENCE, &[&put(OID, &[DATA])]);
    let body = put(SEQUENCE, &[&one, &put(SET, &[&sha]), &content, &put(0xa0, &[&cert.raw]), &put(SET, &[&signer])]);
    Ok(put(SEQUENCE, &[&put(OID, &[SIGNED_DATA]), &put(0xa0, &[&body])]))
}

/// A certificate that signs itself, version 3, valid from 2026 to 2046.
pub fn self_signed(name: &str, key: &RsaPrivateKey) -> Res<Vec<u8>> {
    let how = put(SEQUENCE, &[&put(OID, &[SHA512_RSA]), &[NULL, 0]]);
    // The common name, as UTF-8.
    let who = put(SEQUENCE, &[&put(SET, &[&put(SEQUENCE, &[&put(OID, &[&[0x55, 4, 3]]), &put(0x0c, &[name.as_bytes()])])])]);
    let mut number: [u8; 16] = rand::random();
    number[0] = number[0] & 0x7f | 0x40; // positive, and never shortened
    let dates = put(SEQUENCE, &[&put(0x17, &[b"260101000000Z"]), &put(0x17, &[b"460101000000Z"])]);
    let part = |n: Vec<u8>| if n[0] & 0x80 != 0 { [&[0], &n[..]].concat() } else { n };
    let numbers = put(SEQUENCE, &[&put(INTEGER, &[&part(key.n().to_bytes_be())]), &put(INTEGER, &[&part(key.e().to_bytes_be())])]);
    let public = put(SEQUENCE, &[&put(SEQUENCE, &[&put(OID, &[RSA]), &[NULL, 0]]), &put(3, &[&[0], &numbers])]);
    let version = put(0xa0, &[&put(INTEGER, &[&[2]])]);
    // "May sign others", as openssl writes it.
    let ca = put(SEQUENCE, &[&put(OID, &[&[0x55, 0x1d, 0x13]]), &put(1, &[&[0xff]]), &put(OCTETS, &[&put(SEQUENCE, &[&put(1, &[&[0xff]])])])]);
    let more = put(0xa3, &[&put(SEQUENCE, &[&ca])]);
    let body = put(SEQUENCE, &[&version, &put(INTEGER, &[&number]), &how, &who, &dates, &who, &public, &more]);
    let signature = sign_raw(&body, key)?;
    Ok(put(SEQUENCE, &[&body, &how, &put(3, &[&[0], &signature])]))
}

pub fn pem_text(kind: &str, data: &[u8]) -> String {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = format!("-----BEGIN {kind}-----");
    for (i, c) in data.chunks(3).enumerate() {
        if i % 16 == 0 {
            out.push('\n');
        }
        let n = (0..3).fold(0u32, |n, i| n << 8 | *c.get(i).unwrap_or(&0) as u32);
        (0..4).for_each(|i| out.push(if i <= c.len() { ABC[(n >> (18 - 6 * i) & 63) as usize] as char } else { '=' }));
    }
    out + &format!("\n-----END {kind}-----\n")
}
