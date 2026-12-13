//! A grandchild in a session of its own, made with the system call so the
//! tests need no `setsid` program on the path.

use std::ffi::CString;
use std::io::Error;
use std::os::unix::process::CommandExt;
use std::process::Command;
use std::ptr;

use nix::libc;
use nix::unistd::{self, ForkResult};

/// Makes `agent` start `sh -c script` as a child of its own, in a new
/// session, before the agent's own program begins.
pub fn in_own_session(agent: &mut Command, script: &str) {
    let shell = CString::new("sh").expect("no NUL in a literal");
    let flag = CString::new("-c").expect("no NUL in a literal");
    let script = CString::new(script).expect("a test script has no NUL");
    // SAFETY: between fork and exec the closure calls only fork, setsid,
    // execvp and _exit, all async-signal-safe; the strings were allocated
    // before the agent's fork and the argument array lives on the stack.
    // The build always execs or exits, so it never returns into std: it holds
    // a copy of std's close-on-exec error pipe, which `spawn` waits on.
    unsafe {
        agent.pre_exec(move || match unistd::fork().map_err(Error::from)? {
            ForkResult::Parent { .. } => Ok(()),
            ForkResult::Child => {
                let _ = unistd::setsid();
                let argv = [shell.as_ptr(), flag.as_ptr(), script.as_ptr(), ptr::null()];
                libc::execvp(shell.as_ptr(), argv.as_ptr());
                libc::_exit(127)
            }
        });
    }
}
