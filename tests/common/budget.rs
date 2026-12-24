//! How long a test with seeds runs, and numbers for it from the environment.

use std::env;
use std::time::{Duration, Instant};

/// Seeds from `first` on, until the time is up, but at least `least` of them, so that a slow
/// machine tests something too.
pub fn seeds(first: u64, time: Duration, least: u64) -> impl Iterator<Item = u64> {
    let start = Instant::now();
    (0..u64::MAX)
        .take_while(move |&done| done < least || start.elapsed() < time)
        .map(move |done| first.wrapping_add(done))
}

/// The number in an environment variable, or the usual one if it is not set.
pub fn number_from(name: &str, usual: u64) -> u64 {
    match env::var(name) {
        Ok(text) => text
            .parse()
            .unwrap_or_else(|_| panic!("{name} is not a whole number: {text}")),
        Err(_) => usual,
    }
}
