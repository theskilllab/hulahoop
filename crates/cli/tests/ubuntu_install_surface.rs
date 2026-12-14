//! Guards the install surface for a Linux machine without nix: the Ubuntu
//! page and its removal block, the jj the Linux tarball carries, and the CI
//! that proves the install on GitHub's Ubuntu runner. The install itself is
//! run by `tests/e2e/installed.sh` in the `without-nix` job; these tests make
//! sure that job, and the files it reads, say what the plan says.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_file(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

/// The lines between the removal markers, inside their fence.
fn removal_block(page: &str) -> Vec<String> {
    let start = page
        .find("<!-- removal:start -->")
        .expect("docs/UBUNTU.md has <!-- removal:start -->");
    let end = page
        .find("<!-- removal:end -->")
        .expect("docs/UBUNTU.md has <!-- removal:end -->");
    assert!(start < end, "the markers are in order");
    page[start..end]
        .lines()
        .skip(1)
        .filter(|l| !l.starts_with("```"))
        .map(str::to_string)
        .collect()
}

/// CI runs this block as written, so it is pinned word for word: changing it
/// changes what "following the removal steps" means.
#[test]
fn the_ubuntu_page_carries_the_removal_block_ci_runs() {
    let page = repo_file("docs/UBUNTU.md");
    let block = removal_block(&page);
    let want = [
        "sudo systemctl disable --now hulahoop.service",
        "sudo rm -f /etc/systemd/system/hulahoop.service",
        "sudo systemctl daemon-reload",
        "sudo rm -rf /usr/local/lib/hulahoop /usr/local/bin/hulahoop",
        "# Your tasks, the database and the token. Leave this line out to keep them.",
        "rm -rf ~/.local/share/hulahoop ~/.config/hulahoop",
    ];
    let got: Vec<&str> = block
        .iter()
        .map(String::as_str)
        .filter(|l| !l.trim().is_empty())
        .collect();
    assert_eq!(got, want, "the removal block, verbatim");
    let fenced = page
        .split("<!-- removal:start -->")
        .nth(1)
        .unwrap()
        .trim_start();
    assert!(fenced.starts_with("```sh"), "the block is a ```sh fence");
}

#[test]
fn the_ubuntu_page_covers_what_a_person_needs() {
    let page = repo_file("docs/UBUNTU.md");
    for needle in [
        "https://raw.githubusercontent.com/theskilllab/hulahoop/stable/scripts/install.sh",
        "bubblewrap",
        "git",
        "curl",
        "SANDBOX.md",
        "kernel.apparmor_restrict_unprivileged_userns",
        "/usr/local/lib/hulahoop",
        "/etc/systemd/system/hulahoop.service",
        "hulahoop user setup-link",
        "service.env",
        "--refresh-path",
        "--listen",
        "--port",
        "direnv",
        "hulahoop doctor",
        "services.hulahoop",
    ] {
        assert!(page.contains(needle), "docs/UBUNTU.md mentions {needle}");
    }
}

#[test]
fn the_install_guide_points_to_the_ubuntu_page() {
    let guide = repo_file("docs/INSTALL.md");
    assert!(
        guide.contains("UBUNTU.md"),
        "docs/INSTALL.md links docs/UBUNTU.md"
    );
    assert!(
        guide.contains("jj"),
        "the release-asset bullet says Linux carries jj"
    );
}

/// The Linux tarball carries a pinned jj, checked against the measured
/// checksums of the upstream archives.
#[test]
fn the_linux_tarball_packs_a_pinned_checked_jj() {
    let script = repo_file("scripts/headless.sh");
    for needle in [
        "0.47.1",
        "d4b657f622ee50929c8916466dfa3d6a6c17a0a32b50e7b2c793707ec9ebcad7",
        "0f300e1576de8dabe0a9dedf0b87ae44f8accea5cf54d9a342a51061c1fb1bcd",
        "unknown-linux-musl",
        "tools/jj",
        "jj.LICENSE",
        "sha256sum",
    ] {
        assert!(script.contains(needle), "scripts/headless.sh has {needle}");
    }
}

