//! The parts of `Mutation`, one per subject. `gql.rs` merges them into the root.

mod agents;
mod artifacts;
mod connections;
mod cost;
mod projects;
mod pull_requests;
mod repositories;
mod skills;
mod workspaces;

pub(super) use agents::AgentMutations;
pub(super) use artifacts::ArtifactMutations;
pub(super) use connections::ConnectionMutations;
pub(super) use cost::CostMutations;
pub(super) use projects::ProjectMutations;
pub(super) use pull_requests::PullRequestMutations;
pub(super) use repositories::remote_url_to_clone;
pub(super) use repositories::RepositoryMutations;
pub(super) use skills::SkillMutations;
pub(super) use workspaces::WorkspaceMutations;
