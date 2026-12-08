//! The `git` and `sandbox` lines of `hulahoop doctor`, with the reasons the
//! install gives. Doctor only reports; it changes nothing.

use super::explain::{what, why};
use super::look::{look, Places};
use super::{Need, Sandbox};
use std::env;
use std::path::PathBuf;

/// Where doctor sends a person to fix what it found.
const FIX: &str = "Run `hulahoop install` to set it up, or see docs/UBUNTU.md, \"By hand\".";

/// Prints the two lines; false when either fails.
pub fn report() -> bool {
    let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
    let path = env::var("PATH").unwrap_or_default();
    let found = look(&Places::system(path, &home));
    let git_ok = found.git;
    if git_ok {
        println!("ok    {:<8} on PATH", "git");
    } else {
        fail("git", Need::Git);
    }
    if env::var("HULAHOOP_AGENT_SANDBOX").as_deref() == Ok("off") {
        println!("skip  {:<8} HULAHOOP_AGENT_SANDBOX=off", "sandbox");
        return git_ok;
    }
    let sandbox_ok = match (&found.bwrap, &found.sandbox) {
        (Some(bwrap), Sandbox::Starts) => {
            println!(
                "ok    {:<8} {} starts a sandbox",
                "sandbox",
                bwrap.display()
            );
            true
        }
        (None, _) => fail("sandbox", Need::Bubblewrap),
        (Some(_), Sandbox::Refused { error, .. }) => {
            fail("sandbox", Need::SandboxStart);
            println!("      bubblewrap said: {error}");
            false
        }
        (Some(_), Sandbox::Unchecked) => fail("sandbox", Need::SandboxStart),
    };
    git_ok && sandbox_ok
}

fn fail(subject: &str, need: Need) -> bool {
    println!(
        "fail  {subject:<8} {} {}\n      {FIX}",
        what(need),
        why(need)
    );
    false
}
