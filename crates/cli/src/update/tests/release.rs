//! A release read through the steps of `scripts/install.sh`, from a `file://`
//! directory made here, with a stand-in `uname` on the `PATH` it is given.

use super::signing::Signer;
use crate::update::release::{Release, Step};
use std::ffi::OsString;
use std::fs::Permissions;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::process::Command;
use std::{env, fs};
use tempfile::TempDir;

const ASSET: &str = "hulahoop-x86_64-unknown-linux-gnu.tar.gz";

/// A release directory and a directory of stand-ins, both removed on drop.
struct Dist {
    dist: TempDir,
    bin: TempDir,
}

impl Dist {
    /// A signed release of `version` whose asset holds a `hulahoop`.
    fn new(version: &str) -> Dist {
        let made = Dist {
            dist: TempDir::new().unwrap(),
            bin: TempDir::new().unwrap(),
        };
        let uname = made.bin.path().join("uname");
        fs::write(
            &uname,
            "#!/bin/sh\ncase \"$1\" in\n  -m) echo x86_64 ;;\n  *) echo Linux ;;\nesac\n",
        )
        .unwrap();
        fs::set_permissions(&uname, Permissions::from_mode(0o755)).unwrap();
        let dist = made.dist.path();
        fs::write(dist.join("VERSION"), format!("{version}\n")).unwrap();
        pack(dist);
        let sums = Command::new("sha256sum")
            .args(["VERSION", ASSET])
            .current_dir(dist)
            .output()
            .expect("run sha256sum");
        fs::write(dist.join("SHA256SUMS"), sums.stdout).unwrap();
        Signer::new().sign_file(&dist.join("SHA256SUMS"));
        made
    }

    fn release(&self) -> Release {
        let path = format!(
            "{}:{}",
            self.bin.path().display(),
            env::var("PATH").unwrap_or_default()
        );
        let url = format!("file://{}", self.dist.path().display());
        Release::open()
            .expect("open a release directory")
            .with_env(vec![
                (OsString::from("PATH"), OsString::from(path)),
                (OsString::from("HULAHOOP_RELEASE_URL"), OsString::from(url)),
            ])
    }
}

fn pack(dist: &Path) {
    let pack = TempDir::new().unwrap();
    fs::write(pack.path().join("hulahoop"), "#!/bin/sh\nexit 0\n").unwrap();
    let status = Command::new("tar")
        .arg("-czf")
        .arg(dist.join(ASSET))
        .arg("-C")
        .arg(pack.path())
        .arg("hulahoop")
        .status()
        .expect("run tar");
    assert!(status.success(), "tar");
}

#[test]
fn the_check_step_reads_the_version_trimmed() {
    let dist = Dist::new("0.5.0");
    let release = dist.release();
    release.step(Step::Check).expect("check");
    assert_eq!(release.version().expect("VERSION"), "0.5.0");
    assert!(
        release.file("SHA256SUMS.sig").is_file(),
        "the signature was fetched"
    );
    assert!(!release.file(ASSET).exists(), "check downloads no asset");
}

#[test]
fn fetch_and_unpack_put_the_release_in_its_directory() {
    let dist = Dist::new("0.5.0");
    let release = dist.release();
    release.step(Step::Fetch).expect("fetch");
    assert!(release.file(ASSET).is_file());
    release.step(Step::Unpack).expect("unpack");
    assert!(release.unpacked().join("hulahoop").is_file());
}

#[test]
fn an_asset_with_a_wrong_checksum_fails_the_fetch() {
    let dist = Dist::new("0.5.0");
    fs::write(dist.dist.path().join(ASSET), "not the asset").unwrap();
    let release = dist.release();
    let error = format!("{:#}", release.step(Step::Fetch).expect_err("refused"));
    assert!(
        error.contains(&format!("{ASSET} does not match its checksum")),
        "{error}"
    );
    assert!(
        !error.contains("hulahoop update: "),
        "the prefix is dropped: {error}"
    );
    assert_eq!(error, error.trim(), "trimmed");
}

#[test]
fn a_failed_step_says_the_reason_without_the_prefix() {
    let dist = Dist::new("0.5.0");
    fs::remove_file(dist.dist.path().join("SHA256SUMS.sig")).unwrap();
    let release = dist.release();
    let error = format!("{:#}", release.step(Step::Check).expect_err("refused"));
    assert!(error.starts_with("this release is not signed"), "{error}");
    assert!(!error.contains("hulahoop update: "), "{error}");
}

#[test]
fn the_release_directory_is_removed_on_drop() {
    let dist = Dist::new("0.5.0");
    let release = dist.release();
    release.step(Step::Check).expect("check");
    let dir = release.unpacked().parent().unwrap().to_path_buf();
    assert!(dir.is_dir());
    assert!(
        dir.file_name()
            .unwrap()
            .to_string_lossy()
            .starts_with("hulahoop-update-"),
        "{}",
        dir.display()
    );
    drop(release);
    assert!(!dir.exists(), "{} is removed", dir.display());
}
