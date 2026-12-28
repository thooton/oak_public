//! Dates and times as Oak shows them (`oak_sdk::time`, which plugins use
//! too); the tests are here.

pub use oak_sdk::time::*;

pub fn every(min: u64) -> String {
    match min {
        1 => "minute".into(),
        m if m % 60 == 0 && m >= 120 => format!("{} hours", m / 60),
        60 => "hour".into(),
        m => format!("{m} minutes"),
    }
}
