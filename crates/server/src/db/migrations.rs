//! The server's one migrator.

use sqlx::migrate::Migrator;

/// The embedded migrations, as every caller in the server runs them.
pub fn migrations() -> Migrator {
    sqlx::migrate!("./migrations")
}

#[cfg(test)]
mod tests;
