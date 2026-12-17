//! Writes the entity crate's sources: builds an empty database from the
//! migrations, then has `sea-orm-cli` describe every table of it.
//!
//! `just entity` runs this into `crates/entity/src`; `just entity-check` runs
//! it into a scratch folder and compares.

use anyhow::{anyhow, bail, Context, Result};
use clap::Parser;
use sea_orm_cli::{run_generate_command, Cli, Commands};
use sqlx::migrate::Migrator;
use sqlx::sqlite::{SqliteConnectOptions, SqlitePoolOptions};
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::{env, fs};

/// The full-text index of memories and its shadow tables: virtual tables the
/// tool cannot describe and nothing queries as rows. sqlx's own
/// `_sqlx_migrations` is skipped by the tool, as every name starting with `_`.
const IGNORED_TABLES: &str =
    "memories_fts,memories_fts_data,memories_fts_idx,memories_fts_docsize,memories_fts_config";

#[tokio::main]
async fn main() -> Result<()> {
    let Some(out) = env::args().nth(1) else {
        bail!("usage: hulahoop-entity-gen <output directory>");
    };
    let out = PathBuf::from(out);
    let scratch = env::temp_dir().join(format!("hulahoop-entity-gen-{}", process::id()));
    fs::create_dir_all(&scratch)?;
    let result = generate(&scratch.join("schema.sqlite"), &out).await;
    let _ = fs::remove_dir_all(&scratch);
    result
}

async fn generate(database: &Path, out: &Path) -> Result<()> {
    migrate(database).await?;
    let url = format!("sqlite://{}", database.display());
    let out_dir = out.to_str().context("the output directory is not UTF-8")?;
    let cli = Cli::parse_from([
        "sea-orm-cli",
        "generate",
        "entity",
        "--database-url",
        &url,
        "--output-dir",
        out_dir,
        "--lib",
        "--entity-format",
        "compact",
        "--with-serde",
        "none",
        "--date-time-crate",
        "chrono",
        "--ignore-tables",
        IGNORED_TABLES,
    ]);
    let Commands::Generate { command } = cli.command else {
        unreachable!("the arguments above name the generate command");
    };
    run_generate_command(command, false)
        .await
        .map_err(|error| anyhow!("sea-orm-cli: {error}"))?;
    format(out)
}

/// The server's migrations, run as `db::migrations()` runs them: every one in
/// a transaction, foreign keys off. That function is not called because the
/// server depends on the entity crate this writes, and a stale one must not
/// stop the generator from building. SeaORM migrations join here when they
/// exist.
async fn migrate(database: &Path) -> Result<()> {
    let options = SqliteConnectOptions::new()
        .filename(database)
        .create_if_missing(true)
        .foreign_keys(false);
    let pool = SqlitePoolOptions::new()
        .max_connections(1)
        .connect_with(options)
        .await
        .context("creating the scratch database")?;
    let mut migrator: Migrator = sqlx::migrate!("../server/migrations");
    for migration in migrator.migrations.to_mut() {
        migration.no_tx = false;
    }
    migrator
        .run(&pool)
        .await
        .context("running the migrations")?;
    pool.close().await;
    Ok(())
}

/// The tool formats with `rustfmt`'s own default edition; formatting again
/// as the workspace's edition makes the output what `cargo fmt` keeps.
fn format(out: &Path) -> Result<()> {
    let mut files: Vec<PathBuf> = fs::read_dir(out)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?;
    files.retain(|path| path.extension().is_some_and(|ext| ext == "rs"));
    let status = Command::new("rustfmt")
        .args(["--edition", "2021"])
        .args(&files)
        .status()
        .context("running rustfmt")?;
    if !status.success() {
        bail!("rustfmt failed on the generated files");
    }
    Ok(())
}
