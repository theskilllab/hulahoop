//! The SQL migrations, kept under their old name: tests and the template
//! read them as `db::migrations()`. They live in `hulahoop-migration`,
//! which owns the order of both kinds.

pub use hulahoop_migration::sql as migrations;

#[cfg(test)]
mod tests;
