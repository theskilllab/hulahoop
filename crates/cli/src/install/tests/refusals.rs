use crate::install::needs::{sandbox_need, userns_message};
use crate::install::{refusal, shell_words, Machine};

fn ubuntu() -> Machine {
    Machine {
        linux: true,
        nixos: false,
        systemd: true,
        root: false,
        home: true,
    }
}

#[test]
fn an_ordinary_ubuntu_user_is_not_refused() {
    assert_eq!(refusal(&ubuntu()), None);
}

#[test]
fn each_refusal_names_its_reason() {
    let cases = [
        (
            Machine {
                linux: false,
                ..ubuntu()
            },
            "Linux",
        ),
        (
            Machine {
                nixos: true,
                ..ubuntu()
            },
            "services.hulahoop",
        ),
        (
            Machine {
                systemd: false,
                ..ubuntu()
            },
            "systemd",
        ),
        (
            Machine {
                root: true,
                ..ubuntu()
            },
            "sudo",
        ),
        (
            Machine {
                home: false,
                ..ubuntu()
            },
            "whose service",
        ),
    ];
    for (machine, word) in cases {
        let reason = refusal(&machine).expect("refused");
        assert!(reason.contains(word), "{machine:?}: {reason}");
    }
}

/// NixOS is named before anything else a NixOS machine also lacks.
#[test]
fn nixos_is_refused_before_a_missing_systemd_or_home() {
    let machine = Machine {
        nixos: true,
        systemd: false,
        home: false,
        ..ubuntu()
    };
    let reason = refusal(&machine).unwrap();
    assert!(
        reason.contains("services.hulahoop") && reason.contains("docs/INSTALL.md"),
        "{reason}"
    );
}

#[test]
fn the_user_namespace_message_gives_both_commands_and_changes_nothing() {
    let message = userns_message();
    assert!(message.contains("sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0"));
    assert!(message.contains("/etc/sysctl.d/60-hulahoop-userns.conf"));
    assert!(message.contains("sudo sysctl --system"));
    assert!(message.contains("machine-wide"));
}

#[test]
fn a_missing_bubblewrap_names_the_ubuntu_package() {
    let need = sandbox_need("/nonexistent", "1").expect("no bwrap on that PATH");
    assert!(
        need.contains("sudo apt-get install -y bubblewrap"),
        "{need}"
    );
}

#[test]
fn printed_commands_quote_what_a_shell_would_split() {
    let argv = [
        "ln".to_string(),
        "-sfn".into(),
        "/a b/it's".into(),
        "/usr/local/bin/hulahoop".into(),
    ];
    assert_eq!(
        shell_words(&argv),
        r#"ln -sfn '/a b/it'\''s' /usr/local/bin/hulahoop"#
    );
}
