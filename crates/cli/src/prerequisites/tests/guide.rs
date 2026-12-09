//! The dialogue of `hulahoop install` against a pretend machine: what it
//! says, what it asks, and which commands it runs.

use super::*;
use crate::prerequisites::{guide, Answers, Packages, Way};

const ASK: Answers = Answers {
    packages: Packages::Ask,
    sandbox: Way::Ask,
};

fn narrow_install() -> Vec<String> {
    argv(&[
        "install",
        "-D",
        "-m",
        "0644",
        "/staged/hulahoop-bwrap",
        PROFILE_FILE,
    ])
}

fn wide_commands() -> [Vec<String>; 2] {
    [
        argv(&[
            "install",
            "-D",
            "-m",
            "0644",
            "/staged/60-hulahoop-userns.conf",
            SYSCTL_FILE,
        ]),
        argv(&["sysctl", "-w", SETTING_OFF]),
    ]
}

/// The narrow commands ran, in order, whatever absolute path the parser has.
fn ran_narrow(calls: &[Vec<String>]) -> bool {
    calls
        .windows(2)
        .any(|pair| pair[0] == narrow_install() && is_parser(&pair[1], "-r"))
}

/// Done when 1.
#[test]
fn a_missing_bubblewrap_is_explained_then_installed_after_a_yes() {
    let mut host = Fake {
        bwrap: false,
        ..Fake::ready()
    }
    .answering(&[Some(true)]);
    let unmet = guide(&mut host, &ASK);

    let before = host.said_before_question(0);
    for needle in [BWRAP_WHAT, BWRAP_WHY, "sudo apt-get install -y bubblewrap"] {
        assert!(
            before.contains(needle),
            "{needle:?} before the question:\n{before}"
        );
    }
    assert_eq!(host.questions(), ["Install it now? [y/N]"]);
    assert_eq!(
        host.sudo_calls(),
        [argv(&["apt-get", "install", "-y", "bubblewrap"])]
    );
    assert!(unmet.is_empty(), "{unmet:?}");
}

/// Done when 2.
#[test]
fn after_a_no_nothing_is_installed_and_the_command_is_said_again() {
    let mut host = Fake {
        bwrap: false,
        ..Fake::ready()
    }
    .answering(&[Some(false)]);
    let unmet = guide(&mut host, &ASK);

    assert!(host.sudo_calls().is_empty(), "{:?}", host.sudo_calls());
    let said = host.said();
    assert!(
        said.matches("sudo apt-get install -y bubblewrap").count() >= 2,
        "the command is said again after the no:\n{said}"
    );
    assert!(said.contains("To do it later:"), "{said}");
    assert!(said.contains(BWRAP_WITHOUT), "{said}");
    assert!(unmet_has(&unmet, Need::Bubblewrap), "{unmet:?}");
}

#[test]
fn two_missing_packages_are_one_question_and_one_command() {
    let mut host = Fake {
        git: false,
        bwrap: false,
        ..Fake::ready()
    }
    .answering(&[Some(true)]);
    let unmet = guide(&mut host, &ASK);

    let before = host.said_before_question(0);
    for needle in [GIT_WHAT, GIT_WHY, BWRAP_WHAT, BWRAP_WHY] {
        assert!(before.contains(needle), "{needle:?}:\n{before}");
    }
    assert!(
        before.contains("sudo apt-get install -y bubblewrap git"),
        "{before}"
    );
    assert_eq!(host.questions(), ["Install them now? [y/N]"]);
    assert_eq!(
        host.sudo_calls(),
        [argv(&["apt-get", "install", "-y", "bubblewrap", "git"])]
    );
    assert!(unmet.is_empty(), "{unmet:?}");
}

/// Done when 3: the narrow way, asked on its own, says what it opens and how
/// to undo it, and never touches the machine-wide setting.
#[test]
fn a_restricted_machine_is_offered_the_narrow_way_first() {
    let mut host = Fake {
        restricted: true,
        ..Fake::ready()
    }
    .answering(&[Some(true)]);
    let unmet = guide(&mut host, &ASK);

    assert_eq!(host.questions(), [NARROW_QUESTION]);
    let before = host.said_before_question(0);
    for needle in [
        SANDBOX_WHAT,
        SANDBOX_WHY,
        "Allow bubblewrap only (recommended).",
        "/usr/bin/bwrap may create user namespaces. bubblewrap is a general tool, so another program on this machine could run it to the same effect. Ubuntu's protection stays on for every other program.",
        PROFILE_FILE,
        "It is loaded now and at every start.",
        "sudo apparmor_parser -R /etc/apparmor.d/hulahoop-bwrap",
        "sudo rm /etc/apparmor.d/hulahoop-bwrap",
    ] {
        assert!(before.contains(needle), "{needle:?} before the question:\n{before}");
    }
    let calls = host.sudo_calls();
    assert_eq!(calls.len(), 2, "{calls:?}");
    assert_eq!(calls[0], narrow_install());
    assert!(is_parser(&calls[1], "-r"), "{calls:?}");
    assert!(!mentions(&calls, "sysctl"), "{calls:?}");
    let (name, text) = &host.staged[0];
    assert_eq!(name, "hulahoop-bwrap");
    assert!(
        text.contains("profile hulahoop-bwrap /usr/bin/bwrap"),
        "{text}"
    );
    assert!(unmet.is_empty(), "{unmet:?}");
}

