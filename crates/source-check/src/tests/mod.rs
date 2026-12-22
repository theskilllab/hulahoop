mod judge;
mod known;
mod measure;
mod repository;
mod walk;

use std::path::{Path, PathBuf};
use std::{env, fs, process};

/// A scratch directory tree, removed when the test ends.
pub struct Tree {
    root: PathBuf,
}

impl Tree {
    /// An empty tree named after the process and the test.
    pub fn new(test: &str) -> Tree {
        let root = env::temp_dir().join(format!("hulahoop-source-check-{}-{test}", process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Tree { root }
    }

    /// Writes `text` at `path`, relative to the root, making its directories.
    pub fn file(&self, path: &str, text: &str) {
        let full = self.root.join(path);
        fs::create_dir_all(full.parent().unwrap()).unwrap();
        fs::write(full, text).unwrap();
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

/// A file of `n` lines of code and nothing else.
pub fn code(n: usize) -> String {
    "let x = 1;\n".repeat(n)
}
