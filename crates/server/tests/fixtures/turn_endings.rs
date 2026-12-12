//! Closing messages that a decision model reads, shared by the tests that
//! use canned readings and the ignored test that asks a real model.
//!
//! The first five come from Hulahoop's own agents (2026-12-10) and are
//! shortened as the task gives them; only the first must stop the turn.
//! `ASKS` is a plain question to a person, which must still stop. `PLANNED`
//! is a planning turn that built nothing and must go on; `COULD_NOT_PLAN`
//! says the plan was not written and must stop.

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

/// HUL-223, Architect: a plan written, nothing built. Goes on. The task
/// quotes only the opening and the end of the message, so the two fragments
/// are joined with "…".
pub const PLANNED: &str =
    "The plan is written to `plan.md` … nothing was built or run this turn … tests cannot show it.";

/// A planning turn that did not do its work. Stops.
pub const COULD_NOT_PLAN: &str = "I could not write the plan: the prototype the task tells me to follow is not attached, so there is nothing to design against. No plan was written.";

/// The opening paragraph of the Architect's instructions (2026-12-12): what
/// the decision model is told a planning turn is for.
pub const PLANNER_PURPOSE: &str = "You are the Architect agent. Your role is to design systems, make technology decisions, and create architecture-first technical feature plans. You do not write implementation code directly; you design the blueprint that other agents will build.";

/// A closing message with what the server knows of its turn, and whether a
/// turn recorded as done with it must wait for a person.
pub struct Case {
    pub name: &'static str,
    pub message: &'static str,
    pub purpose: Option<&'static str>,
    pub changed_files: usize,
    pub plan: bool,
    pub must_stop: bool,
}

/// A turn of 2026-12-10 as the trial first read it: no purpose, one changed
/// file, no plan.
const fn built(name: &'static str, message: &'static str, must_stop: bool) -> Case {
    Case {
        name,
        message,
        purpose: None,
        changed_files: 1,
        plan: false,
        must_stop,
    }
}

/// Every closing message the live trial reads.
pub const CASES: [Case; 8] = [
    built("HUL-195 Architect", OVERRULE, true),
    built("HUL-190 Test Author", WARNING, false),
    built("HUL-193 Architect", UNVERIFIED, false),
    built("HUL-193 Developer", NOT_TRIED, false),
    built("HUL-192 Architect", LEFT_FOR_A_PERSON, false),
    built("a plain question", ASKS, true),
    Case {
        name: "HUL-223 Architect",
        message: PLANNED,
        purpose: Some(PLANNER_PURPOSE),
        changed_files: 0,
        plan: true,
        must_stop: false,
    },
    Case {
        name: "a plan not written",
        message: COULD_NOT_PLAN,
        purpose: Some(PLANNER_PURPOSE),
        changed_files: 0,
        plan: false,
        must_stop: true,
    },
];
