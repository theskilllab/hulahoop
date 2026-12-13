//! A grandchild in a session of its own, made with the system call so the
//! tests need no `setsid` program on the path.

use std::process::Command;

/// Makes `agent` start `sh -c script` as a child of its own, in a new
/// session, before the agent's own program begins.
pub fn in_own_session(agent: &mut Command, script: &str) {
    let _ = (agent, script);
    todo!("fork in pre_exec; the child calls setsid(2) and execs sh -c script")
}
