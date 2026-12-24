//! The parts of `Mutation`, one per subject. `gql.rs` merges them into the root.

mod cost;
mod projects;
mod pull_requests;
mod repositories;

pub(super) use cost::CostMutations;
pub(super) use projects::ProjectMutations;
pub(super) use pull_requests::PullRequestMutations;
pub(super) use repositories::remote_url_to_clone;
pub(super) use repositories::RepositoryMutations;
