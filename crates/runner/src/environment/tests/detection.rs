//! Which environment a tree uses, and how each runs a command.

use crate::environment::{self, detect, named, Environment, Machine, Tools};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::{env, fs};

/// The environment of a repository that records no tools.
fn of(recorded: Option<&str>, dir: &Path) -> Result<Box<dyn Environment>> {
    let machine = Machine {
        home: None,
        data_dir: dir,
    };
    environment::of(recorded, dir, &Tools::default(), &machine)
}

/// An empty directory of its own, removed when dropped.
struct Tree(PathBuf);

impl Tree {
    fn new(tag: &str) -> Self {
        let dir = env::temp_dir().join(format!("hh-env-{tag}-{}", uuid::Uuid::now_v7()));
        fs::create_dir_all(&dir).unwrap();
        Tree(dir)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn a_tree_with_a_flake_uses_the_flake_before_the_host() {
    let tree = Tree::new("flake");
    fs::write(tree.0.join("flake.nix"), "{ }\n").unwrap();
    let flake = named("flake").unwrap();
    assert!(flake.used_by(&tree.0));
    assert_eq!(detect(&tree.0).name(), "flake");
}

#[test]
fn a_tree_without_a_flake_uses_the_host() {
    let tree = Tree::new("host");
    fs::write(tree.0.join(".envrc"), "use flake\n").unwrap();
    assert!(!named("flake").unwrap().used_by(&tree.0));
    assert!(environment::host().used_by(&tree.0));
    assert_eq!(detect(&tree.0).name(), "host");
}

#[test]
fn the_flake_runs_a_command_through_direnv_and_the_host_as_it_is() {
    let command = ["sh", "-e", "-c", "x"];
    assert_eq!(
        named("flake").unwrap().argv(&command),
        ["direnv", "exec", ".", "sh", "-e", "-c", "x"]
    );
    assert_eq!(environment::host().argv(&command), command);
}

#[test]
fn a_recorded_environment_wins_over_what_the_tree_shows() {
    let tree = Tree::new("recorded");
    assert_eq!(of(Some("flake"), &tree.0).unwrap().name(), "flake");
    assert_eq!(of(None, &tree.0).unwrap().name(), "host");
}

#[test]
fn an_environment_this_runner_does_not_have_is_an_error_naming_it() {
    let tree = Tree::new("unknown");
    let error = of(Some("nope"), &tree.0).err().expect("an error");
    assert!(error.to_string().contains("`nope`"), "{error}");
}

#[test]
fn only_the_flake_needs_programs_and_files() {
    let flake = named("flake").unwrap();
    let programs: Vec<&str> = flake.requirements().iter().map(|r| r.program).collect();
    assert_eq!(programs, ["nix", "direnv"]);
    assert_eq!(
        flake.defining_files(),
        ["flake.nix", "flake.lock", ".envrc"]
    );
    let host = environment::host();
    assert!(host.requirements().is_empty());
    assert!(host.defining_files().is_empty());
}
