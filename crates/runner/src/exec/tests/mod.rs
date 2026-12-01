//! Tests of the executor, one file per subject.

use super::*;

mod agent_github_token;
mod checkout;
mod concurrent_runs;
mod hand_back;
mod handover;
mod lumi_auth;
mod plan_file;
mod reclaim;
mod remote;
mod scratch;
#[cfg(unix)]
mod stop;
mod write_memories;
mod write_skills;
