//! The writer's answer without task keys, `#` numbers and links to pull
//! requests or issues. The skill forbids them too, but the writer sees task
//! keys to call its tools, so the server makes sure.

/// Characters a removed number or link leaves no space before.
const CLOSING: [char; 8] = ['.', ',', ';', ':', '!', '?', ')', ']'];
/// The most digits a `#` number has.
const NUMBER_DIGITS: usize = 5;

/// `text` without one code fence around it, task keys of `prefixes`
/// (brackets around one go with it), `#` numbers and pull request or issue
/// URLs, with the spaces they leave tidied.
pub(crate) fn without_numbers(text: &str, prefixes: &[String]) -> String {
    unfenced(text.trim())
        .lines()
        .map(|line| tidy(&cleaned_line(line, prefixes)))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// The answer inside one fence that wraps all of it.
fn unfenced(text: &str) -> &str {
    if !(text.starts_with("```") && text.ends_with("```") && text.len() > 6) {
        return text;
    }
    let inner = &text[..text.len() - 3];
    match inner.split_once('\n') {
        Some((_, body)) => body,
        None => text,
    }
}

fn cleaned_line(line: &str, prefixes: &[String]) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::new();
    let mut at = 0;
    while at < chars.len() {
        let starts_word = at == 0 || !chars[at - 1].is_alphanumeric();
        let end = starts_word
            .then(|| removed_at(&chars, at, prefixes))
            .flatten();
        let Some(end) = end else {
            out.push(chars[at]);
            at += 1;
            continue;
        };
        at = end;
        let opened = out.chars().last();
        let closes = chars.get(at).copied();
        if matches!(
            (opened, closes),
            (Some('('), Some(')')) | (Some('['), Some(']'))
        ) {
            out.pop();
            at += 1;
        }
    }
    out
}

/// Where a removed token starting at `at` ends, if one starts there.
fn removed_at(chars: &[char], at: usize, prefixes: &[String]) -> Option<usize> {
    number_end(chars, at)
        .or_else(|| link_end(chars, at))
        .or_else(|| {
            prefixes
                .iter()
                .find_map(|prefix| key_end(chars, at, prefix))
        })
}

/// `#` and 1 to 5 digits standing alone.
fn number_end(chars: &[char], at: usize) -> Option<usize> {
    if chars[at] != '#' {
        return None;
    }
    digits_end(chars, at + 1).filter(|end| end - at - 1 <= NUMBER_DIGITS)
}

/// `PREFIX-123` standing alone.
fn key_end(chars: &[char], at: usize, prefix: &str) -> Option<usize> {
    let mut end = at;
    for expected in prefix.chars().chain(['-']) {
        if chars.get(end) != Some(&expected) {
            return None;
        }
        end += 1;
    }
    digits_end(chars, end)
}

/// The end of a run of digits at `at` that no letter or digit follows.
fn digits_end(chars: &[char], at: usize) -> Option<usize> {
    let end = at
        + chars[at..]
            .iter()
            .take_while(|c| c.is_ascii_digit())
            .count();
    let alone = chars.get(end).is_none_or(|next| !next.is_alphanumeric());
    (end > at && alone).then_some(end)
}

/// A web link to a pull request or an issue, without the punctuation after it.
fn link_end(chars: &[char], at: usize) -> Option<usize> {
    let rest: String = chars[at..].iter().take(8).collect();
    if !(rest.starts_with("http://") || rest.starts_with("https://")) {
        return None;
    }
    let mut end = at
        + chars[at..]
            .iter()
            .take_while(|c| !c.is_whitespace())
            .count();
    while end > at && CLOSING.contains(&chars[end - 1]) {
        end -= 1;
    }
    let link: String = chars[at..end].iter().collect();
    (link.contains("/pull/") || link.contains("/issues/")).then_some(end)
}

/// One space between words, none before closing punctuation; indentation kept.
fn tidy(line: &str) -> String {
    let body = line.trim_start();
    let mut out = line[..line.len() - body.len()].to_string();
    for c in body.chars() {
        if c == ' ' && out.ends_with(' ') {
            continue;
        }
        if CLOSING.contains(&c) && out.ends_with(' ') {
            out.pop();
        }
        out.push(c);
    }
    out.trim_end().to_string()
}
