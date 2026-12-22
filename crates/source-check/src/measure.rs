//! A file's lines of code and its inline test modules.

/// A `#[cfg(test)] mod name { … }` written in a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Inline {
    /// The module's name.
    pub name: String,
    /// The 1-based line of its `mod` line.
    pub line: usize,
}

/// What the check knows about one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Measure {
    /// Lines that are neither blank, comment lines nor test modules.
    pub code_lines: usize,
    /// The inline test modules, in file order.
    pub inline: Vec<Inline>,
}

/// Measures a file's text.
pub fn measure(text: &str) -> Measure {
    let _ = text;
    todo!()
}
