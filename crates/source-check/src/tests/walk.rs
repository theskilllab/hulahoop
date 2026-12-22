use super::Tree;
use crate::walk::source_files;

#[test]
fn the_walk_reads_crates_and_the_tauri_shell_sorted_with_slashes() {
    let tree = Tree::new("walk-reads");
    tree.file("crates/a/src/lib.rs", "");
    tree.file("crates/a/src/b/c.rs", "");
    tree.file("crates/entity/build.rs", "");
    tree.file("apps/desktop/src-tauri/src/main.rs", "");
    tree.file("crates/a/README.md", "");
    tree.file("apps/other/x.rs", "");
    tree.file("docs/x.rs", "");
    assert_eq!(
        source_files(tree.root()).unwrap(),
        vec![
            "apps/desktop/src-tauri/src/main.rs",
            "crates/a/src/b/c.rs",
            "crates/a/src/lib.rs",
            "crates/entity/build.rs",
        ]
    );
}

#[test]
fn the_walk_skips_target_gen_tests_and_the_generated_entity_sources() {
    let tree = Tree::new("walk-skips");
    tree.file("crates/a/src/lib.rs", "");
    tree.file("crates/a/src/tests/mod.rs", "");
    tree.file("crates/a/src/x/tests/deep.rs", "");
    tree.file("crates/a/tests/it.rs", "");
    tree.file("crates/a/target/debug/x.rs", "");
    tree.file("crates/a/src/gen/x.rs", "");
    tree.file("crates/entity/src/prelude.rs", "");
    tree.file("apps/desktop/src-tauri/gen/schema.rs", "");
    tree.file("apps/desktop/src-tauri/target/x.rs", "");
    assert_eq!(
        source_files(tree.root()).unwrap(),
        vec!["crates/a/src/lib.rs"]
    );
}

#[test]
fn a_file_named_like_a_test_outside_a_tests_directory_is_read() {
    let tree = Tree::new("walk-tests-name");
    tree.file("crates/a/src/tests.rs", "");
    tree.file("crates/a/src/tools_tests.rs", "");
    assert_eq!(
        source_files(tree.root()).unwrap(),
        vec!["crates/a/src/tests.rs", "crates/a/src/tools_tests.rs"]
    );
}

#[test]
fn a_tree_without_apps_is_walked() {
    let tree = Tree::new("walk-no-apps");
    tree.file("crates/a/src/lib.rs", "");
    assert_eq!(
        source_files(tree.root()).unwrap(),
        vec!["crates/a/src/lib.rs"]
    );
}
