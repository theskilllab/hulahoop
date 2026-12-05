//! The environments a repository can record, named the same way by the server,
//! which lists them for a person, and the runner, which implements them.

/// An environment a repository can record, as both sides name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EnvironmentKind {
    /// The name stored on the repository and sent to the runner.
    pub name: &'static str,
    /// How the environment is shown to a person.
    pub label: &'static str,
    /// Whether a repository in this environment records tool folders and
    /// cache variables for its runs. The one place that says which does.
    pub records_tools: bool,
}

/// A repository whose tools come from its nix flake.
pub const FLAKE: EnvironmentKind = EnvironmentKind {
    name: "flake",
    label: "nix flake",
    records_tools: false,
};

/// The tools already on the machine.
pub const HOST: EnvironmentKind = EnvironmentKind {
    name: "host",
    label: "host tools",
    records_tools: true,
};

const KINDS: [EnvironmentKind; 2] = [FLAKE, HOST];

/// Every kind, in the order detection tries them.
pub fn kinds() -> &'static [EnvironmentKind] {
    &KINDS
}

/// The kind with that name.
pub fn kind(name: &str) -> Option<&'static EnvironmentKind> {
    KINDS.iter().find(|kind| kind.name == name)
}