/// The lines of one job: from its key to the next key at the same depth.
fn job(workflow: &str, name: &str) -> String {
    let key = format!("  {name}:");
    let mut lines = workflow.lines().skip_while(|l| *l != key);
    let first = lines.next().unwrap_or_else(|| panic!("job {name}"));
    let body = lines.take_while(|l| {
        let deeper = l.starts_with("   ") || l.trim().is_empty();
        deeper || l.trim_start().starts_with('#')
    });
    let mut text = first.to_string();
    for line in body {
        text.push('\n');
        text.push_str(line);
    }
    text
}

#[test]
fn the_without_nix_job_installs_finishes_a_task_and_removes() {
    let ci = repo_file(".github/workflows/ci.yml");
    let without = &job(&ci, "without-nix");
    assert!(
        without.contains("bash tests/e2e/installed.sh"),
        "without-nix runs installed.sh:\n{without}"
    );
    assert!(without.contains("SHA256SUMS"), "it writes SHA256SUMS");
    assert!(
        without.contains("tools/jj --version"),
        "it checks the packed jj"
    );
    assert!(
        !without.contains("JJ_VERSION"),
        "jj comes from the tarball now"
    );
    assert!(
        without.contains("timeout-minutes: 45"),
        "the stamped second build fits in the job's time:\n{without}"
    );
    assert!(
        without.contains("environments.sh host"),
        "the host loop still runs"
    );
    let installed = without.find("installed.sh").unwrap();
    let host = without.find("environments.sh host").unwrap();
    assert!(installed < host, "the host loop runs after the install");
}

#[test]
fn a_release_publishes_sha256sums_and_checks_the_packed_jj() {
    let release = repo_file(".github/workflows/release.yml");
    assert!(
        release.contains("SHA256SUMS"),
        "the release carries SHA256SUMS"
    );
    assert!(release.contains("tools/jj --version"));
    assert!(
        release.contains("scripts/install.sh"),
        "the release note names the install script"
    );
}

/// The e2e script installs a system service, so it refuses to start on a
/// machine that has not said it may.
#[test]
fn the_installed_e2e_refuses_outside_ci() {
    let script = root().join("tests/e2e/installed.sh");
    assert!(script.exists(), "tests/e2e/installed.sh exists");
    let syntax = Command::new("bash")
        .arg("-n")
        .arg(&script)
        .status()
        .unwrap();
    assert!(syntax.success(), "installed.sh parses");

    let empty = env::temp_dir().join("hulahoop-installed-e2e-no-dist");
    let output = Command::new("bash")
        .arg(&script)
        .arg(&empty)
        .env_remove("CI")
        .env_remove("HULAHOOP_E2E_INSTALL")
        .output()
        .unwrap();
    assert!(
        !output.status.success(),
        "installed.sh must refuse without CI=true or HULAHOOP_E2E_INSTALL=1"
    );
    let err = String::from_utf8_lossy(&output.stderr);
    let out = String::from_utf8_lossy(&output.stdout);
    assert!(
        format!("{out}{err}").contains("HULAHOOP_E2E_INSTALL"),
        "the refusal says how to allow it:\n{out}{err}"
    );
}

/// What the e2e proves, in the order the task's "Done when" lists it.
#[test]
fn the_installed_e2e_checks_each_done_when_point() {
    let script = repo_file("tests/e2e/installed.sh");
    for needle in [
        "command -v nix",
        "HULAHOOP_FAKE_SCRIPT",
        "HULAHOOP_RELEASE_URL",
        "scripts/install.sh",
        "is-active",
        "is-enabled",
        "hulahoop doctor",
        "tests/e2e/host-repo",
        "in_review",
        "nothing to change",
        "MainPID",
        "<!-- removal:start -->",
        "journalctl -u hulahoop.service",
    ] {
        assert!(script.contains(needle), "installed.sh has {needle}");
    }
    assert!(
        !script.contains("source tests/e2e/environments.sh")
            && !script.contains(". tests/e2e/environments.sh"),
        "installed.sh carries its own helpers"
    );
}

