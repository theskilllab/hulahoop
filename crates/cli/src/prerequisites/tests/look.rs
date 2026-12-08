//! `look` on a temporary machine: stand-in programs on a PATH of their own,
//! and the AppArmor directory, service environment and setting as given.

use crate::prerequisites::look::{look, Places};
use crate::prerequisites::Sandbox;
use std::fs::Permissions;
use std::os::unix::fs::{symlink, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-prerequisites-look-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn executable(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
    fs::set_permissions(path, Permissions::from_mode(0o755)).unwrap();
}

/// A `bwrap` stand-in that starts every sandbox.
fn starts(path: &Path) {
    executable(path, "#!/bin/sh\nexit 0\n");
}

/// A machine under `root` with `bin` as the service's PATH, an empty
/// AppArmor directory, no service environment and the setting at `setting`.
fn places(root: &Path, setting: &str) -> Places {
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    fs::create_dir_all(root.join("apparmor.d")).unwrap();
    Places {
        path: bin.display().to_string(),
        bwrap_env: None,
        service_env: root.join("service.env"),
        apparmor_dir: root.join("apparmor.d"),
        setting: setting.to_string(),
    }
}

#[test]
fn a_bwrap_that_starts_a_sandbox_is_found_and_starts() {
    let root = temp_dir("starts");
    let places = places(&root, "1");
    starts(&root.join("bin/bwrap"));

    let found = look(&places);
    assert_eq!(found.sandbox, Sandbox::Starts);
    assert_eq!(
        found.bwrap,
        Some(fs::canonicalize(root.join("bin/bwrap")).unwrap())
    );
    let _ = fs::remove_dir_all(root);
}

#[test]
fn a_refusing_bwrap_on_a_restricted_machine_is_refused_and_restricted() {
    let root = temp_dir("refused");
    let places = places(&root, "1\n");
    executable(
        &root.join("bin/bwrap"),
        "#!/bin/sh\necho 'bwrap: setting up uid map: Permission denied' >&2\nexit 1\n",
    );

    match look(&places).sandbox {
        Sandbox::Refused { error, restricted } => {
            assert!(restricted);
            assert!(error.contains("setting up uid map"), "{error}");
        }
        other => panic!("refused, not {other:?}"),
    }
    let _ = fs::remove_dir_all(root);
}

/// The runner reads `HULAHOOP_BWRAP` from the service's environment file,
/// so the install looks at the same program.
#[test]
fn a_bwrap_named_in_the_service_environment_wins_over_the_path() {
    let root = temp_dir("env");
    let places = places(&root, "0");
    starts(&root.join("bin/bwrap"));
    let own = root.join("own/bwrap");
    starts(&own);
    fs::write(
        &places.service_env,
        format!("RUST_LOG=info\nHULAHOOP_BWRAP={}\n", own.display()),
    )
    .unwrap();

    let found = look(&places);
    assert_eq!(found.bwrap, Some(fs::canonicalize(&own).unwrap()));
    let _ = fs::remove_dir_all(root);
}

/// AppArmor attaches a profile to the real path, so a link is resolved.
#[test]
fn a_linked_bwrap_resolves_to_its_target() {
    let root = temp_dir("link");
    let places = places(&root, "0");
    let real = root.join("store/bubblewrap/bin/bwrap");
    starts(&real);
    symlink(&real, root.join("bin/bwrap")).unwrap();

    let found = look(&places);
    assert_eq!(found.bwrap, Some(fs::canonicalize(&real).unwrap()));
    let _ = fs::remove_dir_all(root);
}

/// Another profile that already names bubblewrap blocks the narrow way;
/// without it, the same machine can take the narrow way.
#[test]
fn another_profile_naming_bwrap_blocks_the_narrow_way() {
    let root = temp_dir("profile");
    let places = places(&root, "1");
    starts(&root.join("bin/bwrap"));
    executable(&root.join("bin/apparmor_parser"), "#!/bin/sh\nexit 0\n");
    assert_eq!(look(&places).narrow, Ok(()), "the machine can take it");

    let real = fs::canonicalize(root.join("bin/bwrap")).unwrap();
    fs::write(
        places.apparmor_dir.join("bwrap-userns-restrict"),
        format!(
            "profile bwrap {} flags=(unconfined) {{\n  userns,\n}}\n",
            real.display()
        ),
    )
    .unwrap();
    assert!(look(&places).narrow.is_err(), "another profile governs it");
    let _ = fs::remove_dir_all(root);
}
