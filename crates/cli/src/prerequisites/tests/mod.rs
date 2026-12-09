mod docs;
mod explain;
mod guide;
mod look;

use super::{Found, Host, Need, Sandbox};
use anyhow::Result;
use std::path::PathBuf;

/// The texts the task fixes. The tests hold the code and docs/UBUNTU.md to
/// them, so they are written out here rather than read from `explain`.
const GIT_WHAT: &str = "git is not installed.";
const GIT_WHY: &str = "Hulahoop fetches your repositories and pushes each task's branch with git.";
const GIT_WITHOUT: &str = "Until it is installed, no repository can be added and no run can start.";
const BWRAP_WHAT: &str = "bubblewrap is not installed.";
const BWRAP_WHY: &str = "Every agent run happens inside a sandbox, so an agent can touch only the files of its own task. bubblewrap (the bwrap program) is what builds that sandbox.";
const BWRAP_WITHOUT: &str = "Until it is installed, no run can start.";
const SANDBOX_WHAT: &str = "This machine does not let bubblewrap start a sandbox.";
const SANDBOX_WHY: &str = "The sandbox is built from a Linux feature called user namespaces, which lets an ordinary program give what it starts a private view of the machine. Ubuntu 23.10 and later refuse that to any program without an AppArmor profile that allows it.";
const SANDBOX_WITHOUT: &str = "Until a sandbox can start, no run can start.";

const NARROW_QUESTION: &str = "Allow bubblewrap to create user namespaces? [y/N]";
const WIDE_QUESTION: &str = "Switch it off for the whole machine? [y/N]";
const PROFILE_FILE: &str = "/etc/apparmor.d/hulahoop-bwrap";
const SYSCTL_FILE: &str = "/etc/sysctl.d/60-hulahoop-userns.conf";
const SETTING_OFF: &str = "kernel.apparmor_restrict_unprivileged_userns=0";
const BWRAP: &str = "/usr/bin/bwrap";

/// What the dialogue did, in order.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Event {
    Said(String),
    Asked(String),
    Sudo(Vec<String>),
}

/// A pretend machine. `sudo` changes it as the real commands would, so the
/// dialogue's proof (looking again) sees the result of what it ran.
#[derive(Debug, Clone)]
struct Fake {
    git: bool,
    bwrap: bool,
    /// The kernel refuses unprivileged user namespaces.
    restricted: bool,
    apt: bool,
    /// `apt-get install` fails.
    apt_fails: bool,
    /// Why the narrow way cannot be applied, if it cannot.
    narrow_blocked: Option<&'static str>,
    /// Loading the profile lets the sandbox start.
    narrow_works: bool,
    profile_loaded: bool,
    setting_off: bool,
    /// Answers to `ask`, in order; `None` once they run out.
    answers: Vec<Option<bool>>,
    /// Every file staged, by name.
    staged: Vec<(String, String)>,
    events: Vec<Event>,
}

impl Fake {
    /// A machine that has everything.
    fn ready() -> Fake {
        Fake {
            git: true,
            bwrap: true,
            restricted: false,
            apt: true,
            apt_fails: false,
            narrow_blocked: None,
            narrow_works: true,
            profile_loaded: false,
            setting_off: false,
            answers: Vec::new(),
            staged: Vec::new(),
            events: Vec::new(),
        }
    }

    fn answering(mut self, answers: &[Option<bool>]) -> Fake {
        self.answers = answers.to_vec();
        self
    }

    fn questions(&self) -> Vec<&str> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Asked(question) => Some(question.as_str()),
                _ => None,
            })
            .collect()
    }

    fn sudo_calls(&self) -> Vec<Vec<String>> {
        self.events
            .iter()
            .filter_map(|event| match event {
                Event::Sudo(argv) => Some(argv.clone()),
                _ => None,
            })
            .collect()
    }

    /// Everything said, joined.
    fn said(&self) -> String {
        self.said_between(0, self.events.len())
    }

    /// Everything said before the `nth` question (0-based), after the one
    /// before it.
    fn said_before_question(&self, nth: usize) -> String {
        let asked: Vec<usize> = (0..self.events.len())
            .filter(|&i| matches!(self.events[i], Event::Asked(_)))
            .collect();
        let end = *asked.get(nth).expect("that many questions were asked");
        let start = if nth == 0 { 0 } else { asked[nth - 1] + 1 };
        self.said_between(start, end)
    }

    fn said_between(&self, start: usize, end: usize) -> String {
        self.events[start..end]
            .iter()
            .filter_map(|event| match event {
                Event::Said(text) => Some(text.as_str()),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Host for Fake {
    fn look(&mut self) -> Found {
        let sandbox = if !self.bwrap {
            Sandbox::Unchecked
        } else if self.restricted && !self.profile_loaded && !self.setting_off {
            Sandbox::Refused {
                error: "bwrap: setting up uid map: Permission denied".into(),
                restricted: true,
            }
        } else {
            Sandbox::Starts
        };
        Found {
            git: self.git,
            bwrap: self.bwrap.then(|| PathBuf::from(BWRAP)),
            sandbox,
            apt: self.apt,
            sudo: true,
            narrow: self.narrow_blocked.map_or(Ok(()), Err),
        }
    }

    fn ask(&mut self, question: &str) -> Option<bool> {
        self.events.push(Event::Asked(question.to_string()));
        if self.answers.is_empty() {
            None
        } else {
            self.answers.remove(0)
        }
    }

    fn sudo(&mut self, argv: &[String]) -> bool {
        self.events.push(Event::Sudo(argv.to_vec()));
        let words: Vec<&str> = argv.iter().map(String::as_str).collect();
        let parser = words
            .first()
            .is_some_and(|w| w.ends_with("apparmor_parser"));
        match words.as_slice() {
            ["apt-get", "install", "-y", packages @ ..] => {
                if self.apt_fails {
                    return false;
                }
                self.bwrap |= packages.contains(&"bubblewrap");
                self.git |= packages.contains(&"git");
            }
            [_, "-r", file] if parser && *file == PROFILE_FILE => {
                self.profile_loaded = self.narrow_works;
            }
            [_, "-R", file] if parser && *file == PROFILE_FILE => self.profile_loaded = false,
            ["sysctl", "-w", setting] if *setting == SETTING_OFF => self.setting_off = true,
            _ => {}
        }
        true
    }

    fn stage(&mut self, name: &str, text: &str) -> Result<PathBuf> {
        self.staged.push((name.to_string(), text.to_string()));
        Ok(PathBuf::from("/staged").join(name))
    }

    fn say(&mut self, text: &str) {
        self.events.push(Event::Said(text.to_string()));
    }
}

fn argv(words: &[&str]) -> Vec<String> {
    words.iter().map(|word| word.to_string()).collect()
}

/// Whether `call` runs `apparmor_parser` with `flag` on the profile.
fn is_parser(call: &[String], flag: &str) -> bool {
    call.len() == 3
        && call[0].ends_with("apparmor_parser")
        && call[1] == flag
        && call[2] == PROFILE_FILE
}

fn mentions(calls: &[Vec<String>], word: &str) -> bool {
    calls.iter().flatten().any(|w| w.contains(word))
}

/// `need` is in `unmet`.
fn unmet_has(unmet: &[Need], need: Need) -> bool {
    unmet.contains(&need)
}
