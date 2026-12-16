//! `ask_for_build_room` is offered to every run, and its description says
//! when to call it: the run contract is not the only place an agent learns.

use crate::mcp::tools::{find, Kind};

#[test]
fn every_run_is_offered_the_build_room_tool_and_told_when_to_call_it() {
    let tool = find(Kind::Run, "ask_for_build_room", false).expect("offered to a run");
    assert!(tool.about.contains("build"), "{}", tool.about);
    assert!(tool.about.contains("waiting"), "{}", tool.about);
    assert!(tool.params.is_empty());
    assert!(find(Kind::Person, "ask_for_build_room", false).is_none());
}
