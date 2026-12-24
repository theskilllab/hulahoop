//! The parts of `Query`, one per subject. `gql.rs` merges them into the root.

mod people;
mod pull_requests;
mod releases;
mod runs;
mod setup;
mod tasks;

pub(super) use people::PeopleQueries;
pub(super) use pull_requests::PullRequestQueries;
pub(super) use releases::ReleaseQueries;
pub(super) use runs::RunQueries;
pub(super) use setup::SetupQueries;
pub(super) use tasks::TaskQueries;
