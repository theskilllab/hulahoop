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

/// What follows a `#[cfg(test…)]` line, past its attributes and comments.
enum Target<'a> {
    /// `mod name {`: an inline module.
    Body(&'a str),
    /// `mod name;`: a module kept in its own file.
    Declaration,
    /// Anything else, which is counted as code.
    Other,
}

/// Measures a file's text.
pub fn measure(text: &str) -> Measure {
    let lines: Vec<&str> = text.lines().collect();
    let mut code_lines = 0;
    let mut inline = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_start();
        if line.is_empty() || line.starts_with("//") {
            i += 1;
            continue;
        }
        if is_cfg_test(line) {
            let at = skip_attributes(&lines, i + 1);
            match lines.get(at).map_or(Target::Other, |l| target(l)) {
                Target::Body(name) => {
                    inline.push(Inline {
                        name: name.to_string(),
                        line: at + 1,
                    });
                    i = closing_line(&lines, at) + 1;
                    continue;
                }
                Target::Declaration => {
                    i = at + 1;
                    continue;
                }
                Target::Other => {}
            }
        }
        code_lines += 1;
        i += 1;
    }
    Measure { code_lines, inline }
}

fn is_cfg_test(line: &str) -> bool {
    line.starts_with("#[cfg(test") || line.starts_with("#[cfg(all(test")
}

/// The first line from `from` on that is neither an attribute nor a comment.
fn skip_attributes(lines: &[&str], from: usize) -> usize {
    let mut at = from;
    while lines.get(at).is_some_and(|l| {
        let l = l.trim_start();
        l.starts_with("#[") || l.starts_with("//")
    }) {
        at += 1;
    }
    at
}

fn target(line: &str) -> Target<'_> {
    let rest = without_visibility(line.trim_start());
    let Some(rest) = rest.strip_prefix("mod ") else {
        return Target::Other;
    };
    let end = rest
        .find(|c: char| !(c.is_alphanumeric() || c == '_'))
        .unwrap_or(rest.len());
    let (name, after) = rest.split_at(end);
    match (name.is_empty(), after) {
        (false, " {") => Target::Body(name),
        (false, ";") => Target::Declaration,
        _ => Target::Other,
    }
}

/// `line` without a leading `pub` or `pub(…)` and the space after it.
fn without_visibility(line: &str) -> &str {
    if let Some(rest) = line.strip_prefix("pub(") {
        return rest
            .find(')')
            .map_or(line, |close| &rest[close + 1..])
            .trim_start();
    }
    line.strip_prefix("pub ").unwrap_or(line)
}

/// The line closing the module opened at `open`: its own indentation and `}`
/// alone (rustfmt's shape), or the last line when there is none.
fn closing_line(lines: &[&str], open: usize) -> usize {
    let opening = lines[open];
    let indent = &opening[..opening.len() - opening.trim_start().len()];
    (open + 1..lines.len())
        .find(|&at| lines[at].strip_prefix(indent) == Some("}"))
        .unwrap_or(lines.len() - 1)
}
