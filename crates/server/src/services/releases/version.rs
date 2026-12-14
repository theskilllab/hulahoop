//! Which tag names are releases, and the version after one.
//!
//! A release tag is `<prefix><numbers><pre><build>`: 2 to 4 groups of digits
//! joined by `.`, after any prefix that does not end in a digit or a `.`,
//! with an optional `-pre` and `+build`. No naming scheme is required, so
//! `v0.1.3`, `release-1.2.0` and `mypkg@2.0.0` all count.

/// A tag name read as a version: `<prefix><numbers><pre><build>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagVersion {
    pub prefix: String,
    pub numbers: Vec<u64>,
    /// The pre-release part, without its leading `-`.
    pub pre: Option<String>,
}

impl TagVersion {
    /// The version in a tag's name, or `None` when the tag is not a release.
    /// The prefix is the shortest one that leaves a version behind it.
    pub fn parse(name: &str) -> Option<Self> {
        name.char_indices()
            .map(|(at, _)| at)
            .filter(|&at| prefix_allowed(&name[..at]))
            .find_map(|at| {
                let (numbers, pre) = parse_version(&name[at..])?;
                Some(TagVersion {
                    prefix: name[..at].to_string(),
                    numbers,
                    pre,
                })
            })
    }

    /// Whether the tag names a pre-release.
    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some()
    }

    /// The next patch: the last number group plus one, same prefix.
    pub fn next(&self) -> String {
        let mut numbers = self.numbers.clone();
        if let Some(last) = numbers.last_mut() {
            *last += 1;
        }
        let numbers: Vec<String> = numbers.iter().map(u64::to_string).collect();
        format!("{}{}", self.prefix, numbers.join("."))
    }
}

/// A prefix may not end in a digit or a `.`, or `v1.2.3` could be read as
/// prefix `v1.` and version `2.3`.
fn prefix_allowed(prefix: &str) -> bool {
    !prefix.ends_with(|c: char| c.is_ascii_digit() || c == '.')
}

/// The numbers and pre-release of `rest`, which must be a whole version.
fn parse_version(rest: &str) -> Option<(Vec<u64>, Option<String>)> {
    let (core, build) = match rest.split_once('+') {
        Some((core, build)) => (core, Some(build)),
        None => (rest, None),
    };
    if build.is_some_and(|build| !is_identifier(build)) {
        return None;
    }
    let (numbers, pre) = match core.split_once('-') {
        Some((numbers, pre)) => (numbers, Some(pre)),
        None => (core, None),
    };
    if pre.is_some_and(|pre| !is_identifier(pre)) {
        return None;
    }
    let numbers = parse_numbers(numbers)?;
    Some((numbers, pre.map(str::to_string)))
}

fn parse_numbers(text: &str) -> Option<Vec<u64>> {
    let groups: Vec<&str> = text.split('.').collect();
    if !(2..=4).contains(&groups.len()) {
        return None;
    }
    groups
        .iter()
        .map(|group| {
            if group.is_empty() || !group.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            group.parse().ok()
        })
        .collect()
}

/// One or more of `[0-9A-Za-z.-]`.
fn is_identifier(text: &str) -> bool {
    !text.is_empty()
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
}
