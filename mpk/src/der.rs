//! As much DER as certificates and detached signatures need.
use crate::{fail, Res};

pub const INTEGER: u8 = 2;
pub const OCTETS: u8 = 4;
pub const NULL: u8 = 5;
pub const OID: u8 = 6;
pub const SEQUENCE: u8 = 0x30;
pub const SET: u8 = 0x31;

#[derive(Clone, Copy)]
pub struct Item<'a> {
    pub tag: u8,
    pub body: &'a [u8],
    /// Tag, length and body.
    pub raw: &'a [u8],
}

/// Takes the next item off the front of `data`.
pub fn take<'a>(data: &mut &'a [u8]) -> Res<Item<'a>> {
    let d = *data;
    let short = || crate::Error("broken DER".into());
    let (&tag, &first) = (d.first().ok_or_else(short)?, d.get(1).ok_or_else(short)?);
    let (length, head) = match first {
        0..=0x7f => (first as usize, 2),
        0x81..=0x84 => {
            let n = (first & 0x7f) as usize;
            let bytes = d.get(2..2 + n).ok_or_else(short)?;
            (bytes.iter().fold(0, |a, b| a << 8 | *b as usize), 2 + n)
        }
        _ => return fail("broken DER"),
    };
    let raw = d.get(..head + length).ok_or_else(short)?;
    *data = &d[raw.len()..];
    Ok(Item { tag, body: &raw[head..], raw })
}

pub fn expect<'a>(data: &mut &'a [u8], tag: u8) -> Res<Item<'a>> {
    let item = take(data)?;
    if item.tag == tag { Ok(item) } else { fail(format!("DER: wanted {tag:#x}, found {:#x}", item.tag)) }
}

/// The next item if it has this tag.
pub fn optional<'a>(data: &mut &'a [u8], tag: u8) -> Res<Option<Item<'a>>> {
    if data.first() == Some(&tag) { take(data).map(Some) } else { Ok(None) }
}

pub fn put(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let length: usize = parts.iter().map(|p| p.len()).sum();
    let mut out = vec![tag];
    if length < 0x80 {
        out.push(length as u8);
    } else {
        let bytes = length.to_be_bytes();
        let skip = bytes.iter().take_while(|b| **b == 0).count();
        out.push(0x80 | (bytes.len() - skip) as u8);
        out.extend(&bytes[skip..]);
    }
    parts.iter().for_each(|p| out.extend(*p));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_can_be_read() {
        for n in [0, 1, 127, 128, 255, 256, 65535, 65536] {
            let body = vec![7; n];
            let all = [put(OCTETS, &[&body]), vec![1, 2]].concat();
            let mut rest = &all[..];
            let item = expect(&mut rest, OCTETS).unwrap();
            assert_eq!((item.body, rest, item.raw.len() + 2), (&body[..], &[1, 2][..], all.len()));
        }
    }

    #[test]
    fn broken_input_is_an_error() {
        for bad in [&b""[..], b"\x30", b"\x30\x05abc", b"\x30\x80", b"\x30\x85\0\0\0\0\0", b"\x30\x84\xff\xff\xff\xff", b"\x30\x82\x01"] {
            assert!(take(&mut &bad[..]).is_err());
        }
    }
}