/// The section of the page under `heading`, up to the next `## ` heading.
fn section<'a>(page: &'a str, heading: &str) -> &'a str {
    let start = page
        .find(&format!("\n## {heading}\n"))
        .unwrap_or_else(|| panic!("docs/UBUNTU.md has a section \"{heading}\""));
    let body = &page[start + 1..];
    let end = body[3..].find("\n## ").map_or(body.len(), |at| at + 3);
    &body[..end]
}

/// "Updating" comes right after "Running it again" and says what
/// `hulahoop update` does before it replaces anything.
#[test]
fn the_ubuntu_page_says_how_to_update() {
    let page = repo_file("docs/UBUNTU.md");
    let updating = section(&page, "Updating");
    for needle in [
        "hulahoop update",
        "--check",
        "--wait",
        "signature",
        "checksum",
        "sudo",
        "install/previous",
    ] {
        assert!(
            updating.contains(needle),
            "\"Updating\" mentions {needle}:\n{updating}"
        );
    }
    let again = page
        .find("\n## Running it again\n")
        .expect("the page has \"Running it again\"");
    let next = page[again + 1..]
        .find("\n## ")
        .map(|at| again + 1 + at)
        .expect("a section follows \"Running it again\"");
    assert_eq!(
        page[next + 1..].lines().next(),
        Some("## Updating"),
        "\"Updating\" follows \"Running it again\""
    );
    assert!(
        section(&page, "Running it again").contains("Updating"),
        "\"Running it again\" points to \"Updating\""
    );
}

/// `without-nix` builds a second release, stamped 9.9.9 and signed, before the
/// install, and hands both to `installed.sh`.
#[test]
fn the_without_nix_job_builds_and_signs_a_newer_release() {
    let ci = repo_file(".github/workflows/ci.yml");
    let without = &job(&ci, "without-nix");
    for needle in [
        "mv dist dist-first",
        "HULAHOOP_VERSION=v9.9.9 bash scripts/headless.sh",
        "echo 9.9.9 > VERSION",
        "sha256sum *.tar.gz VERSION > SHA256SUMS",
        "--example sign_release",
        "dist/update.key",
        "mv dist dist-newer",
        "mv dist-first dist",
        "bash tests/e2e/installed.sh \"$PWD/dist\" \"$PWD/dist-newer\"",
    ] {
        assert!(
            without.contains(needle),
            "without-nix has {needle}:\n{without}"
        );
    }
    let shipped = without
        .find("the binary a release ships")
        .expect("the first build");
    let newer = without.find("HULAHOOP_VERSION=v9.9.9").unwrap();
    let install = without.find("bash tests/e2e/installed.sh").unwrap();
    assert!(
        shipped < newer && newer < install,
        "the newer release is built after the first and before the install"
    );
}

/// The e2e updates the installed service to the newer release between
/// installing it again and removing it.
#[test]
fn the_installed_e2e_updates_to_the_newer_release() {
    let script = repo_file("tests/e2e/installed.sh");
    for needle in [
        "<newer dist dir>",
        "hulahoop update --check",
        "hulahoop update --wait",
        "HULAHOOP_DEV_VERSION=0.0.1",
        "HULAHOOP_DEV_UPDATE_KEY",
        "update.key",
        "9.9.9",
        "/internal/update",
        "install/previous/hulahoop",
        "Hulahoop 9.9.9 is the latest release.",
    ] {
        assert!(script.contains(needle), "installed.sh has {needle}");
    }
    let main = script
        .rfind("install_again")
        .expect("installed.sh calls install_again");
    let after = &script[main..];
    let update = after.find("\n  update").or_else(|| after.find("\nupdate"));
    let remove = after.find("remove");
    assert!(
        matches!((update, remove), (Some(u), Some(r)) if u < r),
        "main calls update between install_again and remove:\n{after}"
    );
}
