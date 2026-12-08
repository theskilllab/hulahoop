//! The dialogue of `hulahoop install` about what the machine lacks: explain,
//! ask (or take the flag's answer), run what is agreed, and prove the sandbox
//! starts. It touches the machine only through [`Host`].

use super::explain::{self, PROFILE_NAME, SETTING_OFF, SYSCTL_NAME};
use super::{Answers, Found, Host, Need, Packages, Sandbox, Way};
use crate::install::shell_words;
use std::path::PathBuf;

/// How an offer of a way to let the sandbox start ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    /// The sandbox starts now.
    Starts,
    /// The person said no, or the way cannot be applied.
    Declined,
    /// The way was applied and the sandbox still does not start.
    Failed,
    /// There was no terminal to ask on.
    Unasked,
}

/// One pass of the dialogue.
pub struct Guide<'a> {
    host: &'a mut dyn Host,
    answers: Answers,
    /// A question found no terminal, so the rest are not asked either.
    no_terminal: bool,
}

impl<'a> Guide<'a> {
    /// A dialogue on `host`, with the answers given ahead.
    pub fn new(host: &'a mut dyn Host, answers: &Answers) -> Guide<'a> {
        Guide {
            host,
            answers: *answers,
            no_terminal: false,
        }
    }

    /// Runs the dialogue and gives what is still unmet.
    pub fn run(mut self) -> Vec<Need> {
        let found = self.host.look();
        self.packages(&found);
        let found = self.host.look();
        self.sandbox(&found);
        if self.no_terminal {
            self.host.say(explain::NO_TERMINAL);
        }
        unmet(&self.host.look())
    }

    fn packages(&mut self, found: &Found) {
        let missing: Vec<Need> = [
            (found.bwrap.is_none(), Need::Bubblewrap),
            (!found.git, Need::Git),
        ]
        .into_iter()
        .filter_map(|(missing, need)| missing.then_some(need))
        .collect();
        if missing.is_empty() {
            return;
        }
        for need in &missing {
            self.explain(*need);
        }
        if !found.apt {
            self.host.say(explain::UNKNOWN_DISTRIBUTION);
            self.say_without(&missing);
            return;
        }
        let commands = [explain::packages(&missing)];
        self.say_commands(&commands);
        let question = if missing.len() == 1 {
            "Install it now? [y/N]"
        } else {
            "Install them now? [y/N]"
        };
        let answer = match self.answers.packages {
            _ if !found.sudo => Some(false),
            Packages::Yes => Some(true),
            Packages::ByHand => Some(false),
            Packages::Ask => self.ask(question),
        };
        if answer != Some(true) || !found.sudo {
            self.later(&commands, &missing, found.sudo);
        } else if !self.host.sudo(&commands[0]) {
            self.host.say(explain::APT_FAILED);
            self.say_without(&missing);
        }
    }

    fn sandbox(&mut self, found: &Found) {
        let restricted = match &found.sandbox {
            Sandbox::Starts => return,
            Sandbox::Unchecked => return self.host.say(explain::UNCHECKED),
            Sandbox::Refused { restricted, .. } => *restricted,
        };
        self.explain(Need::SandboxStart);
        if !restricted {
            if let Sandbox::Refused { error, .. } = &found.sandbox {
                self.host.say(&format!("bubblewrap failed with: {error}"));
            }
            return self.say_without(&[Need::SandboxStart]);
        }
        let outcome = match self.answers.sandbox {
            Way::Wide => self.wide(found, None),
            Way::Narrow => self.narrow(found),
            Way::ByHand | Way::Ask => self.narrow_then_wide(found),
        };
        if outcome != Outcome::Starts {
            self.say_without(&[Need::SandboxStart]);
        }
    }

    fn narrow_then_wide(&mut self, found: &Found) -> Outcome {
        let reason = match self.narrow(found) {
            Outcome::Declined if found.narrow.is_err() => None,
            Outcome::Declined if self.answers.sandbox == Way::ByHand => {
                Some("Or, instead of allowing bubblewrap only:")
            }
            Outcome::Declined => Some("Allowing bubblewrap only was declined."),
            Outcome::Failed => Some("Allowing bubblewrap only did not make the sandbox start."),
            outcome => return outcome,
        };
        self.wide(found, reason)
    }

    fn narrow(&mut self, found: &Found) -> Outcome {
        if let Err(reason) = found.narrow {
            self.host.say(&format!(
                "Allowing bubblewrap only cannot be applied: {reason}."
            ));
            return Outcome::Declined;
        }
        let Some(bwrap) = found.bwrap.as_deref() else {
            return Outcome::Declined;
        };
        let text = explain::profile(bwrap);
        let Some(staged) = self.stage(PROFILE_NAME, &text) else {
            return Outcome::Declined;
        };
        self.host.say(&explain::narrow_offer(bwrap, &text));
        let commands = explain::narrow(&staged);
        let outcome = self.offer(
            &commands,
            "Allow bubblewrap to create user namespaces? [y/N]",
            found.sudo,
        );
        if outcome == Outcome::Failed {
            self.host
                .say("Taking the profile back, so nothing is left that does not work.");
            for argv in explain::narrow_undo() {
                self.host.sudo(&argv);
            }
        }
        outcome
    }

    fn wide(&mut self, found: &Found, reason: Option<&str>) -> Outcome {
        if let Some(reason) = reason {
            self.host.say(reason);
        }
        let Some(staged) = self.stage(SYSCTL_NAME, &format!("{SETTING_OFF}\n")) else {
            return Outcome::Declined;
        };
        self.host.say(&explain::wide_offer());
        let commands = explain::wide(&staged);
        let outcome = self.offer(
            &commands,
            "Switch it off for the whole machine? [y/N]",
            found.sudo,
        );
        if outcome == Outcome::Failed {
            self.host
                .say("The file stays; the commands to undo it are above.");
        }
        outcome
    }

    /// Shows `commands`, asks, runs them on a yes and proves the sandbox.
    fn offer(&mut self, commands: &[Vec<String>], question: &str, sudo: bool) -> Outcome {
        self.say_commands(commands);
        let answer = match self.answers.sandbox {
            _ if !sudo => Some(false),
            Way::Narrow | Way::Wide => Some(true),
            Way::ByHand => Some(false),
            Way::Ask => self.ask(question),
        };
        if answer != Some(true) || !sudo {
            self.later(commands, &[], sudo);
            return match answer {
                None => Outcome::Unasked,
                _ => Outcome::Declined,
            };
        }
        if !commands.iter().all(|argv| self.host.sudo(argv)) {
            self.host.say("That command failed.");
            return Outcome::Failed;
        }
        match self.host.look().sandbox {
            Sandbox::Starts => Outcome::Starts,
            Sandbox::Refused { error, .. } => {
                self.host
                    .say(&format!("The sandbox still does not start: {error}"));
                Outcome::Failed
            }
            _ => Outcome::Failed,
        }
    }

    fn ask(&mut self, question: &str) -> Option<bool> {
        if self.no_terminal {
            return None;
        }
        let answer = self.host.ask(question);
        self.no_terminal = answer.is_none();
        answer
    }

    fn stage(&mut self, name: &str, text: &str) -> Option<PathBuf> {
        match self.host.stage(name, text) {
            Ok(path) => Some(path),
            Err(error) => {
                self.host.say(&format!("Could not write {name}: {error:#}"));
                None
            }
        }
    }

    fn explain(&mut self, need: Need) {
        self.host
            .say(&format!("{}\n{}", explain::what(need), explain::why(need)));
    }

    fn say_commands(&mut self, commands: &[Vec<String>]) {
        self.host.say(&command_lines(commands));
    }

    /// After a no: the commands again, and what will not work until then.
    fn later(&mut self, commands: &[Vec<String>], missing: &[Need], sudo: bool) {
        let heading = if sudo {
            "To do it later:"
        } else {
            "To do it later (sudo is not on PATH: run these as root):"
        };
        self.host
            .say(&format!("{heading}\n{}", command_lines(commands)));
        self.say_without(missing);
    }

    fn say_without(&mut self, needs: &[Need]) {
        for need in needs {
            self.host.say(explain::without(*need));
        }
    }
}

/// What `found` still lacks.
pub fn unmet(found: &Found) -> Vec<Need> {
    let mut unmet = Vec::new();
    if !found.git {
        unmet.push(Need::Git);
    }
    if found.bwrap.is_none() {
        unmet.push(Need::Bubblewrap);
    }
    if matches!(found.sandbox, Sandbox::Refused { .. }) {
        unmet.push(Need::SandboxStart);
    }
    unmet
}

fn command_lines(commands: &[Vec<String>]) -> String {
    commands
        .iter()
        .map(|argv| format!("    sudo {}", shell_words(argv)))
        .collect::<Vec<_>>()
        .join("\n")
}
