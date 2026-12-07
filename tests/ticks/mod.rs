//! Tells whether a program of a test still runs, from a file that the
//! program appends a line to every few hundredths of a second for as long
//! as it lives.

use std::fs;
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant};

/// How many lines the file gains in 300 ms, once it holds one.
///
/// Panics when it still holds none after five seconds: the program never
/// wrote.
fn gained(file: &Path) -> usize {
    let lines = || fs::read_to_string(file).map_or(0, |ticks| ticks.lines().count());
    let asked = Instant::now();
    while lines() == 0 {
        assert!(asked.elapsed() < Duration::from_secs(5), "no tick");
        thread::sleep(Duration::from_millis(10));
    }
    let before = lines();
    thread::sleep(Duration::from_millis(300));
    lines() - before
}

/// Whether the program that appends to the file still runs.
///
/// A program that has just been ended may gain one more line, when one of
/// its commands was running, so one line is no sign of life.
pub fn go_on(file: &Path) -> bool {
    gained(file) > 1
}
