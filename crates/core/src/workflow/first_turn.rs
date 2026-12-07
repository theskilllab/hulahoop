//! Who the workflow document gives the first turn to: the agent a new
//! repository's onboarding run borrows its harness, model and login from.

use crate::IssueStatus;

use super::{is_any, is_nobody, is_person, strip_reason, StatusSection, Workflow};

/// Who the document gives the first turn of a status to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FirstTurn {
    /// The agent of this name, as written (no `@`, no reason).
    Agent(String),
    /// `any`: no one agent.
    Any,
}

/// The first agent token of a `Users:` value, or None when it names only
/// people or nobody.
pub(super) fn in_users_line(value: &str) -> Option<FirstTurn> {
    value
        .split([',', ';'])
        .map(|token| strip_reason(token.trim().trim_start_matches('@').trim()))
        .filter(|token| !token.is_empty() && !is_nobody(token) && !is_person(token))
        .map(|token| {
            if is_any(token) {
                FirstTurn::Any
            } else {
                FirstTurn::Agent(token.to_string())
            }
        })
        .next()
}

impl Workflow {
    /// The first turn of the first status that gives one to an agent, with
    /// its section. Blocked and terminal statuses are skipped.
    pub fn first_turn(&self) -> Option<(&StatusSection, &FirstTurn)> {
        self.sections
            .iter()
            .filter(|section| starts_work(section.status))
            .find_map(|section| section.first_turn.as_ref().map(|turn| (section, turn)))
    }

    /// Every agent name the document gives, in document order.
    pub fn named_agents(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for name in self.sections.iter().flat_map(|section| &section.agents) {
            if !names.contains(&name.as_str()) {
                names.push(name);
            }
        }
        names
    }
}

/// Blocked waits on an answer and a terminal status ends the work, so neither
/// starts anything whoever it names.
fn starts_work(status: IssueStatus) -> bool {
    status != IssueStatus::Blocked && !status.is_terminal()
}

#[cfg(test)]
mod tests;
