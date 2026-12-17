//! SeaORM migrations that exist only for these tests, and the migrators that
//! list them. Each test names the order it wants by picking a migrator.

use hulahoop_migration::sea_orm_migration::prelude::*;
use sea_orm::{DbBackend, Statement};

/// The names the tests look for in errors and in `seaql_migrations`.
pub const GOOD: &str = "m20990101_000001_good";
pub const FAILING: &str = "m20990101_000002_failing";
pub const DANGLING: &str = "m20990101_000003_dangling";
pub const REBUILD_SETUP: &str = "m20990101_000004_rebuild_setup";
pub const REBUILD: &str = "m20990101_000005_rebuild";

/// Creates one table; nothing can go wrong.
pub struct Good;

impl MigrationName for Good {
    fn name(&self) -> &str {
        GOOD
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Good {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("t_good")
                    .col(ColumnDef::new("id").uuid().not_null().primary_key())
                    .to_owned(),
            )
            .await
    }
}

/// Creates a table and then fails, so what it created must not stay.
pub struct Failing;

impl MigrationName for Failing {
    fn name(&self) -> &str {
        FAILING
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Failing {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("t_half_made")
                    .col(ColumnDef::new("id").uuid().not_null().primary_key())
                    .to_owned(),
            )
            .await?;
        Err(DbErr::Migration("this migration fails on purpose".into()))
    }
}

/// Leaves a child row whose parent does not exist. Foreign keys are off on
/// the migration connection, so only the check afterwards can see it.
pub struct Dangling;

impl MigrationName for Dangling {
    fn name(&self) -> &str {
        DANGLING
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Dangling {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Raw: test data, not a pattern for real migrations.
        manager
            .get_connection()
            .execute_unprepared(
                "create table t_parent (id integer primary key);
                 create table t_child (id integer primary key,
                     parent_id integer not null references t_parent (id));
                 insert into t_child (id, parent_id) values (1, 7);",
            )
            .await?;
        Ok(())
    }
}

/// A parent table with an index and a trigger, and children pointing at it,
/// as a released database could hold them before a rebuild.
pub struct RebuildSetup;

impl MigrationName for RebuildSetup {
    fn name(&self) -> &str {
        REBUILD_SETUP
    }
}

#[async_trait::async_trait]
impl MigrationTrait for RebuildSetup {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // Raw: test data, not a pattern for real migrations.
        manager
            .get_connection()
            .execute_unprepared(
                "create table shelves (id integer primary key, name text not null, updated integer);
                 create index shelves_by_name on shelves (name);
                 create trigger shelves_touch after update of name on shelves
                     begin update shelves set updated = 1 where id = new.id; end;
                 create table books (id integer primary key,
                     shelf_id integer not null references shelves (id) on delete cascade);
                 insert into shelves (id, name) values (1, 'one'), (2, 'two');
                 insert into books (id, shelf_id) values (10, 1), (11, 1), (12, 2);",
            )
            .await?;
        Ok(())
    }
}

/// The table rebuild the docs describe: `shelves.name` gains a default, which
/// SQLite cannot add in place. Quoted in docs/DATABASE.md.
pub struct Rebuild;

impl MigrationName for Rebuild {
    fn name(&self) -> &str {
        REBUILD
    }
}

#[async_trait::async_trait]
impl MigrationTrait for Rebuild {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        manager
            .create_table(
                Table::create()
                    .table("shelves_new")
                    .col(ColumnDef::new("id").big_integer().not_null().primary_key())
                    .col(ColumnDef::new("name").text().not_null().default("unnamed"))
                    .col(ColumnDef::new("updated").big_integer())
                    .to_owned(),
            )
            .await?;
        manager
            .exec_stmt(
                Query::insert()
                    .into_table("shelves_new")
                    .columns(["id", "name", "updated"])
                    .select_from(
                        Query::select()
                            .columns(["id", "name", "updated"])
                            .from("shelves")
                            .to_owned(),
                    )
                    .map_err(|error| DbErr::Migration(error.to_string()))?
                    .to_owned(),
            )
            .await?;
        manager
            .drop_table(Table::drop().table("shelves").to_owned())
            .await?;
        manager
            .rename_table(Table::rename().table("shelves_new", "shelves").to_owned())
            .await?;
        manager
            .create_index(
                Index::create()
                    .name("shelves_by_name")
                    .table("shelves")
                    .col("name")
                    .to_owned(),
            )
            .await?;
        // Raw: the DSL has no statement for a trigger.
        manager
            .get_connection()
            .execute_unprepared(
                "create trigger shelves_touch after update of name on shelves
                     begin update shelves set updated = 1 where id = new.id; end;",
            )
            .await?;
        refuse_when_foreign_keys_are_on(manager).await
    }
}

/// The rebuild is only safe while foreign keys are off: with them on,
/// dropping `shelves` would cascade into `books`. Fails the migration if
/// `run` handed it a connection that enforces them.
async fn refuse_when_foreign_keys_are_on(manager: &SchemaManager<'_>) -> Result<(), DbErr> {
    let row = manager
        .get_connection()
        .query_one_raw(Statement::from_string(
            DbBackend::Sqlite,
            "pragma foreign_keys",
        ))
        .await?
        .ok_or_else(|| DbErr::Migration("pragma foreign_keys gave no row".into()))?;
    let enforced: i64 = row.try_get_by_index(0)?;
    if enforced != 0 {
        return Err(DbErr::Migration(format!(
            "pragma foreign_keys is {enforced} inside a migration"
        )));
    }
    Ok(())
}

/// `Good` alone.
pub struct GoodOnly;

#[async_trait::async_trait]
impl MigratorTrait for GoodOnly {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(Good)]
    }
}

/// `Good`, then `Failing`.
pub struct GoodThenFailing;

#[async_trait::async_trait]
impl MigratorTrait for GoodThenFailing {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(Good), Box::new(Failing)]
    }
}

/// `Dangling` alone.
pub struct LeavesDangling;

#[async_trait::async_trait]
impl MigratorTrait for LeavesDangling {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(Dangling)]
    }
}

/// The rows to rebuild, without the rebuild.
pub struct BeforeRebuild;

#[async_trait::async_trait]
impl MigratorTrait for BeforeRebuild {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(RebuildSetup)]
    }
}

/// The rows, then the rebuild.
pub struct WithRebuild;

#[async_trait::async_trait]
impl MigratorTrait for WithRebuild {
    fn migrations() -> Vec<Box<dyn MigrationTrait>> {
        vec![Box::new(RebuildSetup), Box::new(Rebuild)]
    }
}
