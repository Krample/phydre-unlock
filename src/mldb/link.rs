//! Packets, sign-on, and one stream at a time.
use super::{refuse, Error, Res, Transport};
use rsa::{pkcs1::DecodeRsaPrivateKey, pkcs8::DecodePrivateKey, traits::PublicKeyParts, Pkcs1v15Sign, RsaPrivateKey};
use std::{collections::VecDeque, io, path::Path};

pub const MAX: usize = 4096;
const HEADER: usize = 24;
/// ASN.1 for "this is a SHA-1 hash"; the headset sends the 20 hash bytes itself.
pub const SHA1_PREFIX: [u8; 15] = [0x30, 0x21, 0x30, 9, 6, 5, 0x2b, 0x0e, 3, 2, 0x1a, 5, 0, 4, 0x14];

pub type Command = [u8; 4];

#[derive(Debug, PartialEq)]
pub struct Packet {
    pub cmd: Command,
    pub a: u32,
    pub b: u32,
    pub data: Vec<u8>,
}

/// The already authorized key of this computer. Its content is never printed.
pub fn host_key(path: &Path) -> Res<RsaPrivateKey> {
    let Ok(pem) = std::fs::read_to_string(path) else {
        return refuse(format!("no readable host key at {}", path.display()));
    };
    let key = RsaPrivateKey::from_pkcs8_pem(&pem).or_else(|_| RsaPrivateKey::from_pkcs1_pem(&pem));
    match key {
        Ok(k) if k.size() == 256 => Ok(k),
        Ok(_) => refuse("the host key must be RSA-2048"),
        Err(_) => refuse("cannot load the host key; expected an RSA key as PEM without a password"),
    }
}

/// Something that no headset says on purpose. When it leaves the cable, Windows can end a waiting
/// read with bytes that make no sense, or with a packet out of turn, instead of an error (seen after
/// a pairing and a restart on a real one, 2026-12-28). So this is the cable, not a no of the headset.
fn broken<T>(what: &str) -> Res<T> {
    Err(io::Error::new(io::ErrorKind::InvalidData, format!("the connection broke off ({what})")).into())
}

/// The bridge checks a plain sum of the bytes. adb's CRC32 makes it drop the
/// packet without an answer.
fn sum(data: &[u8]) -> u32 {
    data.iter().map(|b| *b as u32).sum()
}

pub struct Link<T> {
    io: T,
    limit: usize,
    local: u32,
    remote: u32,
    /// The current stream still waits for a CLSE from one of us.
    open: bool,
    /// Pieces of the answer that came while we were still sending.
    early: VecDeque<Vec<u8>>,
    /// How long a person has to agree, in milliseconds.
    pub patience: u64,
}

impl<T: Transport> Link<T> {
    pub fn new(io: T) -> Self {
        Link { io, limit: MAX, local: 0, remote: 0, open: false, early: VecDeque::new(), patience: 90_000 }
    }

    /// Largest payload both sides accept.
    pub fn limit(&self) -> usize {
        self.limit
    }

    pub fn send(&mut self, cmd: &Command, a: u32, b: u32, data: &[u8]) -> Res<()> {
        if data.len() > self.limit {
            return refuse("payload too large");
        }
        let c = u32::from_le_bytes(*cmd);
        let header: Vec<u8> = [c, a, b, data.len() as u32, sum(data), !c].iter().flat_map(|w| w.to_le_bytes()).collect();
        // Header and payload must be separate transfers.
        for part in [&header[..], data] {
            if !part.is_empty() && self.io.write(part, 10_000)? != part.len() {
                return Err(io::Error::other("short write").into());
            }
        }
        Ok(())
    }

    pub fn receive(&mut self, ms: u64) -> Res<Packet> {
        let h = self.io.read(HEADER, ms)?;
        if h.len() != HEADER {
            return Err(io::Error::other("incomplete header").into());
        }
        let w = |i: usize| u32::from_le_bytes(h[i * 4..i * 4 + 4].try_into().unwrap());
        let size = w(3) as usize;
        if w(5) != !w(0) || size > MAX {
            return broken("invalid packet header");
        }
        let mut data = Vec::with_capacity(size);
        while data.len() < size {
            // A timeout inside a packet is a broken connection, not "nothing to read".
            let part = self.io.read(size - data.len(), 10_000).map_err(|e| io::Error::other(format!("packet cut off: {e}")))?;
            if part.is_empty() {
                return Err(io::Error::other("packet cut off").into());
            }
            data.extend(part);
        }
        if sum(&data) != w(4) {
            return broken("bad packet checksum");
        }
        Ok(Packet { cmd: h[..4].try_into().unwrap(), a: w(1), b: w(2), data })
    }

    /// Throws away what an earlier session left unread. The headset keeps such
    /// packets, and then every sign-on would answer an old question
    /// (seen on the unit, 2026-12-19).
    fn drain(&mut self) {
        for _ in 0..64 {
            match self.io.read(MAX + HEADER, 300) {
                Ok(d) if !d.is_empty() => {}
                _ => return,
            }
        }
    }

