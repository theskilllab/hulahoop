//! The server's one migrator.

use sqlx::migrate::Migrator;

/// The embedded migrations, every one run inside a transaction.
///
/// Migrations 0006, 0008 and 0023 start with `-- no-transaction`. sqlx 0.8
/// ignored that on SQLite; 0.9 honours it, and their closing
/// `PRAGMA foreign_keys = ON` would then hold for the rest of `migrate`'s run,
/// so later table rebuilds would cascade into their children. The files are
/// merged and cannot change, so the flag is cleared here instead.
pub fn migrations() -> Migrator {
    let mut migrator = sqlx::migrate!("./migrations");
    for migration in migrator.migrations.to_mut() {
        migration.no_tx = false;
    }
    migrator
}

#[cfg(test)]
mod tests;
