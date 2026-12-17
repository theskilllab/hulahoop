//! The SQL migrations: history, closed to new files.

use sqlx::migrate::Migrator;

/// The embedded SQL migrations, every one run inside a transaction.
///
/// Migrations 0006, 0008 and 0023 start with `-- no-transaction`. sqlx 0.8
/// ignored that on SQLite; 0.9 honours it, and their closing
/// `PRAGMA foreign_keys = ON` would then hold for the rest of the run, so
/// later table rebuilds would cascade into their children. The files are
/// merged and cannot change, so the flag is cleared here instead.
pub fn sql() -> Migrator {
    let mut migrator = sqlx::migrate!("../server/migrations");
    for migration in migrator.migrations.to_mut() {
        migration.no_tx = false;
    }
    migrator
}

#[cfg(test)]
mod tests;
