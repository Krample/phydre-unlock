//! What the imitation headset (`fake-chip`) and the tool that unlocks it (`phydre-sim-harness`) share.
pub mod synth;

/// The serial number of nobody. The harness works with no other headset.
pub const SERIAL: &str = "G0000M000000";

/// A setting from the environment. A wrong one ends the program instead of being ignored.
pub fn number(name: &str) -> Option<u64> {
    let text = std::env::var(name).ok()?;
    Some(text.parse().unwrap_or_else(|_| panic!("{name}={text} is not a number")))
}

/// Switched on with NAME=1, and off with NAME=0 or without it.
pub fn on(name: &str) -> bool {
    number(name).is_some_and(|n| n != 0)
}
