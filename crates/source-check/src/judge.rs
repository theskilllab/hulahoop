//! Measures and the list to problems, and their wording.

use crate::known::Known;
use crate::measure::Measure;
use std::fmt;

/// The most lines of code a file not on the list may hold.
pub const LIMIT: usize = 500;

/// One broken rule, printed as one line.
#[derive(Debug)]
pub struct Problem {}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let _ = f;
        todo!()
    }
}

/// Every problem the measured files and the list hold.
pub fn judge(measured: &[(String, Measure)], known: &Known) -> Vec<Problem> {
    let _ = (measured, known);
    todo!()
}
