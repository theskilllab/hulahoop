use super::*;

const PATCH: &str = r#"diff --git a/calc.py b/calc.py
index 111..222 100644
--- a/calc.py
+++ b/calc.py
@@ -1,2 +1,6 @@
 def add(a, b):
     return a + b
+
+
+def mul(a, b):
+    return a * b
diff --git a/justfile b/justfile
--- a/justfile
+++ b/justfile
@@ -1 +1 @@
-test:
+test:  # weakened
"#;

#[test]
fn counts_lines_and_files() {
    let summary = summarize(PATCH);
    assert_eq!(summary.files, vec!["calc.py", "justfile"]);
    assert_eq!(summary.added, 5);
    assert_eq!(summary.removed, 1);
}

#[test]
fn gated_files_are_flagged_not_rejected() {
    let verdict = classify(PATCH, &["justfile".to_string()]);
    assert!(verdict.flags.contains(&RunFlag::TouchedContract));
}

#[test]
fn a_file_nothing_names_raises_nothing() {
    let verdict = classify(PATCH, &[]);
    assert!(!verdict.flags.contains(&RunFlag::TouchedContract));
}

#[test]
fn generated_files_are_invisible() {
    let patch = "+++ b/.envrc\n@@ -1 +1 @@\n+use flake\n";
    let summary = summarize(patch);
    assert!(summary.files.is_empty());
    assert_eq!(summary.added, 0);
}
