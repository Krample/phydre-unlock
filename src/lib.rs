//! Unlocks a Magic Leap One without Magic Leap's servers. See docs/HOW-IT-WORKS.md.
pub mod about;
pub mod backup;
pub mod capture;
pub mod cli;
pub mod collect;
pub mod driver;
pub mod engine;
pub mod files;
pub mod job;
pub mod lumin;
pub mod mldb;
pub mod plan;
pub mod release;
pub mod table;
pub mod turn;
#[cfg(test)]
mod tests;
pub mod usb;
pub mod way_in;
pub mod words;
pub mod worker;
#[cfg(feature = "window")]
pub mod window;

pub const BS: usize = 4096;
pub type Page = [u8; BS];
pub type Res<T> = Result<T, String>;

pub fn sha_raw(d: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    sha2::Sha256::digest(d).into()
}
pub fn sha(d: &[u8]) -> String {
    hex::to(&sha_raw(d))
}

pub mod hex {
    pub fn to(d: &[u8]) -> String {
        d.iter().map(|b| format!("{b:02x}")).collect()
    }
    pub fn from(s: &str) -> Option<Vec<u8>> {
        if s.len() % 2 != 0 || !s.is_ascii() {
            return None;
        }
        (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).ok()).collect()
    }
}
