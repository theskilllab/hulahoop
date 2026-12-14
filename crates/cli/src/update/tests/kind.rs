//! Which kind of install a binary is, from where it is and what it was built as.

use crate::install::Layout;
use crate::update::kind::{kind, Facts, Kind};
use std::path::PathBuf;

fn facts(exe: &str, linux: bool, version: Option<&str>) -> Facts {
    Facts {
        exe: PathBuf::from(exe),
        linux,
        version: version.map(str::to_string),
    }
}

const NIX: &str = "/nix/store/0abc-hulahoop-0.5.0/bin/.hulahoop-wrapped";
const APP: &str = "/Applications/Hulahoop.app/Contents/MacOS/hulahoop";
const UNPACKED: &str = "/tmp/hulahoop-update-x/release/hulahoop";

#[test]
fn a_binary_in_the_nix_store_is_nix() {
    let found = kind(&facts(NIX, true, Some("0.5.0")));
    assert!(matches!(found, Kind::Nix), "{NIX}");
}

#[test]
fn a_binary_inside_an_app_bundle_is_the_app() {
    let found = kind(&facts(APP, false, Some("0.5.0")));
    assert!(matches!(found, Kind::App), "{APP}");
}

#[test]
fn a_binary_without_a_release_number_is_a_development_build() {
    let found = kind(&facts(
        "/home/me/hulahoop/target/debug/hulahoop",
        true,
        None,
    ));
    assert!(matches!(found, Kind::Development));
}

#[test]
fn a_versioned_linux_binary_at_the_service_path_is_the_service() {
    let service = Layout::system().binary();
    let found = kind(&Facts {
        exe: service.clone(),
        linux: true,
        version: Some("0.5.0".to_string()),
    });
    assert!(matches!(found, Kind::Service), "{}", service.display());
}

#[test]
fn a_versioned_binary_anywhere_else_is_unpacked() {
    let found = kind(&facts(UNPACKED, true, Some("0.5.0")));
    assert!(matches!(found, Kind::Unpacked), "{UNPACKED}");
}

/// Nix is decided first: a store path is nix whatever else holds.
#[test]
fn the_nix_store_comes_before_the_release_number() {
    for version in [Some("0.5.0"), None] {
        let found = kind(&facts(NIX, true, version));
        assert!(matches!(found, Kind::Nix), "{version:?}");
    }
}

/// The app comes before the release number too.
#[test]
fn the_app_bundle_comes_before_the_release_number() {
    let found = kind(&facts(APP, false, None));
    assert!(matches!(found, Kind::App));
}

/// Only Linux has the service; elsewhere the same path is unpacked.
#[test]
fn the_service_path_off_linux_is_unpacked() {
    let found = kind(&Facts {
        exe: Layout::system().binary(),
        linux: false,
        version: Some("0.5.0".to_string()),
    });
    assert!(matches!(found, Kind::Unpacked));
}

/// A path that only looks like the service's is not it.
#[test]
fn a_versioned_linux_binary_beside_the_service_path_is_unpacked() {
    for exe in [
        "/usr/local/bin/hulahoop",
        "/opt/hulahoop/lib/hulahoop/hulahoop",
    ] {
        let found = kind(&facts(exe, true, Some("0.5.0")));
        assert!(matches!(found, Kind::Unpacked), "{exe}");
    }
}