    /// Signs on. With `ask`, an unknown key is offered to the headset for its trust.
    pub fn connect(&mut self, key: &RsaPrivateKey, ask: bool) -> Res<()> {
        self.drain();
        self.send(b"CNXN", 0x0100_0000, MAX as u32, b"")?;
        let mut p = self.receive(15_000)?;
        // A late packet of the previous session can still come first.
        for _ in 0..8 {
            if !matches!(&p.cmd, b"CLSE" | b"OKAY" | b"WRTE") {
                break;
            }
            p = self.receive(15_000)?;
        }
        if &p.cmd == b"AUTH" && p.a == 1 && p.data.len() == 20 {
            let how = Pkcs1v15Sign { hash_len: Some(20), prefix: SHA1_PREFIX.into() };
            let signature = key.sign(how, &p.data).map_err(|e| Error::Refused(format!("cannot sign: {e}")))?;
            self.send(b"AUTH", 2, 0, &signature)?;
            p = self.receive(15_000)?;
            if ask && &p.cmd == b"AUTH" {
                self.send(b"AUTH", 3, 0, &super::public_text(key))?;
                p = match self.receive(self.patience) {
                    Err(Error::Io(e)) if e.kind() == io::ErrorKind::TimedOut => return refuse(super::NO_TRUST),
                    // It can also ask for a signature again within seconds, without a question to
                    // anybody (a user's new headset, 2026-12-31). This was the pairing already.
                    Ok(p) if &p.cmd == b"AUTH" => return refuse(super::NO_TRUST),
                    other => other?,
                };
            }
        }
        if &p.cmd != b"CNXN" {
            return refuse(super::NOT_OURS);
        }
        if p.b < 256 {
            return refuse("the headset asks for impossibly small packets");
        }
        self.limit = MAX.min(p.b as usize);
        Ok(())
    }

    /// Next packet, without late ones of streams that are over. Stream numbers only
    /// grow, so a packet with a smaller number cannot be for the current stream.
    fn current(&mut self, ms: u64) -> Res<Packet> {
        for _ in 0..64 {
            let p = self.receive(ms)?;
            let old = matches!(&p.cmd, b"CLSE" | b"OKAY" | b"WRTE") && p.b != 0 && p.b < self.local;
            if !old {
                return Ok(p);
            }
        }
        refuse("the headset only answers an earlier question")
    }

    pub fn open(&mut self, service: &str) -> Res<()> {
        self.local += 1;
        self.open = false;
        self.early.clear();
        let name = service.split(':').next().unwrap_or("").to_string();
        self.send(b"OPEN", self.local, 0, &[service.as_bytes(), b"\0"].concat())?;
        let p = self.current(15_000)?;
        if &p.cmd != b"OKAY" || p.b != self.local || p.a == 0 {
            return refuse(format!("the headset refused the service {name}"));
        }
        self.remote = p.a;
        self.open = true;
        Ok(())
    }

    /// Next piece of the current stream; `None` when the headset closed it.
    pub fn next(&mut self, ms: u64) -> Res<Option<Vec<u8>>> {
        if let Some(part) = self.early.pop_front() {
            return Ok(Some(part));
        }
        if !self.open {
            return Ok(None);
        }
        let p = self.current(ms)?;
        if (p.b, p.a) != (self.local, self.remote) {
            return broken("a packet for another stream");
        }
        match &p.cmd {
            b"WRTE" => {
                self.send(b"OKAY", self.local, self.remote, b"")?;
                Ok(Some(p.data))
            }
            b"CLSE" => {
                self.open = false;
                Ok(None)
            }
            _ => broken("unexpected packet"),
        }
    }

    /// Sends one piece and waits until the headset has taken it. An answer that comes before
    /// that is kept for [`Link::next`]: a refused upload is reported in the middle of it.
    pub fn write(&mut self, data: &[u8]) -> Res<()> {
        self.send(b"WRTE", self.local, self.remote, data)?;
        loop {
            let p = self.current(60_000)?;
            if (p.b, p.a) != (self.local, self.remote) {
                return refuse("the headset did not acknowledge the upload");
            }
            match &p.cmd {
                b"OKAY" => return Ok(()),
                b"WRTE" if self.early.len() < 16 => {
                    self.send(b"OKAY", self.local, self.remote, b"")?;
                    self.early.push_back(p.data);
                }
                b"CLSE" => {
                    self.open = false;
                    return refuse("the headset ended the upload");
                }
                _ => return refuse("the headset did not acknowledge the upload"),
            }
        }
    }

    /// Hangs up, when the rest of the answer is not wanted.
    pub fn close(&mut self) -> Res<()> {
        if self.open {
            self.open = false;
            self.send(b"CLSE", self.local, self.remote, b"")?;
        }
        Ok(())
    }

    /// The headset has said something, or hung up, before we were done.
    pub fn interrupted(&self) -> bool {
        !self.early.is_empty() || !self.open
    }
}
