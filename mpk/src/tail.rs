//! The signature block at the end of a package or a program: the Linux kernel's
//! format for signed modules, and Magic Leap's TAILDATA in front of it.
use crate::{fail, Res};

pub const MAGIC: &[u8] = b"~Module signature appended~\n";
/// Longest tail we look at. The largest seen is under 3 KB.
pub const LONGEST: usize = 65536;

#[derive(Debug, PartialEq)]
pub enum Kind {
    /// PKCS#7, as Magic Leap's own tools write it.
    Pkcs7,
    /// A plain RSA signature after the signer's name and number, as the kit's signer writes it.
    Plain { name: Vec<u8>, number: Vec<u8> },
}

#[derive(Debug)]
pub struct Tail {
    pub kind: Kind,
    pub signature: Vec<u8>,
    /// Length of all that follows the signed content.
    pub length: usize,
}

/// `end`: the last bytes of the file, up to [`LONGEST`]. None: no signature.
pub fn read(end: &[u8]) -> Res<Option<Tail>> {
    if !end.ends_with(MAGIC) {
        return Ok(None);
    }
    let broken = || crate::Error("the signature block at the end is broken".into());
    let head = end.len().checked_sub(MAGIC.len() + 12).ok_or_else(broken)?;
    let h = &end[head..head + 12];
    let size = u32::from_be_bytes(h[8..].try_into().unwrap()) as usize;
    let (name, number) = (h[3] as usize, h[4] as usize);
    let start = head.checked_sub(size + name + number).ok_or_else(broken)?;
    let signature = end[head - size..head].to_vec();
    let kind = match h[..5] {
        [0, 0, 2, 0, 0] => Kind::Pkcs7,
        [1, 6, 2, _, _] => Kind::Plain { name: end[start..start + name].to_vec(), number: end[start + name..head - size].to_vec() },
        _ => return fail(format!("a signature block of an unknown kind ({:02x?})", &h[..5])),
    };
    Ok(Some(Tail { kind, signature, length: end.len() - start }))
}

/// The kit signer's block, proven on the headset with patches MXS-1 and MXS-2.
pub fn plain(name: &[u8], number: &[u8], signature: &[u8]) -> Res<Vec<u8>> {
    let short = |n: usize| u8::try_from(n).map_err(|_| crate::Error("the certificate's name is too long".into()));
    let head = [1, 6, 2, short(name.len())?, short(number.len())?, 0, 0, 0];
    Ok([name, number, signature, &head, &(signature.len() as u32).to_be_bytes(), MAGIC].concat())
}

/// The sandbox profile that a program asks for, from its TAILDATA block
/// (89 bytes, version 3, right before the signature).
pub fn profile(content_end: &[u8]) -> Option<String> {
    let block = content_end.get(content_end.len().checked_sub(89)?..)?;
    (block[80] == 3 && block.ends_with(b"TAILDATA") && block[4..8].is_ascii()).then(|| String::from_utf8_lossy(&block[4..8]).trim_end_matches('\0').to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_written_block_can_be_read() {
        let file = [&b"content"[..], &plain(b"me", &[1, 2, 3], &[9; 256]).unwrap()].concat();
        let t = read(&file).unwrap().unwrap();
        assert_eq!((t.kind, &t.signature[..], file.len() - t.length), (Kind::Plain { name: b"me".to_vec(), number: vec![1, 2, 3] }, &[9; 256][..], 7));
    }

    #[test]
    fn absent_and_broken_blocks() {
        assert!(read(b"nothing here").unwrap().is_none());
        assert!(read(MAGIC).is_err());
        let mut file = [&b"content"[..], &plain(b"me", b"1", &[9; 256]).unwrap()].concat();
        let n = file.len();
        file[n - MAGIC.len() - 4] = 1; // longer than the file
        assert!(read(&file).is_err());
    }
}
