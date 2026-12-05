//! The runner's environments are the ones the server lists: both take their
//! names from the catalogue in `hulahoop-core`.

use crate::environment;
use hulahoop_core::environment as catalogue;

#[test]
fn the_runner_has_every_environment_of_the_catalogue_in_its_order() {
    let runner: Vec<&str> = environment::all().iter().map(|kind| kind.name()).collect();
    let listed: Vec<&str> = catalogue::kinds().iter().map(|kind| kind.name).collect();
    assert_eq!(runner, listed);
}

#[test]
fn the_catalogue_labels_each_environment_for_a_person() {
    assert_eq!(
        catalogue::kind("flake").map(|kind| kind.label),
        Some("nix flake")
    );
    assert_eq!(
        catalogue::kind("host").map(|kind| kind.label),
        Some("host tools")
    );
    assert!(catalogue::kind("docker").is_none());
    assert_eq!(catalogue::FLAKE.name, "flake");
    assert_eq!(catalogue::HOST.name, "host");
}
