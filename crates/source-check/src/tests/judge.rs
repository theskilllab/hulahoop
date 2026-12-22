use crate::judge::judge;
use crate::known::parse;
use crate::measure::{Inline, Measure};

fn file(path: &str, code_lines: usize, inline: &[(&str, usize)]) -> (String, Measure) {
    let inline = inline
        .iter()
        .map(|&(name, line)| Inline {
            name: name.to_string(),
            line,
        })
        .collect();
    (path.to_string(), Measure { code_lines, inline })
}

fn problems(files: &[(String, Measure)], list: &str) -> Vec<String> {
    judge(files, &parse(list))
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn an_unlisted_file_past_500_lines_of_code_fails() {
    assert_eq!(
        problems(&[file("crates/x/src/a.rs", 501, &[])], ""),
        vec!["crates/x/src/a.rs: 501 lines of code, the limit is 500 (AGENTS.md, \"Keep files small\"). Put the new code in a new module."]
    );
}

#[test]
fn an_unlisted_file_at_500_lines_of_code_passes() {
    assert!(problems(&[file("crates/x/src/a.rs", 500, &[])], "").is_empty());
}

#[test]
fn an_unlisted_inline_test_module_fails_at_its_mod_line() {
    assert_eq!(
        problems(&[file("crates/x/src/a.rs", 10, &[("tests", 120)])], ""),
        vec!["crates/x/src/a.rs:120: tests inline in mod tests (AGENTS.md, \"Tests sit in a tests/ folder\"). Move them to a tests/ folder and leave \"#[cfg(test)] mod tests;\"."]
    );
}

#[test]
fn each_unlisted_inline_test_module_is_its_own_problem() {
    assert_eq!(
        problems(
            &[file("crates/x/src/a.rs", 10, &[("tests", 3), ("more", 40)])],
            ""
        )
        .len(),
        2
    );
}

#[test]
fn a_listed_long_file_above_its_number_fails() {
    assert_eq!(
        problems(&[file("crates/x/src/a.rs", 2560, &[])], "long 2553 crates/x/src/a.rs\n"),
        vec!["crates/x/src/a.rs: 2560 lines of code, listed at 2553 in crates/source-check/known.txt. A listed file may shrink, not grow (AGENTS.md, \"Keep files small\")."]
    );
}

#[test]
fn a_listed_long_file_at_or_below_its_number_passes() {
    let list = "long 2553 crates/x/src/a.rs\n";
    assert!(problems(&[file("crates/x/src/a.rs", 2553, &[])], list).is_empty());
    assert!(problems(&[file("crates/x/src/a.rs", 501, &[])], list).is_empty());
}

#[test]
fn a_listed_long_file_within_the_limit_now_fails_with_remove() {
    let list = "long 2553 crates/x/src/a.rs\n";
    for lines in [480, 500] {
        assert_eq!(
            problems(&[file("crates/x/src/a.rs", lines, &[])], list),
            vec![format!(
                "crates/x/src/a.rs: {lines} lines of code, within the limit now. Remove its \"long\" line from crates/source-check/known.txt."
            )]
        );
    }
}

#[test]
fn a_listed_inline_file_above_its_number_fails() {
    let modules = [("a", 1), ("b", 2), ("c", 3), ("d", 4)];
    assert_eq!(
        problems(&[file("crates/x/src/a.rs", 10, &modules)], "inline 3 crates/x/src/a.rs\n"),
        vec!["crates/x/src/a.rs: 4 inline test modules, listed at 3 in crates/source-check/known.txt (AGENTS.md, \"Tests sit in a tests/ folder\")."]
    );
}

#[test]
fn a_listed_inline_file_at_or_below_its_number_passes() {
    let list = "inline 3 crates/x/src/a.rs\n";
    assert!(problems(
        &[file(
            "crates/x/src/a.rs",
            10,
            &[("a", 1), ("b", 2), ("c", 3)]
        )],
        list
    )
    .is_empty());
    assert!(problems(&[file("crates/x/src/a.rs", 10, &[("a", 1)])], list).is_empty());
}

#[test]
fn a_listed_inline_file_with_none_now_fails_with_remove() {
    assert_eq!(
        problems(&[file("crates/x/src/a.rs", 10, &[])], "inline 3 crates/x/src/a.rs\n"),
        vec!["crates/x/src/a.rs: no inline tests now. Remove its \"inline\" line from crates/source-check/known.txt."]
    );
}

#[test]
fn a_listed_path_that_is_missing_fails_once() {
    assert_eq!(
        problems(&[], "long 600 crates/x/src/gone.rs\ninline 2 crates/x/src/gone.rs\n"),
        vec!["crates/x/src/gone.rs: listed in crates/source-check/known.txt and not found. Remove its line."]
    );
}

#[test]
fn a_bad_line_in_the_list_is_a_problem() {
    let got = problems(&[], "lung 600 crates/x/src/a.rs\n");
    assert_eq!(got.len(), 1);
    assert!(
        got[0].starts_with("crates/source-check/known.txt:1: cannot read"),
        "{got:?}"
    );
}

#[test]
fn a_path_listed_twice_is_a_problem() {
    let files = [file("crates/x/src/a.rs", 600, &[])];
    let got = problems(
        &files,
        "long 600 crates/x/src/a.rs\nlong 700 crates/x/src/a.rs\n",
    );
    assert_eq!(
        got,
        vec!["crates/source-check/known.txt:2: crates/x/src/a.rs is listed twice as \"long\"."]
    );
}

#[test]
fn problems_come_list_first_then_by_path_then_line() {
    let files = [
        file("crates/b.rs", 10, &[("t", 30), ("u", 5)]),
        file("crates/a.rs", 501, &[]),
    ];
    let got = problems(&files, "bad line\n");
    assert_eq!(got.len(), 4, "{got:?}");
    assert!(
        got[0].starts_with("crates/source-check/known.txt:1:"),
        "{got:?}"
    );
    assert!(got[1].starts_with("crates/a.rs: 501"), "{got:?}");
    assert!(got[2].starts_with("crates/b.rs:5:"), "{got:?}");
    assert!(got[3].starts_with("crates/b.rs:30:"), "{got:?}");
}
