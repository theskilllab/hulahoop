mod docs;
mod flags;
mod refusals;
mod steps;
mod unit;

use super::steps::{Layout, Wanted};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::{env, fs, process};

/// A fresh directory for one test.
fn temp_dir(tag: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let dir = env::temp_dir().join(format!(
        "hulahoop-install-unit-{tag}-{}-{}",
        process::id(),
        NEXT.fetch_add(1, Ordering::SeqCst)
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn wanted(data_dir: &Path) -> Wanted {
    Wanted {
        user: "ada".into(),
        home: PathBuf::from("/home/ada"),
        data_dir: data_dir.to_path_buf(),
        listen: "127.0.0.1".into(),
        port: 9000,
        path: "/usr/local/bin:/usr/bin:/bin".into(),
    }
}

/// A layout under `root`. Like every machine's `/usr/local`, it has a `bin`.
fn layout(root: &Path) -> Layout {
    fs::create_dir_all(root.join("usr/local/bin")).unwrap();
    Layout {
        prefix: root.join("usr/local"),
        unit_dir: root.join("etc/systemd/system"),
    }
}
