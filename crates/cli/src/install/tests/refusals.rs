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
