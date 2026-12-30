//! Takes the kernel's certificate list out of a boot image (`kernel.img`): an
//! Android boot image with a gzip ramdisk, which is a cpio archive.
use crate::{fail, x509::cert_list, Error, Res};

pub const NAME: &str = "system_certificate_list";
const LIMIT: usize = 256 << 20;

fn unpack(gz: &[u8]) -> Res<Vec<u8>> {
    if !gz.starts_with(&[0x1f, 0x8b, 8]) || gz.len() < 18 {
        return fail("the ramdisk is not packed with gzip");
    }
    let (flags, mut at) = (gz[3], 10);
    if flags & 4 != 0 {
        at += 2 + u16::from_le_bytes([gz[10], gz[11]]) as usize;
    }
    for bit in [8, 16] {
        if flags & bit != 0 {
            at += gz.get(at..).and_then(|d| d.iter().position(|b| *b == 0)).ok_or(Error("the ramdisk is broken".into()))? + 1;
        }
    }
    let data = gz.get(at + (flags & 2) as usize..).unwrap_or_default();
    miniz_oxide::inflate::decompress_to_vec_with_limit(data, LIMIT).map_err(|_| Error("the ramdisk is broken".into()))
}

/// One file of a cpio archive ("newc" format).
fn cpio<'a>(data: &'a [u8], name: &str) -> Option<&'a [u8]> {
    let mut at = 0;
    loop {
        let head = data.get(at..at + 110).filter(|h| h.starts_with(b"070701"))?;
        let number = |i: usize| std::str::from_utf8(&head[6 + 8 * i..14 + 8 * i]).ok().and_then(|t| usize::from_str_radix(t, 16).ok());
        let (size, length) = (number(6)?, number(11)?);
        let start = (at + 110 + length).next_multiple_of(4);
        let this = data.get(at + 110..(at + 110 + length).checked_sub(1)?)?;
        if this == name.as_bytes() || this.strip_prefix(b"/").or(this.strip_prefix(b"./")) == Some(name.as_bytes()) {
            return data.get(start..start.checked_add(size)?);
        }
        if this == b"TRAILER!!!" {
            return None;
        }
        at = start.checked_add(size)?.checked_next_multiple_of(4)?;
    }
}

/// One file out of the ramdisk of a boot image.
pub fn ramdisk_file(image: &[u8], name: &str) -> Res<Vec<u8>> {
    if !image.starts_with(b"ANDROID!") || image.len() < 64 {
        return fail("not a boot image (kernel.img)");
    }
    let word = |i: usize| u32::from_le_bytes(image[i..i + 4].try_into().unwrap()) as usize;
    let (kernel, ramdisk, page) = (word(8), word(16), word(36));
    if !page.is_power_of_two() || page > 1 << 20 {
        return fail("the boot image is broken");
    }
    let at = page + kernel.next_multiple_of(page);
    let files = unpack(image.get(at..at + ramdisk).ok_or(Error("the boot image is cut off".into()))?)?;
    cpio(&files, name).map(<[u8]>::to_vec).ok_or(Error(format!("no {name} in this boot image")))
}

pub fn from_boot_image(image: &[u8]) -> Res<Vec<u8>> {
    let list = ramdisk_file(image, NAME)?;
    if cert_list(&list)?.is_empty() { fail("the certificate list is empty") } else { Ok(list) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut c = vec![];
        for (name, body) in files.iter().chain([&("TRAILER!!!", &b""[..])]) {
            let n = |i| match i { 6 => body.len(), 11 => name.len() + 1, _ => 0 };
            c.extend(b"070701");
            (0..13).for_each(|i| c.extend(format!("{:08x}", n(i)).into_bytes()));
            c.extend([name.as_bytes(), b"\0"].concat());
            c.resize(c.len().next_multiple_of(4), 0);
            c.extend(*body);
            c.resize(c.len().next_multiple_of(4), 0);
        }
        let gz = [&[0x1f, 0x8b, 8, 8, 0, 0, 0, 0, 0, 3][..], b"name\0", &miniz_oxide::deflate::compress_to_vec(&c, 6), &[0; 8]].concat();
        let mut head = [&b"ANDROID!"[..], &5000u32.to_le_bytes(), &[0; 4], &(gz.len() as u32).to_le_bytes(), &[0; 16], &2048u32.to_le_bytes()].concat();
        head.resize(2048 + 6144, 0);
        [head, gz].concat()
    }

    #[test]
    fn finds_the_file_in_the_ramdisk() {
        let files = image(&[("init", b"12345"), (NAME, b"")]);
        assert_eq!(from_boot_image(&files).unwrap_err().0, "the certificate list is empty");
        assert!(from_boot_image(&image(&[("init", b"1")])).unwrap_err().0.starts_with("no system_cert"));
        assert!(from_boot_image(&files[..8300]).is_err() && from_boot_image(b"ANDROID!").is_err());
    }
}
