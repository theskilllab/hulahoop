//! Hashes the migrations' sources for the tests' migrated copy of the
//! database: a SeaORM migration has no checksum, so an edit to one that has
//! not merged must still give the tests a new copy.

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::{fs, io};

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=src");
    // `sqlx::migrate!` does not notice a new file on its own.
    println!("cargo:rerun-if-changed=../server/migrations");
    let mut files = Vec::new();
    collect(Path::new("src"), &mut files)?;
    files.sort();
    let mut hasher = DefaultHasher::new();
    for file in &files {
        file.hash(&mut hasher);
        fs::read(file)?.hash(&mut hasher);
    }
    println!(
        "cargo:rustc-env=HULAHOOP_MIGRATION_SOURCES={:016x}",
        hasher.finish()
    );
    Ok(())
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        if path.is_dir() {
            collect(&path, files)?;
        } else {
            files.push(path);
        }
    }
    Ok(())
}
