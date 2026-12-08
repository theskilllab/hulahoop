//! The prerequisite flags of `hulahoop install`.

use crate::install::parse;

fn parsed(args: &[&str]) -> anyhow::Result<()> {
    let args: Vec<String> = args.iter().map(|arg| arg.to_string()).collect();
    parse(&args).map(|_| ())
}

/// The refusal of a flag `parse` knows, as opposed to an unknown argument.
fn refusal(args: &[&str]) -> String {
    let error = parsed(args).expect_err("refused").to_string();
    assert!(!error.contains("unknown argument"), "{args:?}: {error}");
    error
}

#[test]
fn the_prerequisite_flags_are_accepted() {
    for args in [
        &["--install-packages"][..],
        &["--sandbox", "narrow"],
        &["--sandbox", "wide"],
        &[
            "--install-packages",
            "--sandbox",
            "narrow",
            "--port",
            "9000",
        ],
        &["--prerequisites-by-hand"],
    ] {
        assert!(parsed(args).is_ok(), "{args:?}: {:?}", parsed(args));
    }
}

#[test]
fn sandbox_takes_only_narrow_or_wide() {
    for args in [
        &["--sandbox"][..],
        &["--sandbox", "off"],
        &["--sandbox", "Narrow"],
    ] {
        let error = refusal(args);
        assert!(error.contains("--sandbox"), "{args:?}: {error}");
    }
}

#[test]
fn by_hand_refuses_the_flags_that_answer_ahead() {
    for args in [
        &["--prerequisites-by-hand", "--install-packages"][..],
        &["--sandbox", "wide", "--prerequisites-by-hand"],
    ] {
        let error = refusal(args);
        assert!(
            error.contains("--prerequisites-by-hand"),
            "{args:?}: {error}"
        );
    }
}
