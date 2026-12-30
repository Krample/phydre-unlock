//! adb's shell framing, used by the services whose name ends in v2:
//! kind (1 output, 2 messages, 3 exit code), length, content.
use super::{refuse, Res};

const LIMIT: usize = 1 << 20;
pub const OUTPUT: u8 = 1;

#[derive(Default)]
pub struct Shell {
    buf: Vec<u8>,
    /// Decided by the first five bytes. Some answers come without framing.
    raw: Option<bool>,
    pub exit: Option<u8>,
}

impl Shell {
    fn head(&self) -> (u8, usize) {
        (self.buf[0], u32::from_le_bytes(self.buf[1..5].try_into().unwrap()) as usize)
    }

    /// Takes the next piece; hands every complete part to `sink` as (kind, content).
    pub fn feed(&mut self, data: &[u8], sink: &mut dyn FnMut(u8, &[u8]) -> Res<()>) -> Res<()> {
        self.buf.extend(data);
        if self.raw.is_none() {
            if self.buf.len() < 5 {
                return Ok(());
            }
            let (kind, size) = self.head();
            self.raw = Some(!((1..=3).contains(&kind) && size <= LIMIT));
        }
        if self.raw == Some(true) {
            return sink(OUTPUT, &std::mem::take(&mut self.buf));
        }
        while self.buf.len() >= 5 {
            let (kind, size) = self.head();
            if !(1..=3).contains(&kind) || size > LIMIT {
                return refuse("bad frame in the answer");
            }
            if self.buf.len() < 5 + size {
                break;
            }
            let part: Vec<u8> = self.buf.drain(..5 + size).skip(5).collect();
            if kind == 3 {
                self.exit = Some(part.first().copied().unwrap_or(0));
            } else {
                sink(kind, &part)?;
            }
        }
        Ok(())
    }

    /// Call when the stream has closed. Passes on a short unframed answer.
    pub fn finish(&mut self, sink: &mut dyn FnMut(u8, &[u8]) -> Res<()>) -> Res<()> {
        if self.buf.is_empty() {
            return Ok(());
        }
        if self.raw == Some(false) {
            return refuse("the answer was cut off");
        }
        sink(OUTPUT, &std::mem::take(&mut self.buf))
    }
}

#[cfg(test)]
pub(crate) fn frame(kind: u8, text: &[u8]) -> Vec<u8> {
    [&[kind][..], &(text.len() as u32).to_le_bytes(), text].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(parts: &[&[u8]]) -> Res<(Vec<u8>, Vec<u8>, Option<u8>)> {
        let (mut s, mut out, mut err) = (Shell::default(), vec![], vec![]);
        let mut sink = |kind: u8, x: &[u8]| {
            if kind == OUTPUT { out.extend(x) } else { err.extend(x) }
            Ok(())
        };
        for p in parts {
            s.feed(p, &mut sink)?;
        }
        s.finish(&mut sink)?;
        Ok((out, err, s.exit))
    }

    #[test]
    fn frames_split_anywhere() {
        let all = [frame(1, b"Package  Name\n"), frame(2, b"warn\n"), frame(1, b""), frame(3, &[4])].concat();
        for step in 1..=all.len() {
            let parts: Vec<_> = all.chunks(step).collect();
            assert_eq!(run(&parts).unwrap(), (b"Package  Name\n".to_vec(), b"warn\n".to_vec(), Some(4)));
        }
    }

    #[test]
    fn unframed_answers_pass() {
        for text in [&b"Success\n"[..], b"ok", b""] {
            assert_eq!(run(&[text]).unwrap(), (text.to_vec(), vec![], None));
        }
    }

    #[test]
    fn broken_answers_are_errors() {
        assert!(run(&[&frame(1, b"abcdef")[..8]]).is_err());
        assert!(run(&[&frame(1, b"ab"), b"\x09\0\0\0\0"]).is_err());
    }
}
