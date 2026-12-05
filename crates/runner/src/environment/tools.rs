//! What a repository records about the tools a run of it may use on this
//! machine: folders it may read, with the sub-folders that go on its PATH,
//! and the names of variables that each point at a folder of their own in
//! the repository's cache. The server sends only folders a person approved.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// A folder on the runner's machine a run may read.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolFolder {
    /// The folder, as recorded.
    pub path: PathBuf,
    /// Sub-folders of it that go on the run's PATH, in order; `.` is the
    /// folder itself.
    pub on_path: Vec<String>,
}

/// Everything a repository records about its tools.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tools {
    /// The folders a run may read.
    pub folders: Vec<ToolFolder>,
    /// Variables each set to a folder of its own in the repository's cache.
    pub cache_variables: Vec<String>,
}

/// What the runner knows of its machine, to refuse the folders no run may
/// read.
#[derive(Debug, Clone, Copy)]
pub struct Machine<'a> {
    /// The person's home, when the runner knows it.
    pub home: Option<&'a Path>,
    /// Hulahoop's data directory.
    pub data_dir: &'a Path,
}

impl Tools {
    /// The tools of the envelope's `repository` section; nothing when it
    /// records none.
    pub fn from_section(section: &Value) -> Tools {
        let folders = section["tool_folders"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|folder| {
                Some(ToolFolder {
                    path: PathBuf::from(folder["path"].as_str()?),
                    on_path: texts(&folder["on_path"]),
                })
            })
            .collect();
        Tools {
            folders,
            cache_variables: texts(&section["cache_variables"]),
        }
    }
}

/// The strings of a JSON array, nothing for anything else.
fn texts(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|text| text.as_str().map(str::to_string))
        .collect()
}
