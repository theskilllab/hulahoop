//! Guards the TestFlight delivery: the workflow starts only by hand or on a
//! release tag, reads only its own App Store Connect secrets and forgets the
//! key file, and its two scripts pick the version and fail a refused upload.
//! The workflow itself needs a Mac; the scripts run here with a fake `xcrun`.

use std::collections::BTreeSet;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, iter, process};

const WORKFLOW: &str = ".github/workflows/testflight.yml";
const SECRETS: [&str; 3] = [
    "TESTFLIGHT_API_KEY_ID",
    "TESTFLIGHT_API_ISSUER_ID",
    "TESTFLIGHT_API_KEY_P8",
];

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn repo_file(path: &str) -> String {
    fs::read_to_string(root().join(path)).unwrap_or_else(|e| panic!("read {path}: {e}"))
}

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-testflight-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

/// The steps of a workflow, each as the text from its `      - ` marker on.
fn steps(workflow: &str) -> Vec<&str> {
    workflow.split("\n      - ").skip(1).collect()
}

/// The lines of the top-level `on:` block.
fn triggers(workflow: &str) -> String {
    let mut lines = workflow.lines().skip_while(|l| !l.starts_with("on:"));
    let first = lines.next().expect("the workflow has an `on:` block");
    let rest = lines.take_while(|l| l.trim().is_empty() || l.starts_with(' '));
    iter::once(first).chain(rest).collect::<Vec<_>>().join("\n")
}

fn secret_names(text: &str) -> BTreeSet<String> {
    text.split("secrets.")
        .skip(1)
        .map(|s| s.chars().take_while(|c| c.is_alphanumeric() || *c == '_'))
        .map(String::from_iter)
        .collect()
}

#[test]
fn the_workflow_starts_by_hand_and_on_release_tags_only() {
    let on = triggers(&repo_file(WORKFLOW));
    assert!(on.contains("workflow_dispatch"), "started by hand:\n{on}");
    assert!(
        on.contains("tags:") && on.contains("v*"),
        "by a v* tag:\n{on}"
    );
    assert!(
        !on.contains("pull_request"),
        "never on a pull request:\n{on}"
    );
    assert!(!on.contains("branches"), "never on a branch push:\n{on}");
}

#[test]
fn the_workflow_reads_only_its_own_secrets_and_only_inside_steps() {
    let workflow = repo_file(WORKFLOW);
    let wanted: BTreeSet<String> = SECRETS.iter().map(|s| s.to_string()).collect();
    assert_eq!(
        secret_names(&workflow),
        wanted,
        "the three TESTFLIGHT_ secrets, no Mac one"
    );
    for line in workflow.lines().filter(|l| l.contains("secrets.")) {
        assert!(
            line.starts_with("        "),
            "a secret is read inside a step only: {line}"
        );
    }
    assert!(!workflow.contains("set -x"), "no step traces its commands");
}

#[test]
fn the_key_file_is_removed_even_when_a_step_failed() {
    let workflow = repo_file(WORKFLOW);
    let all = steps(&workflow);
    let forget = all
        .iter()
        .find(|s| s.contains("rm -rf ~/.appstoreconnect/private_keys"))
        .expect("a step removes the key file");
    assert!(forget.contains("if: always()"), "it runs always:\n{forget}");
}

/// The pinned Xcode 26 runner, the version from the script, the run number as
/// `bundle.iOS.bundleVersion`, the App Store export and the checked upload.
#[test]
fn the_build_carries_the_run_number_and_the_scripted_version() {
    let workflow = repo_file(WORKFLOW);
    for needle in [
        "runs-on: macos-26",
        "scripts/ios-version.sh",
        "github.run_number",
        "bundleVersion",
        "--export-method app-store-connect",
        "scripts/testflight-upload.sh",
    ] {
        assert!(workflow.contains(needle), "testflight.yml has {needle}");
    }
}

#[test]
fn the_simulator_workflow_is_no_longer_called_and_the_mac_release_does_not_know_testflight() {
    let ios = repo_file(".github/workflows/ios.yml");
    assert!(!ios.contains("workflow_call"), "started by hand only");
    assert!(
        !ios.contains("TestFlight"),
        "its comment names no TestFlight"
    );
    let release = repo_file(".github/workflows/release.yml").to_lowercase();
    assert!(!release.contains("testflight"), "release.yml is unchanged");
}

#[test]
fn the_docs_list_each_secret_and_the_app_states_its_encryption() {
    let docs = repo_file("docs/IOS.md");
    assert!(!docs.contains("or by the TestFlight workflow"), "ios.yml");
    assert!(docs.contains("# TestFlight"), "a TestFlight section");
    for secret in SECRETS {
        assert!(docs.contains(secret), "docs/IOS.md names {secret}");
    }
    let plist: String = repo_file("apps/desktop/src-tauri/Info.ios.plist")
        .split_whitespace()
        .collect();
    assert!(
        plist.contains("<key>ITSAppUsesNonExemptEncryption</key><false/>"),
        "Info.ios.plist says the app uses no non-exempt encryption:\n{plist}"
    );
}

fn git(dir: &Path, args: &[&str]) {
    let status = Command::new("git")
        .args(["-c", "user.name=t", "-c", "user.email=t@t"])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .status()
        .unwrap();
    assert!(status.success(), "git {args:?}");
}

