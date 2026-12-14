//! Guards how CI treats an upload whose failure says nothing about the code:
//! GitHub's artifact storage timing out must not turn a job red, but it must
//! still be visible, and a release asset upload must keep failing loudly.

use std::path::{Path, PathBuf};
use std::{env, fs};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_file(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// Every step of a workflow, as the text of its block: the lines from one
/// `      - ` step marker up to the next one or the next job.
fn steps(workflow: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut current: Option<String> = None;
    for line in workflow.lines() {
        let ends_step = line.starts_with("      - ")
            || (!line.trim().is_empty() && !line.starts_with("       "));
        if ends_step {
            found.extend(current.take());
        }
        if line.starts_with("      - ") {
            current = Some(String::new());
        }
        if let Some(step) = current.as_mut() {
            step.push_str(line);
            step.push('\n');
        }
    }
    found.extend(current);
    found
}

fn step_named<'a>(steps: &'a [String], name: &str) -> &'a str {
    let marker = format!("name: {name}\n");
    steps
        .iter()
        .find(|s| s.contains(&marker))
        .unwrap_or_else(|| panic!("ci.yml has a step named {name:?}"))
}

/// The value of `key:` in a step block, trimmed.
fn field<'a>(step: &'a str, key: &str) -> Option<&'a str> {
    let prefix = format!("{key}:");
    step.lines()
        .map(|l| l.trim_start().trim_start_matches("- "))
        .find_map(|l| l.strip_prefix(&prefix))
        .map(str::trim)
}

/// An upload step must not fail the job by itself, must keep its condition,
/// and must carry an id the notice step can read.
fn assert_tolerant_upload(step: &str, condition: &str) -> String {
    assert!(
        step.contains("uses: actions/upload-artifact@"),
        "the step is still an upload:\n{step}"
    );
    assert_eq!(
        field(step, "continue-on-error"),
        Some("true"),
        "a failed upload leaves the job with the result of the steps before it:\n{step}"
    );
    assert_eq!(
        field(step, "if"),
        Some(condition),
        "the upload keeps its condition:\n{step}"
    );
    field(step, "id")
        .unwrap_or_else(|| panic!("the upload has an id the notice step can read:\n{step}"))
        .to_string()
}

/// The step right after the upload says, in the job summary, that the
/// artifact was not stored, and runs even when an earlier step failed.
fn assert_notice_follows(all: &[String], upload: &str, id: &str, artifact: &str) {
    let at = all.iter().position(|s| s == upload).unwrap();
    let notice = all
        .get(at + 1)
        .unwrap_or_else(|| panic!("a step follows the {artifact} upload"));
    let condition = field(notice, "if").unwrap_or_default();
    assert!(
        condition.contains(&format!("steps.{id}.outcome == 'failure'")),
        "the notice runs only when the upload failed:\n{notice}"
    );
    assert!(
        condition.contains("always()"),
        "the notice runs when the tests failed too:\n{notice}"
    );
    assert!(
        notice.contains("GITHUB_STEP_SUMMARY"),
        "the notice writes a line to the job summary:\n{notice}"
    );
    assert!(
        notice.contains(artifact),
        "the summary line names the artifact {artifact}:\n{notice}"
    );
    assert!(
        notice.contains("::warning"),
        "the notice raises a warning annotation:\n{notice}"
    );
}

#[test]
fn the_junit_upload_cannot_fail_the_job_and_says_when_it_failed() {
    let all = steps(&repo_file(".github/workflows/ci.yml"));
    let upload = step_named(&all, "junit");
    let id = assert_tolerant_upload(upload, "always()");
    assert_notice_follows(&all, upload, &id, "junit-");
}

#[test]
fn the_without_nix_logs_upload_cannot_fail_the_job_and_says_when_it_failed() {
    let all = steps(&repo_file(".github/workflows/ci.yml"));
    let upload = step_named(&all, "the loop's logs");
    let id = assert_tolerant_upload(upload, "failure()");
    assert_notice_follows(&all, upload, &id, "without-nix-logs");
}

/// The notice reports; it never runs an upload again.
#[test]
fn ci_retries_no_upload() {
    let workflow = repo_file(".github/workflows/ci.yml");
    let uploads = workflow.matches("actions/upload-artifact@").count();
    assert_eq!(
        uploads, 2,
        "one junit upload and one logs upload, no second try"
    );
    assert!(
        !workflow.to_lowercase().contains("retry"),
        "no retry is added to ci.yml"
    );
}

/// The release assets are what `publish` attaches to the release, so a failed
/// upload there must stop the release.
#[test]
fn release_uploads_still_fail_loudly() {
    for path in [
        ".github/workflows/release.yml",
        ".github/workflows/release-recover.yml",
    ] {
        let workflow = repo_file(path);
        assert!(
            !workflow.contains("continue-on-error"),
            "{path} lets no step fail quietly"
        );
    }
    let release = repo_file(".github/workflows/release.yml");
    assert_eq!(
        release.matches("actions/upload-artifact@v4").count(),
        3,
        "release.yml keeps its three artifact uploads: each build's checksums and the update file"
    );
}
