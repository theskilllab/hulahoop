//! Database access, one module per domain. Resolvers, the runner API, the MCP
//! tools and the workflow engine call these instead of writing SQL.

pub mod agents;
pub mod comments;
pub mod memories;
pub mod milestones;
pub mod projects;
pub mod repos;
pub mod skills;
pub mod workspaces;

pub use agents::AgentService;
pub use comments::CommentService;
pub use memories::MemoryService;
pub use milestones::MilestoneService;
pub use projects::ProjectService;
pub use repos::RepoService;
pub use skills::SkillService;
pub use workspaces::WorkspaceService;
