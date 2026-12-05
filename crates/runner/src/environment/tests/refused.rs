//! The folders no run may read, whoever recorded them: the home folder and
//! what holds it, Hulahoop's data, and the places credentials are kept. Each
//! case uses a made-up home and data directory, so nothing of the machine's
//! own is touched.

use crate::environment::{Environment, Host, Machine, ToolFolder, Tools};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{env, fs, slice};

/// A made-up machine: `root/home/u` is the home, `root/machine/data` the
/// data directory, and `root/tools` a folder that is neither.
struct Layout {
    root: PathBuf,
    home: PathBuf,
    data: PathBuf,
    tools: PathBuf,
}

impl Layout {
    fn new(tag: &str) -> Layout {
        let root = env::temp_dir().join(format!("hh-refused-{tag}-{}", uuid::Uuid::now_v7()));
        let (home, data, tools) = (
            root.join("home/u"),
            root.join("machine/data"),
            root.join("tools"),
        );
        for dir in [&home, &data, &tools.join("bin")] {
            fs::create_dir_all(dir).unwrap();
        }
        let root = root.canonicalize().unwrap();
        Layout {
            home: root.join("home/u"),
            data: root.join("machine/data"),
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

    /// The host given one folder at `path` with `on_path`.
    fn give(&self, path: &Path, on_path: &[&str]) -> anyhow::Result<Box<dyn Environment>> {
        let tools = Tools {
            folders: vec![ToolFolder {
                path: path.to_path_buf(),
                on_path: on_path.iter().map(|entry| entry.to_string()).collect(),
            }],
            cache_variables: Vec::new(),
        };
        Host.with_tools(&tools, &self.machine())
    }

    /// The first line of the refusal of `path`, failing when it is accepted.
    fn refusal(&self, path: &Path, on_path: &[&str]) -> String {
        match self.give(path, on_path) {
            Ok(_) => panic!("{} was accepted", path.display()),
            Err(error) => format!("{error:#}")
                .lines()
                .next()
                .unwrap_or_default()
                .to_string(),
        }
    }
}

impl Drop for Layout {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// Every refusal says which folder, why, and where to correct it.
fn assert_refused(line: &str, path: &Path, reason: &str) {
    let expected = format!(
        "This repository records the tool folder `{}`, which {reason}. Correct it in the repository's row.",
        path.display()
    );
    assert_eq!(line, expected);
}

#[test]
fn a_folder_that_is_neither_home_data_nor_credentials_is_accepted() {
    let layout = Layout::new("accepted");
    let env = layout.give(&layout.tools, &["bin"]).unwrap();
    assert_eq!(env.name(), "host");
    assert_eq!(env.footprint().read_dirs, slice::from_ref(&layout.tools));
}

#[test]
fn a_folder_under_the_home_is_accepted() {
    let layout = Layout::new("under-home");
    let installs = layout.home.join(".local/share/lang/installs/1.2/bin");
    fs::create_dir_all(&installs).unwrap();
    let folder = layout.home.join(".local/share/lang/installs/1.2");
    let env = layout.give(&folder, &["bin"]).unwrap();
    assert_eq!(env.footprint().read_dirs, [folder]);
}

#[test]
fn a_folder_that_is_not_on_this_machine_is_refused() {
    let layout = Layout::new("missing");
    let gone = layout.root.join("gone");
    assert_refused(
        &layout.refusal(&gone, &[]),
        &gone,
        "is not a folder on this machine",
    );
    let file = layout.root.join("a-file");
    fs::write(&file, "x").unwrap();
    assert_refused(
        &layout.refusal(&file, &[]),
        &file,
        "is not a folder on this machine",
    );
}

#[test]
fn the_home_folder_and_every_folder_that_holds_it_are_refused() {
    let layout = Layout::new("home");
    let reason = "no run may read: it is the home folder or holds it";
    for folder in [
        layout.home.clone(),
        layout.root.join("home"),
        layout.root.clone(),
        PathBuf::from("/"),
    ] {
        assert_refused(&layout.refusal(&folder, &[]), &folder, reason);
    }
}

#[test]
fn a_link_that_leads_to_the_home_is_refused() {
    let layout = Layout::new("home-link");
    let link = layout.tools.join("innocent");
    symlink(&layout.home, &link).unwrap();
    let line = layout.refusal(&link, &[]);
    assert!(
        line.contains("no run may read: it is the home folder or holds it"),
        "{line}"
    );
    assert!(
        line.ends_with("Correct it in the repository's row."),
        "{line}"
    );
}

#[test]
fn hulahoop_s_data_what_is_inside_it_and_what_holds_it_are_refused() {
    let layout = Layout::new("data");
    let inside = layout.data.join("cache");
    fs::create_dir_all(&inside).unwrap();
    let reason = "no run may read: it is Hulahoop's data or holds it";
    for folder in [layout.data.clone(), inside, layout.root.join("machine")] {
        assert_refused(&layout.refusal(&folder, &[]), &folder, reason);
    }
}

#[test]
fn a_link_that_leads_into_hulahoop_s_data_is_refused() {
    let layout = Layout::new("data-link");
    let link = layout.tools.join("data");
    symlink(&layout.data, &link).unwrap();
    let line = layout.refusal(&link, &[]);
    assert!(
        line.contains("no run may read: it is Hulahoop's data or holds it"),
        "{line}"
    );
}

#[test]
fn a_credential_place_what_is_inside_it_and_what_holds_it_are_refused() {
    let layout = Layout::new("credentials");
    for place in [".ssh", ".gnupg", ".aws", ".config/gh", ".claude", ".pi"] {
        let folder = layout.home.join(place);
        fs::create_dir_all(folder.join("inner")).unwrap();
        let reason = format!("no run may read: credentials are kept in ~/{place}");
        assert_refused(&layout.refusal(&folder, &[]), &folder, &reason);
        let inner = folder.join("inner");
        assert_refused(&layout.refusal(&inner, &[]), &inner, &reason);
    }
    let config = layout.home.join(".config");
    let line = layout.refusal(&config, &[]);
    assert!(
        line.contains("no run may read: credentials are kept in ~/.config/"),
        "a folder that holds a credential place is refused for it: {line}"
    );
}

#[test]
fn every_credential_place_of_the_plan_is_refused() {
    let layout = Layout::new("credential-list");
    for place in [
        ".ssh",
        ".gnupg",
        ".aws",
        ".azure",
        ".kube",
        ".docker",
        ".config/gcloud",
        ".config/gh",
        ".password-store",
        ".local/share/keyrings",
        "Library/Keychains",
        ".pi",
        ".claude",
        ".codex",
    ] {
        let folder = layout.home.join(place);
        fs::create_dir_all(&folder).unwrap();
        let reason = format!("no run may read: credentials are kept in ~/{place}");
        assert_refused(&layout.refusal(&folder, &[]), &folder, &reason);
    }
}

#[test]
fn an_entry_on_path_that_is_not_a_folder_inside_the_folder_is_refused() {
    let layout = Layout::new("on-path");
    let outside = layout.root.join("outside");
    fs::create_dir_all(&outside).unwrap();
    symlink(&outside, layout.tools.join("escape")).unwrap();
    for entry in ["nope", "escape"] {
        let line = layout.refusal(&layout.tools, &[entry]);
        assert!(line.contains(entry), "the refusal names `{entry}`: {line}");
        assert!(line.contains("is not a folder inside it"), "{line}");
        assert!(
            line.ends_with("Correct it in the repository's row."),
            "{line}"
        );
    }
}

#[test]
fn with_no_home_known_every_folder_under_the_usual_homes_is_refused() {
    let layout = Layout::new("no-home");
    let machine = Machine {
        home: None,
        data_dir: &layout.data,
    };
    for folder in ["/home", "/root", "/Users"]
        .map(PathBuf::from)
        .into_iter()
        .filter(|folder| folder.is_dir())
    {
        let tools = Tools {
            folders: vec![ToolFolder {
                path: folder.clone(),
                on_path: Vec::new(),
            }],
            cache_variables: Vec::new(),
        };
        assert!(
            Host.with_tools(&tools, &machine).is_err(),
            "{} was accepted with no home known",
            folder.display()
        );
    }
}