/// Done when 8: a narrow way that does not make the sandbox start is taken
/// back, and the wide way is offered with its own explanation.
#[test]
fn a_failed_narrow_proof_is_undone_and_the_wide_way_offered() {
    let mut host = Fake {
        restricted: true,
        narrow_works: false,
        ..Fake::ready()
    }
    .answering(&[Some(true), Some(true)]);
    let unmet = guide(&mut host, &ASK);

    assert_eq!(host.questions(), [NARROW_QUESTION, WIDE_QUESTION]);
    let calls = host.sudo_calls();
    assert_eq!(calls.len(), 6, "{calls:?}");
    assert!(ran_narrow(&calls[..2]), "{calls:?}");
    assert!(is_parser(&calls[2], "-R"), "{calls:?}");
    assert_eq!(calls[3], argv(&["rm", "-f", PROFILE_FILE]));
    assert_eq!(calls[4..], wide_commands());
    let between = host.said_before_question(1);
    for needle in [
        "Switch the protection off for the whole machine.",
        "Every program on this machine may create user namespaces, as on Ubuntu before 23.10 and on Debian.",
        SYSCTL_FILE,
        "sudo rm /etc/sysctl.d/60-hulahoop-userns.conf",
        "sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=1",
    ] {
        assert!(between.contains(needle), "{needle:?} before the wide question:\n{between}");
    }
    let conf = host
        .staged
        .iter()
        .find(|(name, _)| name == "60-hulahoop-userns.conf")
        .expect("the sysctl file is staged");
    assert!(conf.1.contains(SETTING_OFF), "{}", conf.1);
    assert!(unmet.is_empty(), "{unmet:?}");
}

/// Done when 8.
#[test]
fn a_declined_narrow_way_offers_the_wide_one_and_two_noes_change_nothing() {
    let mut host = Fake {
        restricted: true,
        ..Fake::ready()
    }
    .answering(&[Some(false), Some(false)]);
    let unmet = guide(&mut host, &ASK);

    assert_eq!(host.questions(), [NARROW_QUESTION, WIDE_QUESTION]);
    assert!(host.sudo_calls().is_empty(), "{:?}", host.sudo_calls());
    assert!(host.said().contains(SANDBOX_WITHOUT), "{}", host.said());
    assert_eq!(unmet, [Need::SandboxStart]);
}

#[test]
fn a_narrow_way_that_cannot_be_applied_goes_straight_to_the_wide_offer() {
    let reason = "apparmor_parser is not installed";
    let mut host = Fake {
        restricted: true,
        narrow_blocked: Some(reason),
        ..Fake::ready()
    }
    .answering(&[Some(true)]);
    let unmet = guide(&mut host, &ASK);

    assert_eq!(host.questions(), [WIDE_QUESTION]);
    assert!(
        host.said_before_question(0).contains(reason),
        "{}",
        host.said()
    );
    let calls = host.sudo_calls();
    assert_eq!(calls, wide_commands());
    assert!(!mentions(&calls, PROFILE_FILE), "{calls:?}");
    assert!(unmet.is_empty(), "{unmet:?}");
}

/// Done when 4 and 9.
#[test]
fn nothing_is_said_or_asked_for_what_is_in_place() {
    let mut host = Fake::ready().answering(&[Some(true)]);
    let unmet = guide(&mut host, &ASK);
    assert!(host.events.is_empty(), "{:?}", host.events);
    assert!(unmet.is_empty(), "{unmet:?}");

    let mut host = Fake {
        git: false,
        ..Fake::ready()
    }
    .answering(&[Some(false), Some(true)]);
    guide(&mut host, &ASK);
    assert_eq!(host.questions(), ["Install it now? [y/N]"]);
    assert!(!host.said().contains("user namespaces"), "{}", host.said());
}

