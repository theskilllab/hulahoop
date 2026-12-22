use crate::known::{parse, render, Entry, Kind, Known};
use crate::measure::{Inline, Measure};

fn entry(kind: Kind, ceiling: usize, path: &str) -> Entry {
    Entry {
        kind,
        ceiling,
        path: path.to_string(),
    }
}

fn measured(path: &str, code_lines: usize, inline: usize) -> (String, Measure) {
    let inline = (0..inline)
        .map(|i| Inline {
            name: format!("m{i}"),
            line: i + 1,
        })
        .collect();
    (path.to_string(), Measure { code_lines, inline })
}

#[test]
fn the_list_is_parsed_past_comments_and_blank_lines() {
    let text = "# Files that break a rule today.\n\nlong 2553 crates/server/src/gql.rs\n# more\ninline 3 crates/server/src/github.rs\n";
    assert_eq!(
        parse(text),
        Known {
            entries: vec![
                entry(Kind::Long, 2553, "crates/server/src/gql.rs"),
                entry(Kind::Inline, 3, "crates/server/src/github.rs"),
            ],
            bad: vec![],
        }
    );
}

#[test]
fn a_line_that_does_not_parse_is_a_problem() {
    for line in [
        "long abc crates/a.rs",
        "short 3 crates/a.rs",
        "long 3",
        "long 3 crates/a.rs extra",
        "long -1 crates/a.rs",
    ] {
        let known = parse(&format!("# c\n{line}\n"));
        assert_eq!(
            known.bad,
            vec![format!(
                "crates/source-check/known.txt:2: cannot read \"{line}\". Expected \"long <number> <path>\" or \"inline <number> <path>\"."
            )],
            "for {line:?}"
        );
        assert!(known.entries.is_empty(), "for {line:?}");
    }
}

#[test]
fn a_path_listed_twice_in_one_kind_is_a_problem_at_the_second_line() {
    let known = parse("long 600 crates/a.rs\ninline 2 crates/a.rs\nlong 700 crates/a.rs\n");
    assert_eq!(
        known.bad,
        vec![
            "crates/source-check/known.txt:3: crates/a.rs is listed twice as \"long\".".to_string()
        ]
    );
    assert_eq!(
        known
            .entries
            .iter()
            .find(|e| e.kind == Kind::Long)
            .unwrap()
            .ceiling,
        600,
        "the first entry is the one judged"
    );
}

#[test]
fn render_writes_long_lines_then_inline_lines_sorted_by_path() {
    let files = vec![
        measured("crates/b.rs", 900, 0),
        measured("crates/a.rs", 501, 2),
        measured("crates/c.rs", 10, 1),
        measured("crates/d.rs", 500, 0),
    ];
    assert_eq!(
        render(&files),
        "long 501 crates/a.rs\nlong 900 crates/b.rs\ninline 2 crates/a.rs\ninline 1 crates/c.rs\n"
    );
}

#[test]
fn a_file_of_exactly_500_lines_of_code_is_not_rendered() {
    assert_eq!(render(&[measured("crates/a.rs", 500, 0)]), "");
}

#[test]
fn render_then_parse_gives_back_the_same_entries() {
    let files = vec![
        measured("crates/a.rs", 501, 2),
        measured("crates/c.rs", 10, 1),
    ];
    let known = parse(&render(&files));
    assert_eq!(
        known,
        Known {
            entries: vec![
                entry(Kind::Long, 501, "crates/a.rs"),
                entry(Kind::Inline, 2, "crates/a.rs"),
                entry(Kind::Inline, 1, "crates/c.rs"),
            ],
            bad: vec![],
        }
    );
}
