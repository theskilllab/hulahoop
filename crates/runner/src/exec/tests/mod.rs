//! Tests of the executor, one file per subject.

use super::*;
// Functions the executor itself does not call by name, but the tests do.
use super::{jobs::*, lumi::*, turn::*};

mod agent_github_token;
mod checkout;
mod concurrent_runs;
mod fetch_history;
mod first_commit;
mod first_words;
mod hand_back;
mod handover;
mod login_sync;
mod lumi_auth;
mod lumi_reply;
mod lumi_tools;
mod memory_guard;
mod own_files;
mod plan_file;
mod prepared;
mod pull_text;
mod reclaim;
mod recorded_commands;
mod refused_report;
mod remote;
mod room;
mod scratch;
mod second_try;
mod setup_failure;
#[cfg(unix)]
mod stop;
#[cfg(unix)]
mod stop_kinds;
mod tool_folders;
mod unread_ending;
mod watch_checks;
mod write_memories;
mod write_skills;
