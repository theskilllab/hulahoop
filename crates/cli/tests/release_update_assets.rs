//! Guards what `.github/workflows/release.yml` gives `hulahoop update`: both
//! host builds are stamped with the version and the updater's public key, and
//! `promote` writes `VERSION` into `SHA256SUMS`, signs `SHA256SUMS`, checks the
//! signature's key, and uploads the signature before `SHA256SUMS` (a release
//! is complete once `SHA256SUMS` is on its page). The workflow itself only
//! runs on a real tag.

use std::fs;
use std::path::Path;

const PACK: &str = "      - name: pack the server, the runner, and the cli";

fn workflow() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    fs::read_to_string(root.join(".github/workflows/release.yml"))
        .unwrap_or_else(|e| panic!("read release.yml: {e}"))
}

/// The text from `start` up to the next `end`, both searched for after `from`.
fn between<'a>(text: &'a str, start: &str, end: &str) -> &'a str {
    let at = text
        .find(start)
        .unwrap_or_else(|| panic!("release.yml has no {start:?}"));
    let rest = &text[at..];
    let stop = rest[start.len()..]
        .find(end)
        .map_or(rest.len(), |i| i + start.len());
    &rest[..stop]
}

/// Where `needle` first appears in `text`, or a failure naming it.
fn at(text: &str, needle: &str) -> usize {
    text.find(needle)
        .unwrap_or_else(|| panic!("promote has no {needle:?}:\n{text}"))
}

fn promote(text: &str) -> &str {
    between(text, "\n  promote:\n", "\n  stable:\n")
}

#[test]
fn both_host_builds_are_stamped_with_the_version_and_the_public_key() {
    let text = workflow();
    let steps: Vec<&str> = text
        .match_indices(PACK)
        .map(|(i, _)| between(&text[i..], PACK, "\n      - "))
        .collect();
    assert_eq!(steps.len(), 2, "two pack steps: the Mac's and Linux's");
    for step in steps {
        for line in [
            "HULAHOOP_VERSION: ${{ github.ref_name }}",
            "HULAHOOP_UPDATER_PUBKEY: ${{ vars.UPDATER_PUBLIC_KEY }}",
        ] {
            assert!(step.contains(line), "{line} is missing from:\n{step}");
        }
    }
}

#[test]
fn promote_lists_version_then_signs_checks_the_key_and_then_uploads() {
    let text = workflow();
    let job = promote(&text);
    let version = at(job, "> release/VERSION");
    let listed = at(job, "sha256sum -- VERSION");
    let sign = at(
        job,
        "tauri signer sign \"$GITHUB_WORKSPACE/release/SHA256SUMS\"",
    );
    let key = at(job, "release.mjs same-key");
    let upload = at(job, "gh release upload");
    assert!(version < sign, "VERSION is written before signing");
    assert!(listed < sign, "VERSION is listed before signing");
    assert!(sign < key, "the key is checked after signing");
    assert!(key < upload, "the key is checked before any upload");
}

#[test]
fn promote_uploads_version_and_the_signature_before_sha256sums() {
    let text = workflow();
    let job = promote(&text);
    let uploads = &job[at(job, "gh release upload")..];
    let sums = at(uploads, "release/SHA256SUMS ");
    let sig = at(uploads, "release/SHA256SUMS.sig");
    let version = at(uploads, "release/VERSION");
    assert!(
        sig < sums,
        "the signature is uploaded before SHA256SUMS:\n{uploads}"
    );
    assert!(
        version < sums,
        "VERSION is uploaded before SHA256SUMS:\n{uploads}"
    );
}

#[test]
fn signing_runs_only_with_the_key_and_has_the_private_key() {
    let text = workflow();
    let job = promote(&text);
    assert!(
        job.contains("TAURI_SIGNING_PRIVATE_KEY"),
        "the signing step gets the private key:\n{job}"
    );
    let sign = at(
        job,
        "tauri signer sign \"$GITHUB_WORKSPACE/release/SHA256SUMS\"",
    );
    let step = job[..sign]
        .rfind("\n      - ")
        .expect("the signing command is in a step");
    assert!(
        job[step..sign].contains("if: env.SIGNS == 'true'"),
        "signing runs only when SIGNS is true:\n{}",
        &job[step..sign]
    );
}

#[test]
fn the_signature_is_never_listed_in_sha256sums() {
    let text = workflow();
    for line in text.lines().filter(|line| line.contains("sha256sum")) {
        assert!(
            !line.contains("SHA256SUMS.sig"),
            "SHA256SUMS.sig is given to sha256sum: {line}"
        );
    }
}
