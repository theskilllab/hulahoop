//! Fails on a Rust source file past 500 lines of code and on a test module
//! written inline in a source file. `just lint` runs it.

mod judge;
mod known;
mod measure;
mod walk;

#[cfg(test)]
mod tests;

use judge::Problem;
use std::io;
use std::path::Path;

fn main() {
    todo!("parse [--list] [root], print, exit 0, 1 or 2")
}

/// Walks `root`, measures every source file, reads the list and judges.
fn check(root: &Path) -> io::Result<Vec<Problem>> {
    let _ = root;
    todo!("walk, read, measure, read known.txt, judge")
}
