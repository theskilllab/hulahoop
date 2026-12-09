//! A parent task's status follows from its sub-tasks. The server derives it
//! after every change that can alter it (`follow.rs`), and a person's move of
//! a parent moves its sub-tasks instead (`moves.rs`). A parent never runs,
//! except the planning turn `plan_again` starts.

mod derive;
mod follow;
mod moves;

pub(crate) use follow::blocked_on_its_own;
pub(crate) use moves::not_by_hand;
pub use moves::ParentMove;

#[cfg(test)]
mod tests;