fn ios_version(dir: &Path, version: Option<&str>) -> Output {
    let mut command = Command::new("bash");
    command
        .arg(root().join("scripts/ios-version.sh"))
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env_remove("HULAHOOP_VERSION");
    if let Some(version) = version {
        command.env("HULAHOOP_VERSION", version);
    }
    command.output().unwrap()
}

#[test]
fn ios_version_drops_the_v_and_the_pre_release_suffix() {
    let dir = temp_dir("version-tag");
    for (tag, want) in [("v0.3.1", "0.3.1"), ("v0.3.0-rc1", "0.3.0")] {
        let output = ios_version(&dir, Some(tag));
        assert_eq!(output.status.code(), Some(0), "{tag}: {output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), want);
    }
    let output = ios_version(&dir, Some("main"));
    assert_eq!(
        output.status.code(),
        Some(1),
        "a branch name is no version: {output:?}"
    );
    assert!(!output.stderr.is_empty(), "it says what it read");
}

#[test]
fn ios_version_of_a_manual_run_is_the_nearest_tag() {
    let dir = temp_dir("version-describe");
    git(&dir, &["init", "-q"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "one"]);
    let untagged = ios_version(&dir, None);
    assert_eq!(
        untagged.status.code(),
        Some(1),
        "no tag, no version: {untagged:?}"
    );
    git(&dir, &["tag", "v0.2.0"]);
    git(&dir, &["commit", "-q", "--allow-empty", "-m", "two"]);
    let output = ios_version(&dir, None);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "0.2.0");
}

/// A fake `xcrun` that logs its arguments, prints `say` and exits with `code`.
struct Upload {
    dir: PathBuf,
    log: PathBuf,
    ipa: PathBuf,
}

impl Upload {
    fn new(tag: &str, say: &str, code: i32) -> Upload {
        let dir = temp_dir(tag);
        let bin = dir.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let log = dir.join("xcrun.log");
        let xcrun = bin.join("xcrun");
        let script = format!(
            "#!/bin/sh\necho \"$@\" >> '{}'\necho '{say}'\nexit {code}\n",
            log.display()
        );
        fs::write(&xcrun, script).unwrap();
        fs::set_permissions(&xcrun, Permissions::from_mode(0o755)).unwrap();
        let ipa = dir.join("Hulahoop.ipa");
        fs::write(&ipa, "ipa").unwrap();
        Upload { dir, log, ipa }
    }

    fn run(&self, vars: &[(&str, &str)]) -> (Option<i32>, String) {
        let bin = self.dir.join("bin");
        let path = format!("{}:{}", bin.display(), env::var("PATH").unwrap());
        let output = Command::new("bash")
            .arg(root().join("scripts/testflight-upload.sh"))
            .arg(&self.ipa)
            .env("PATH", path)
            .env_remove("TESTFLIGHT_KEY_ID")
            .env_remove("TESTFLIGHT_ISSUER_ID")
            .envs(vars.iter().copied())
            .output()
            .unwrap();
        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        (output.status.code(), text)
    }
}

const KEYS: [(&str, &str); 2] = [
    ("TESTFLIGHT_KEY_ID", "KEYID12345"),
    ("TESTFLIGHT_ISSUER_ID", "issuer-uuid-0000"),
];

#[test]
fn a_clean_upload_passes_the_file_and_the_key_to_altool() {
    let upload = Upload::new("upload-ok", "No errors uploading", 0);
    let (code, text) = upload.run(&KEYS);
    assert_eq!(code, Some(0), "{text}");
    let args = fs::read_to_string(&upload.log).expect("xcrun was called");
    assert!(args.starts_with("altool --upload-app --type ios"), "{args}");
    assert!(args.contains(&upload.ipa.display().to_string()), "{args}");
    assert!(args.contains("--apiKey KEYID12345"), "{args}");
    assert!(args.contains("--apiIssuer issuer-uuid-0000"), "{args}");
    assert!(!text.contains("KEYID12345"), "never printed:\n{text}");
}

#[test]
fn a_refused_upload_fails_with_the_store_s_message() {
    let upload = Upload::new("upload-refused", "The bundle version must be higher", 1);
    let (code, text) = upload.run(&KEYS);
    assert_eq!(code, Some(1), "{text}");
    assert!(text.contains("The bundle version must be higher"), "{text}");
    assert!(text.contains("::error::"), "an annotation:\n{text}");
}

#[test]
fn an_error_line_fails_the_upload_even_when_altool_exits_zero() {
    let upload = Upload::new("upload-error-line", "ERROR: ITMS-90062: bad version", 0);
    let (code, text) = upload.run(&KEYS);
    assert_eq!(code, Some(1), "{text}");
    let annotated = text.contains("::error::") && text.contains("ITMS-90062");
    assert!(annotated, "the failing line is an annotation:\n{text}");
}

#[test]
fn a_missing_variable_is_a_usage_error_and_altool_is_not_called() {
    let upload = Upload::new("upload-usage", "No errors uploading", 0);
    let (code, text) = upload.run(&KEYS[..1]);
    assert_eq!(code, Some(2), "{text}");
    assert!(!upload.log.exists(), "xcrun is not called");
}
