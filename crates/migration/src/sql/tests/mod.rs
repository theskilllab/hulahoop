//! Done-when 5: `crates/server/migrations` is closed. A merged SQL migration
//! is never edited, and a new change is a SeaORM migration in this crate.
//!
//! The pins below are what main held when the folder closed. They never move
//! again.

use super::sql;
use sha2::{Digest, Sha256};
use std::fs;
use std::path::Path;

/// How many SQL migrations there are.
const COUNT: usize = 89;
/// The newest SQL migration's version.
const NEWEST: i64 = 90;
/// SHA-256 over `"{version}:{checksum as hex}\n"` for every SQL migration in
/// order, so an edited file is caught as surely as an added one.
const DIGEST: &str = "527cc25500890ca2514d60d6bee0a4bdaa28eea6d6fd0aabbd5f770996571e17";

/// What the failure says, so whoever added a file knows where it goes now.
const CLOSED: &str = "crates/server/migrations is closed: a merged SQL migration is never \
    edited and no file is added. A new migration is a SeaORM migration in \
    crates/migration/src (docs/DATABASE.md, \"Adding a migration\").";

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

#[test]
fn the_embedded_sql_migrations_are_the_closed_set() {
    let migrator = sql();
    let mut hasher = Sha256::new();
    for migration in migrator.iter() {
        hasher.update(format!(
            "{}:{}\n",
            migration.version,
            hex(&migration.checksum)
        ));
    }
    let newest = migrator.iter().map(|migration| migration.version).max();

    assert_eq!(migrator.iter().count(), COUNT, "{CLOSED}");
    assert_eq!(newest, Some(NEWEST), "{CLOSED}");
    assert_eq!(hex(&hasher.finalize()), DIGEST, "{CLOSED}");
}

/// A file sqlx would skip (a wrong name, another extension) is caught too.
#[test]
fn the_sql_migrations_folder_holds_nothing_else() {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("../server/migrations");
    let names: Vec<String> = fs::read_dir(&folder)
        .unwrap_or_else(|e| panic!("cannot list {}: {e}", folder.display()))
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let newest = names
        .iter()
        .filter_map(|name| name.split('_').next()?.parse::<i64>().ok())
        .max();

    assert_eq!(names.len(), COUNT, "{CLOSED}\nfound: {names:?}");
    assert!(
        names.iter().all(|name| name.ends_with(".sql")),
        "{CLOSED}\nfound: {names:?}"
    );
    assert_eq!(newest, Some(NEWEST), "{CLOSED}");
}
