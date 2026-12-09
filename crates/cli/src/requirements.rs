//! What `doctor` asks the machine for: the programs Hulahoop always runs,
//! those of each environment some repository uses, and the CLI of each
//! harness an agent or Lumi uses.

use crate::prerequisites;
use hulahoop_core::Adapter;
use hulahoop_runner::environment::{self, Environment, Requirement};
use hulahoop_server::db::Db;
use hulahoop_server::services::{AgentService, RepoService, WorkspaceService};
use std::path::Path;
use std::process::Command;

/// Programs every install needs, whatever its repositories use.
const ALWAYS: [Requirement; 1] = [Requirement {
    program: "jj",
    version_args: &["--version"],
    why: "Hulahoop runs work in jj workspaces",
}];

/// Each harness with the CLI it runs. A CLI is needed only when an agent or
/// Lumi uses its harness, so a machine whose agents are all on one harness
/// is not asked for the other.
const HARNESSES: [(Adapter, Requirement); 2] = [
    (
        Adapter::Pi,
        Requirement {
            program: "pi",
            version_args: &["--version"],
            why: "an agent adapter needs its CLI",
        },
    ),
    (
        Adapter::ClaudeCode,
        Requirement {
            program: "claude",
            version_args: &["--version"],
            why: "an agent adapter needs its CLI",
        },
    ),
];

/// One program to probe, and whether its absence fails `doctor`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Probe {
    /// The program and how to ask for its version.
    pub requirement: Requirement,
    /// False for a harness CLI nothing uses: it is still probed and
    /// reported, but missing it is not a failure.
    pub needed: bool,
}

/// What probing found.
pub struct Report {
    /// False when a needed program is missing or failed.
    pub ok: bool,
    /// The programs that answered with a version.
    pub installed: Vec<&'static str>,
}

/// The programs to probe on this machine, in the order they are reported:
/// those of the environments the database in `data_dir` records, then the
/// ones every install needs, then the harness CLIs.
pub async fn probes(data_dir: &Path) -> anyhow::Result<Vec<Probe>> {
    let in_use = InUse::read(data_dir).await?;
    let mut probes: Vec<Probe> = Vec::new();
    for env in &in_use.environments {
        for requirement in env.requirements() {
            if !probes.iter().any(|probe| probe.requirement == *requirement) {
                probes.push(Probe {
                    requirement: *requirement,
                    needed: true,
                });
            }
        }
    }
    probes.extend(ALWAYS.map(|requirement| Probe {
        requirement,
        needed: true,
    }));
    probes.extend(HARNESSES.map(|(adapter, requirement)| Probe {
        requirement,
        needed: in_use.needs(adapter),
    }));
    Ok(probes)
}

/// Runs each probe and prints its line. A program that is not needed and
/// did not answer is a `skip`, which leaves the verdict alone.
pub fn report(probes: &[Probe]) -> Report {
    let mut report = Report {
        ok: true,
        installed: Vec::new(),
    };
    for probe in probes {
        let name = probe.requirement.program;
        let output = Command::new(name)
            .args(probe.requirement.version_args)
            .output();
        match output {
            Ok(output) if output.status.success() => {
                let text = String::from_utf8_lossy(&output.stdout)
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .to_string();
                println!("ok    {name:<8} {text}");
                report.installed.push(name);
            }
            _ if !probe.needed => println!("skip  {name:<8} not installed; no agent uses it"),
            Ok(output) => {
                report.ok = false;
                println!("fail  {name:<8} exited with {}", output.status);
            }
            Err(_) => {
                report.ok = false;
                println!("fail  {name:<8} missing — {}", probe.requirement.why);
            }
        }
    }
    if cfg!(target_os = "linux") && !prerequisites::doctor::report() {
        report.ok = false;
    }
    report
}

/// What the database in a data directory says is in use.
struct InUse {
    environments: Vec<&'static dyn Environment>,
    /// Harness names agents run on and Lumi answers with. `None` when the
    /// database is too old to tell, so every harness counts as used.
    harnesses: Option<Vec<String>>,
}

impl InUse {
    /// No database: nothing is in use.
    async fn read(data_dir: &Path) -> anyhow::Result<InUse> {
        let Some(db) = Db::open_read_only(data_dir).await? else {
            return Ok(InUse {
                environments: Vec::new(),
                harnesses: Some(Vec::new()),
            });
        };
        let found = Self::query(&db).await;
        db.pool.close().await;
        found
    }

    async fn query(db: &Db) -> anyhow::Result<InUse> {
        let environments = RepoService::new(db).environments_in_use().await?;
        let adapters = AgentService::new(db).adapters_in_use().await?;
        let lumi = WorkspaceService::new(db).lumi_harnesses_in_use().await?;
        Ok(InUse {
            environments: named_environments(environments),
            harnesses: lumi.map(|lumi| adapters.into_iter().chain(lumi).collect()),
        })
    }

    fn needs(&self, adapter: Adapter) -> bool {
        self.harnesses
            .as_ref()
            .is_none_or(|names| names.iter().any(|name| name == adapter.as_str()))
    }
}

/// The environments some repository records. A database from before
/// environments were recorded (`None`): every one, as before, because
/// nothing tells which its repositories need. A name this binary does not
/// know is left out: it has nothing to ask for it.
fn named_environments(names: Option<Vec<String>>) -> Vec<&'static dyn Environment> {
    match names {
        None => environment::all().to_vec(),
        Some(names) => names
            .iter()
            .filter_map(|name| environment::named(name))
            .collect(),
    }
}
