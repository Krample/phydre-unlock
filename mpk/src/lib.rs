//! Magic Leap One packages (.mpk): what is inside, who signed it, and whether a
//! headset with the kit's patches will take it. Reads and writes files on this
//! computer only; nothing from a package is ever run.
pub mod check;
pub mod der;
pub mod manifest;
pub mod roots;
pub mod sign;
pub mod tail;
pub mod x509;
pub mod zip;

use std::fmt;

#[derive(Debug)]
pub struct Error(pub String);

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<std::io::Error> for Error {
    fn from(e: std::io::Error) -> Self {
        Error(e.to_string())
    }
}

pub type Res<T> = Result<T, Error>;

pub fn fail<T>(text: impl Into<String>) -> Res<T> {
    Err(Error(text.into()))
}

#[cfg(test)]
mod tests;
