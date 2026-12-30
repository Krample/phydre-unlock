//! The job for the program on the headset's chip: which blocks to read, or what to change.
//! The form is described in chip/src/job.rs, which checks all of it again before it starts.
use sha2::{Digest, Sha256};

type Page = [u8; 4096];

/// The program is filled up to here, then the job follows.
const JOB_AT: usize = 0x8000;
/// A job for a program that runs already always has this size, zeros behind it.
const LETTER: usize = 0x7ff0;

/// One changed block. Numbers count from the start of the disk.
#[derive(Clone)]
pub struct Change {
    pub block: u32,
    pub before: Page,
    pub after: Page,
}

/// What the headset does after a job that was done completely. After trouble it always stops.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum End {
    /// It stays dark until somebody holds Power.
    #[default]
    Stop,
    /// Back into recovery mode, ready for the next job without a hand on the buttons.
    Recovery,
    /// A normal start.
    Lumin,
    /// It keeps the connection and waits for one more job, about an hour. Without one it goes back
    /// into recovery mode. After a second job this is the same as `Recovery`.
    Wait,
}

#[derive(Clone, Default)]
pub struct Job {
    pub reads: Vec<u32>,
    /// These must be on the headset exactly like this, otherwise nothing is changed.
    pub matches: Vec<(u32, Page)>,
    /// In the order of writing.
    pub changes: Vec<Change>,
    pub end: End,
}

pub fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut c, b| {
        c ^= *b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
        c
    })
}

fn sum(p: &Page) -> [u8; 32] {
    Sha256::digest(p).into()
}

impl Job {
    pub fn bytes(&self) -> Vec<u8> {
        let mut b = vec![];
        let n = |b: &mut Vec<u8>, v: usize| b.extend((v as u32).to_le_bytes());
        for v in [self.reads.len(), self.matches.len(), self.changes.len(), self.end as usize] {
            n(&mut b, v);
        }
        for r in &self.reads {
            n(&mut b, *r as usize);
        }
        for (block, page) in &self.matches {
            n(&mut b, *block as usize);
            b.extend(sum(page));
        }
        for c in &self.changes {
            let places: Vec<usize> = (0..4096).step_by(16).filter(|&a| c.before[a..a + 16] != c.after[a..a + 16]).collect();
            n(&mut b, c.block as usize);
            n(&mut b, places.len());
            b.extend(sum(&c.before));
            b.extend(sum(&c.after));
            for a in places {
                n(&mut b, a);
                b.extend((a..a + 16).map(|i| c.before[i] ^ c.after[i]));
            }
        }
        let mut all = b"ML1J".to_vec();
        for v in [1, b.len() as u32 + 16, crc32(&b)] {
            all.extend(v.to_le_bytes());
        }
        all.extend(b);
        all
    }

    /// What the program says at the end when all of this job was done.
    pub fn receipt(&self) -> String {
        format!("ML1 DONE {:08x}", crc32(&self.bytes()[16..]))
    }

    /// The complete file for one session.
    pub fn with(&self, program: &[u8]) -> Result<Vec<u8>, String> {
        let job = self.bytes();
        if program.is_empty() || program.len() > JOB_AT || job.len() > LETTER {
            return Err("the job does not fit behind the program".into());
        }
        let mut all = program.to_vec();
        all.resize(JOB_AT, 0);
        all.extend(job);
        Ok(all)
    }
}

/// What the program does after the job in this file, see `Job::with`.
pub fn waits(file: &[u8]) -> bool {
    file.get(JOB_AT + 28..JOB_AT + 32) == Some(&(End::Wait as u32).to_le_bytes()[..])
}

/// Only the job of a file, for the program that waits for it.
pub fn letter(file: &[u8]) -> Vec<u8> {
    let mut l = file[JOB_AT..].to_vec();
    l.resize(LETTER, 0);
    l
}
