//! A repository's recorded tools reach a run only through the environment
//! it uses: the host gives them, a flake drops them and stays as it was.

use crate::environment::{self, Environment, Flake, Host, Machine, ToolFolder, Tools};
use serde_json::json;
use std::path::PathBuf;
use std::{env, fs, slice};

/// A made-up home and data directory, and a tool folder beside them with
/// `bin` and `sbin` inside.
struct Layout {
    root: PathBuf,
    home: PathBuf,
    data: PathBuf,
    tools: PathBuf,
}

impl Layout {
    fn new(tag: &str) -> Layout {
        let root = env::temp_dir().join(format!("hh-tools-{tag}-{}", uuid::Uuid::now_v7()));
        for dir in ["home/u", "data", "tools/bin", "tools/sbin"] {
            fs::create_dir_all(root.join(dir)).unwrap();
        }
        let root = root.canonicalize().unwrap();
        Layout {
            home: root.join("home/u"),
            data: root.join("data"),
            tools: root.join("tools"),
            root,
        }
    }

    fn machine(&self) -> Machine<'_> {
        Machine {
            home: Some(&self.home),
            data_dir: &self.data,
        }
    }

    fn tools(&self, on_path: &[&str], cache_variables: &[&str]) -> Tools {
        Tools {
            folders: vec![ToolFolder {
                path: self.tools.clone(),
                on_path: on_path.iter().map(|entry| entry.to_string()).collect(),
            }],
            cache_variables: cache_variables
                .iter()
                .map(|name| name.to_string())
                .collect(),
        }
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[test]
fn the_envelope_section_is_read_as_sent() {
    let tools = Tools::from_section(&json!({
        "environment": "host",
        "tool_folders": [
            { "path": "/opt/go", "on_path": ["bin"] },
            { "path": "/opt/x", "on_path": [] },
        ],
        "cache_variables": ["GOMODCACHE", "GRADLE_USER_HOME"],
    }));
    assert_eq!(
        tools.folders,
        [
            ToolFolder {
                path: PathBuf::from("/opt/go"),
                on_path: vec!["bin".to_string()],
            },
            ToolFolder {
                path: PathBuf::from("/opt/x"),
                on_path: Vec::new(),
            },
        ]
    );
    assert_eq!(tools.cache_variables, ["GOMODCACHE", "GRADLE_USER_HOME"]);
}

#[test]
fn a_section_with_nothing_recorded_gives_no_tools() {
    assert_eq!(Tools::from_section(&json!(null)), Tools::default());
    assert_eq!(
        Tools::from_section(&json!({ "environment": "flake" })),
        Tools::default()
    );
}

/// Done when 1: a flake repository gets no readable folders, no cache
/// variables and the same PATH, whatever is recorded.
#[test]
fn a_flake_drops_every_recorded_tool() {
    let layout = Layout::new("flake");
    let tools = layout.tools(&["bin"], &["GOMODCACHE"]);
    let given = Flake.with_tools(&tools, &layout.machine()).unwrap();
    assert_eq!(given.name(), "flake");
    assert_eq!(given.footprint(), Flake.footprint());
    assert!(given.footprint().read_dirs.is_empty());
    assert!(given.footprint().cache_variables.is_empty());
    assert_eq!(
        given.tool_path(&layout.root, None),
        Flake.tool_path(&layout.root, None)
    );
}

/// A flake never refuses a folder either: it does not read them at all.
#[test]
fn a_flake_ignores_a_folder_the_host_would_refuse() {
    let layout = Layout::new("flake-refused");
    let tools = Tools {
        folders: vec![ToolFolder {
            path: layout.home.clone(),
            on_path: Vec::new(),
        }],
        cache_variables: Vec::new(),
    };
    assert!(Flake.with_tools(&tools, &layout.machine()).is_ok());
}

#[test]
fn the_host_shows_its_folders_and_names_its_cache_variables() {
    let layout = Layout::new("host");
    let given = Host
        .with_tools(&layout.tools(&["bin"], &["GOMODCACHE"]), &layout.machine())
        .unwrap();
    let footprint = given.footprint();
    assert_eq!(footprint.read_dirs, slice::from_ref(&layout.tools));
    assert_eq!(footprint.cache_variables, ["GOMODCACHE"]);
}

#[test]
fn the_host_puts_the_recorded_entries_first_on_the_path() {
    let layout = Layout::new("host-path");
    let given = Host
        .with_tools(&layout.tools(&["sbin", ".", "bin"], &[]), &layout.machine())
        .unwrap();
    let runner_path = env::var("PATH").unwrap_or_default();
    let expected = format!(
        "{}:{}:{}:{runner_path}",
        layout.tools.join("sbin").display(),
        layout.tools.display(),
        layout.tools.join("bin").display(),
    );
    assert_eq!(given.tool_path(&layout.root, None), Some(expected));
}

#[test]
fn the_host_adds_nothing_to_the_path_without_an_entry_on_it() {
    let layout = Layout::new("host-no-path");
    let given = Host
        .with_tools(&layout.tools(&[], &[]), &layout.machine())
        .unwrap();
    assert_eq!(given.tool_path(&layout.root, None), None);
    let bare = Host
        .with_tools(&Tools::default(), &layout.machine())
        .unwrap();
    assert_eq!(bare.tool_path(&layout.root, None), None);
    assert!(bare.footprint().read_dirs.is_empty());
}

#[test]
fn a_run_s_environment_is_the_recorded_one_given_its_tools() {
    let layout = Layout::new("of");
    let tools = layout.tools(&["bin"], &["GOMODCACHE"]);
    let host = environment::of(Some("host"), &layout.root, &tools, &layout.machine()).unwrap();
    assert_eq!(host.footprint().read_dirs, slice::from_ref(&layout.tools));
    let flake = environment::of(Some("flake"), &layout.root, &tools, &layout.machine()).unwrap();
    assert_eq!(flake.name(), "flake");
    assert!(flake.footprint().read_dirs.is_empty());
}

#[test]
fn a_refused_folder_fails_the_run_s_environment() {
    let layout = Layout::new("of-refused");
    let tools = Tools {
        folders: vec![ToolFolder {
            path: layout.home.clone(),
            on_path: Vec::new(),
        }],
        cache_variables: Vec::new(),
    };
    let error = environment::of(Some("host"), &layout.root, &tools, &layout.machine())
        .err()
        .expect("the home folder is refused");
    assert!(
        format!("{error:#}").contains("it is the home folder or holds it"),
        "{error:#}"
    );
}