/// Done when 5.
#[test]
fn without_a_terminal_nothing_is_run_and_the_commands_are_said() {
    let mut host = Fake {
        git: false,
        restricted: true,
        ..Fake::ready()
    };
    let unmet = guide(&mut host, &ASK);

    assert!(host.sudo_calls().is_empty(), "{:?}", host.sudo_calls());
    let said = host.said();
    for needle in [
        "sudo apt-get install -y git",
        PROFILE_FILE,
        "Nothing was changed: there is no terminal to ask on. Pass --install-packages and --sandbox narrow|wide to answer ahead, or --prerequisites-by-hand to do it yourself.",
    ] {
        assert!(said.contains(needle), "{needle:?}:\n{said}");
    }
    assert!(unmet_has(&unmet, Need::Git) && unmet_has(&unmet, Need::SandboxStart));
}

#[test]
fn flags_answer_ahead_and_narrow_never_falls_through_to_wide() {
    let answers = Answers {
        packages: Packages::Yes,
        sandbox: Way::Narrow,
    };
    let mut host = Fake {
        bwrap: false,
        restricted: true,
        ..Fake::ready()
    };
    let unmet = guide(&mut host, &answers);
    assert!(host.questions().is_empty(), "{:?}", host.questions());
    let calls = host.sudo_calls();
    assert_eq!(calls[0], argv(&["apt-get", "install", "-y", "bubblewrap"]));
    assert!(ran_narrow(&calls), "{calls:?}");
    assert!(unmet.is_empty(), "{unmet:?}");

    let mut host = Fake {
        restricted: true,
        narrow_works: false,
        ..Fake::ready()
    };
    let unmet = guide(&mut host, &answers);
    assert!(host.questions().is_empty(), "{:?}", host.questions());
    let calls = host.sudo_calls();
    assert!(calls.iter().any(|call| is_parser(call, "-R")), "{calls:?}");
    assert!(
        calls.contains(&argv(&["rm", "-f", PROFILE_FILE])),
        "{calls:?}"
    );
    assert!(!mentions(&calls, "sysctl"), "{calls:?}");
    assert_eq!(unmet, [Need::SandboxStart]);
}

#[test]
fn by_hand_runs_nothing_and_says_the_commands() {
    let answers = Answers {
        packages: Packages::ByHand,
        sandbox: Way::ByHand,
    };
    let mut host = Fake {
        git: false,
        restricted: true,
        ..Fake::ready()
    }
    .answering(&[Some(true), Some(true)]);
    let unmet = guide(&mut host, &answers);

    assert!(host.questions().is_empty(), "{:?}", host.questions());
    assert!(host.sudo_calls().is_empty(), "{:?}", host.sudo_calls());
    let said = host.said();
    assert!(said.contains("sudo apt-get install -y git"), "{said}");
    assert!(said.contains(PROFILE_FILE), "{said}");
    assert!(unmet_has(&unmet, Need::Git) && unmet_has(&unmet, Need::SandboxStart));
}

/// Done when 6.
#[test]
fn without_apt_get_it_explains_and_gives_no_package_command() {
    let mut host = Fake {
        git: false,
        bwrap: false,
        apt: false,
        ..Fake::ready()
    }
    .answering(&[Some(true), Some(true)]);
    let unmet = guide(&mut host, &ASK);

    let said = host.said();
    for needle in [GIT_WHAT, GIT_WHY, BWRAP_WHAT, BWRAP_WHY] {
        assert!(said.contains(needle), "{needle:?}:\n{said}");
    }
    assert!(!said.contains("apt-get"), "{said}");
    assert!(host.questions().is_empty(), "{:?}", host.questions());
    assert!(host.sudo_calls().is_empty(), "{:?}", host.sudo_calls());
    assert!(unmet_has(&unmet, Need::Git) && unmet_has(&unmet, Need::Bubblewrap));
}

#[test]
fn without_bubblewrap_the_sandbox_is_not_asked_about() {
    let mut host = Fake {
        bwrap: false,
        restricted: true,
        apt_fails: true,
        ..Fake::ready()
    }
    .answering(&[Some(true), Some(true)]);
    let unmet = guide(&mut host, &ASK);

    assert_eq!(host.questions(), ["Install it now? [y/N]"]);
    let said = host.said();
    assert!(said.contains("sudo apt-get update"), "{said}");
    assert!(
        said.contains("cannot be checked until bubblewrap is installed"),
        "{said}"
    );
    assert!(unmet_has(&unmet, Need::Bubblewrap), "{unmet:?}");
}
