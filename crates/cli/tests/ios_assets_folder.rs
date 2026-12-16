//! Guards the empty `assets` folder of the iOS project. The Xcode project copies
//! `gen/apple/assets` into the app, `tauri ios init` creates it empty, and git
//! stores no empty folder: only `assets/.gitkeep` keeps it in a clone, and a
//! regeneration checked in as it stands drops that file. Without the folder the
//! Xcode build fails, which on Linux nothing else would notice.

use std::fs;
use std::path::{Path, PathBuf};

const APPLE: &str = "apps/desktop/src-tauri/gen/apple";

fn apple() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .join(APPLE)
}

fn read(relative: &str) -> String {
    let path = apple().join(relative);
    fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {path:?}: {e}"))
}

#[test]
fn the_xcode_project_still_copies_the_assets_folder() {
    let dropped = "the Xcode project no longer copies `assets`; if a regeneration \
                   dropped it on purpose, remove this test and the paragraph in docs/IOS.md";
    let spec = read("project.yml");
    assert!(
        spec.lines().any(|line| line.trim() == "- path: assets"),
        "project.yml: {dropped}"
    );
    let project = read("hulahoop-desktop.xcodeproj/project.pbxproj");
    assert!(
        project.contains("assets in Resources"),
        "project.pbxproj: {dropped}"
    );
}

#[test]
fn the_assets_folder_is_kept_in_git() {
    assert!(
        apple().join("assets/.gitkeep").is_file(),
        "`gen/apple/assets/.gitkeep` is missing: git stores no empty folder and the \
         Xcode project copies `assets` into the app. Create the empty file again \
         (docs/IOS.md, Regenerate `gen/apple`)"
    );
}
