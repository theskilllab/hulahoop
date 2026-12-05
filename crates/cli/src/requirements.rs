//! What `doctor` asks the machine for: the programs Hulahoop always runs, and
//! those of each environment some repository uses.

use hulahoop_runner::environment::{self, Environment, Requirement};
use hulahoop_server::db::Db;
use hulahoop_server::services::RepoService;
use std::path::Path;

/// Programs every install needs, whatever its repositories use.
const ALWAYS: [Requirement; 3] = [
    Requirement {
        program: "jj",
        version_args: &["--version"],
        why: "Hulahoop runs work in jj workspaces",
    },
    Requirement {
        program: "pi",
        version_args: &["--version"],
        why: "an agent adapter needs its CLI",
    },
    Requirement {
        program: "claude",
        version_args: &["--version"],
        why: "an agent adapter needs its CLI",
    },
];

/// The programs to probe on this machine, in the order they are reported:
/// those of the environments the database in `data_dir` records, then the
/// ones every install needs.
pub async fn probes(data_dir: &Path) -> anyhow::Result<Vec<Requirement>> {
    let mut probes: Vec<Requirement> = Vec::new();
    for env in environments_in_use(data_dir).await? {
        for requirement in env.requirements() {
            if !probes.contains(requirement) {
                probes.push(*requirement);
            }
        }
    }
    probes.extend(ALWAYS);
    Ok(probes)
}

/// The environments some repository records. No database: none. A database
/// from before environments were recorded: every one, as before, because
/// nothing tells which its repositories need. A name this binary does not
/// know is left out: it has nothing to ask for it.
async fn environments_in_use(data_dir: &Path) -> anyhow::Result<Vec<&'static dyn Environment>> {
    let Some(db) = Db::open_read_only(data_dir).await? else {
        return Ok(Vec::new());
    };
    let names = RepoService::new(&db).environments_in_use().await;
    db.pool.close().await;
    Ok(match names? {
        None => environment::all().to_vec(),
        Some(names) => names
            .iter()
            .filter_map(|name| environment::named(name))
            .collect(),
    })
}
