//! The parts of `Mutation`, one per subject. `gql.rs` merges them into the root.

mod agents;
mod artifacts;
mod connections;
mod cost;
mod people;
mod projects;
mod proposals;
mod pull_requests;
mod releases;
mod repositories;
mod routines;
mod skills;
mod tasks;
mod turns;
mod workspaces;

pub(super) use agents::AgentMutations;
pub(super) use artifacts::ArtifactMutations;
pub(super) use connections::ConnectionMutations;
pub(super) use cost::CostMutations;
pub(super) use people::PeopleMutations;
pub(super) use projects::ProjectMutations;
pub(super) use proposals::ProposalMutations;
pub(super) use pull_requests::PullRequestMutations;
pub(super) use releases::ReleaseMutations;
pub(super) use repositories::remote_url_to_clone;
pub(super) use repositories::RepositoryMutations;
pub(super) use routines::RoutineMutations;
pub(super) use skills::SkillMutations;
pub(super) use tasks::TaskMutations;
pub(super) use turns::TurnMutations;
pub(super) use workspaces::WorkspaceMutations;
