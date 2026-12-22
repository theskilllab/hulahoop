use super::{code, Tree};
use crate::check;
use crate::known::render;
use crate::measure::measure;
use crate::walk::source_files;
use std::fs;
use std::path::{Path, PathBuf};

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn messages(root: &Path) -> Vec<String> {
    check(root)
        .unwrap()
        .iter()
        .map(ToString::to_string)
        .collect()
}

#[test]
fn the_repository_passes_the_check() {
    assert_eq!(messages(&repository()), Vec::<String>::new());
}

#[test]
fn the_list_is_the_list_output_for_the_repository_under_its_two_comment_lines() {
    let root = repository();
    let measured: Vec<_> = source_files(&root)
        .unwrap()
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(root.join(&path)).unwrap();
            let measure = measure(&text);
            (path, measure)
        })
        .collect();
    let known = fs::read_to_string(root.join("crates/source-check/known.txt")).unwrap();
    let expected = format!(
        "# Files that break a rule today. A listed file may shrink and may not grow.\n# This list only gets shorter: a file that now passes must be removed.\n{}",
        render(&measured)
    );
    assert_eq!(known, expected);
}

#[test]
fn a_new_long_file_in_a_tree_without_a_list_fails() {
    let tree = Tree::new("check-long");
    tree.file("crates/core/src/big.rs", &code(501));
    tree.file("crates/core/src/small.rs", &code(500));
    assert_eq!(
        messages(tree.root()),
        vec!["crates/core/src/big.rs: 501 lines of code, the limit is 500 (AGENTS.md, \"Keep files small\"). Put the new code in a new module."]
    );
}

#[test]
fn an_inline_test_module_in_an_unlisted_file_fails() {
    let tree = Tree::new("check-inline");
    tree.file(
        "crates/core/src/lib.rs",
        "fn a() {}\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {}\n}\n",
    );
    tree.file(
        "crates/core/src/tests/mod.rs",
        "#[cfg(test)]\nmod deep {\n}\n",
    );
    assert_eq!(
        messages(tree.root()),
        vec!["crates/core/src/lib.rs:3: tests inline in mod tests (AGENTS.md, \"Tests sit in a tests/ folder\"). Move them to a tests/ folder and leave \"#[cfg(test)] mod tests;\"."]
    );
}

#[test]
fn the_check_reads_the_list_from_the_tree() {
    let tree = Tree::new("check-list");
    tree.file("crates/core/src/big.rs", &code(600));
    tree.file(
        "crates/source-check/known.txt",
        "# c\nlong 600 crates/core/src/big.rs\nlong 700 crates/core/src/gone.rs\n",
    );
    assert_eq!(
        messages(tree.root()),
        vec!["crates/core/src/gone.rs: listed in crates/source-check/known.txt and not found. Remove its line."]
    );
}

#[test]
fn no_file_of_crates_core_holds_an_inline_test_module_or_a_line_in_the_list() {
    let root = repository();
    let inline: Vec<String> = source_files(&root)
        .unwrap()
        .into_iter()
        .filter(|path| path.starts_with("crates/core/"))
        .filter(|path| {
            let text = fs::read_to_string(root.join(path)).unwrap();
            !measure(&text).inline.is_empty()
        })
        .collect();
    let known = fs::read_to_string(root.join("crates/source-check/known.txt")).unwrap();
    let listed: Vec<&str> = known
        .lines()
        .filter(|line| line.contains("crates/core/"))
        .collect();
    assert_eq!((inline, listed), (Vec::<String>::new(), Vec::<&str>::new()));
}
