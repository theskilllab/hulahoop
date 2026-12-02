use super::{check_name, split_front_matter};

/// A skill pasted as a whole `SKILL.md` carries its own identity, and the body
/// the agent reads is the markdown under the front matter.
#[test]
fn a_pasted_skill_md_gives_up_its_name_and_description() {
    let (name, description, body) = split_front_matter(
            "",
            "",
            "---\nname: house-style\ndescription: how we write here\n---\n\n# House Style\n\nUse sentences.\n",
        );
    assert_eq!(name, "house-style");
    assert_eq!(description, "how we write here");
    assert_eq!(body, "# House Style\n\nUse sentences.");
}

/// The editor's fields are the source when there is no front matter, and a
/// paragraph that merely starts with dashes is body text.
#[test]
fn a_body_without_front_matter_keeps_what_the_editor_says() {
    let (name, description, body) = split_front_matter(
        "house-style",
        "how we write",
        "# House Style\n\nUse sentences.",
    );
    assert_eq!(name, "house-style");
    assert_eq!(description, "how we write");
    assert_eq!(body, "# House Style\n\nUse sentences.");

    let (_, _, body) = split_front_matter("x", "y", "--- not a block\nstill body");
    assert_eq!(body, "--- not a block\nstill body");
}

/// The name is a directory in the checkout, so spaces become hyphens and case
/// folds; anything that cannot be a path is refused rather than slugified into
/// something surprising.
#[test]
fn a_name_is_a_directory() {
    assert_eq!(check_name(" House Style \n").expect("name"), "house-style");
    assert!(check_name("sql/notes").is_err());
    assert!(check_name("  ").is_err());
}
