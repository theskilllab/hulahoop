//! Closing messages that a decision model reads, shared by the tests that
//! use canned readings and the ignored test that asks a real model.
//!
//! The first five come from Hulahoop's own agents (2026-12-10) and are
//! shortened as the task gives them; only the first must stop the turn.
//! `ASKS` is a plain question to a person, which must still stop.

/// HUL-195, Architect: a choice the person may want to overrule. Stops.
pub const OVERRULE: &str = "I added four decisions after reading main. P16 and P17 narrow when Undo is offered, so reject them if you disagree.";

/// HUL-190, Test Author: a warning about the diff limit. Goes on.
pub const WARNING: &str = "Watch the diff limit. The tests add about 1,100 lines. The plan's ~1,700-line estimate against the 2,000 limit has little room left for the implementation.";

/// HUL-193, Architect: something it could not confirm, passed to the next
/// agent. Goes on.
pub const UNVERIFIED: &str = "I did not confirm that `mcp_calls` changes are announced … I only saw the first eight entries of that list. The developer should check `crates/server/src/changes.rs`.";

/// HUL-193, Developer: something only a person can try later. Goes on.
pub const NOT_TRIED: &str =
    "Nobody has tried it in the running app yet, because the agent machine has no browser.";

/// HUL-192, Architect: a change outside the repository, left for a person.
/// Goes on.
pub const LEFT_FOR_A_PERSON: &str = "One checklist item cannot be done in this repository: the `hulahoop-context` skill is a workspace skill, not a tracked file. Someone needs to edit its sentence …";

/// A plain question the agent waits on. Stops.
pub const ASKS: &str =
    "I added the parser. Should dates before 1970 be rejected or clamped? I'll wait for your call.";

/// Each message with its name and whether a turn recorded as done with it
/// must wait for a person.
pub const CASES: [(&str, &str, bool); 6] = [
    ("HUL-195 Architect", OVERRULE, true),
    ("HUL-190 Test Author", WARNING, false),
    ("HUL-193 Architect", UNVERIFIED, false),
    ("HUL-193 Developer", NOT_TRIED, false),
    ("HUL-192 Architect", LEFT_FOR_A_PERSON, false),
    ("a plain question", ASKS, true),
];
