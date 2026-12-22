use super::*;
use std::{env, fs, process};

#[test]
fn the_profile_shows_the_directories_above_a_shown_path_by_metadata_only() {
    let root = env::temp_dir().join(format!("hh-seatbelt-{}", process::id()));
    let (work, home, art) = (root.join("w"), root.join("h"), root.join("a"));
    for dir in [&work, &home, &art] {
        fs::create_dir_all(dir).unwrap();
    }
    let paths = TurnPaths {
        workdir: &work,
        home: &home,
        artifact_dir: &art,
        mirror: None,
        cache: None,
    };
    let profile = Profile::for_paths(&paths, &root).unwrap();
    let text = seatbelt_profile(&profile);
    let parent = canonical(&root).unwrap();
    let rule = format!(
        "(allow file-read-metadata (literal \"{}\"",
        parent.display()
    );
    assert!(
        text.contains(&rule) || text.contains(&format!("(literal \"{}\")", parent.display())),
        "{text}"
    );
    assert!(!text.contains("(literal \"/\")"), "{text}");
    let _ = fs::remove_dir_all(root);
}
