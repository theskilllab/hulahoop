//! Guards the maintainer paragraph of "Updates" in `docs/INSTALL.md`: it must
//! name the exact form of each updater key. `keyId()` in
//! `apps/desktop/scripts/update-manifest.mjs` base64-decodes
//! `UPDATER_PUBLIC_KEY` and reads the second line of the result, so only the
//! one-line content of `<file>.pub` works; any other form fails the release.

use std::fs;
use std::path::Path;

const OPENING: &str = "For the maintainer: the updater signs each release";

/// The maintainer paragraph, its lines joined by single spaces.
fn maintainer_paragraph() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let guide = fs::read_to_string(root.join("docs/INSTALL.md"))
        .unwrap_or_else(|e| panic!("read docs/INSTALL.md: {e}"));
    let at = guide
        .find(OPENING)
        .expect("docs/INSTALL.md has the maintainer paragraph of \"Updates\"");
    let rest = &guide[at..];
    let end = rest.find("\n\n").unwrap_or(rest.len());
    rest[..end].split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The sentences of `paragraph` that name `needle`.
fn sentences_naming<'a>(paragraph: &'a str, needle: &str) -> Vec<&'a str> {
    let found: Vec<&str> = paragraph
        .split(". ")
        .filter(|s| s.contains(needle))
        .collect();
    assert!(
        !found.is_empty(),
        "the paragraph names {needle}: {paragraph}"
    );
    found
}

#[test]
fn the_public_key_variable_is_the_one_base64_line_of_the_pub_file() {
    let paragraph = maintainer_paragraph();
    for sentence in sentences_naming(&paragraph, "`UPDATER_PUBLIC_KEY`") {
        assert!(
            sentence.contains("`<file>.pub`"),
            "UPDATER_PUBLIC_KEY is said to be the content of `<file>.pub`: {sentence}"
        );
    }
    for needle in ["base64", "untrusted comment: minisign public key"] {
        assert!(
            paragraph.contains(needle),
            "the paragraph says the value is {needle:?}: {paragraph}"
        );
    }
    assert!(
        paragraph.contains("two-line") || paragraph.contains("two lines"),
        "the paragraph rules out the two-line minisign text: {paragraph}"
    );
    assert!(
        !paragraph.contains("(the public key)"),
        "the vague \"(the public key)\" is replaced: {paragraph}"
    );
}

#[test]
fn the_private_key_secret_is_the_whole_key_file() {
    let paragraph = maintainer_paragraph();
    for sentence in sentences_naming(&paragraph, "`UPDATER_PRIVATE_KEY`") {
        assert!(
            sentence.contains("whole content"),
            "UPDATER_PRIVATE_KEY is said to take the whole content of the key file: {sentence}"
        );
    }
}

/// The rewrite is limited to the two sentences about the keys; the rest of
/// the paragraph stays as it was.
#[test]
fn the_rest_of_the_maintainer_paragraph_is_kept() {
    let paragraph = maintainer_paragraph();
    for kept in [
        "Set both halves or neither: the release fails when only one is set.",
        "Keep the private key safe: if it is lost, installed apps can no longer \
         update, and every one of them needs a manual reinstall.",
        "The releases must be public, since the app reads `latest.json` from the \
         latest release without a token.",
        "To stop offering a release, delete `latest.json` from it.",
        "`pnpm --prefix apps/desktop tauri signer generate -w <file>`",
    ] {
        assert!(
            paragraph.contains(kept),
            "the paragraph keeps {kept:?}: {paragraph}"
        );
    }
}
