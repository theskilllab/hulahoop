use super::*;

fn never() -> anyhow::Result<String> {
    panic!("the prompt must not run when a password was given")
}

#[test]
fn the_flag_wins_over_the_variable() {
    let got = resolve_password(Some("flag".into()), Some("env".into()), never).unwrap();
    assert_eq!(got, "flag");
}

#[test]
fn the_variable_is_used_without_prompting() {
    let got = resolve_password(None, Some("env".into()), never).unwrap();
    assert_eq!(got, "env");
}

#[test]
fn with_neither_it_asks_the_prompt() {
    let got = resolve_password(None, None, || Ok("typed".into())).unwrap();
    assert_eq!(got, "typed");
}

#[test]
fn a_failing_prompt_fails_the_command() {
    let got = resolve_password(None, None, || anyhow::bail!("no terminal"));
    assert!(got.is_err());
}

#[test]
fn the_usage_leads_with_the_variable_and_warns_about_the_flag() {
    let create = USAGE.lines().next().unwrap();
    let var = create.find("HULAHOOP_PASSWORD").expect("variable in usage");
    let flag = create.find("--password").unwrap_or(usize::MAX);
    assert!(
        var < flag,
        "usage must lead with HULAHOOP_PASSWORD: {create}"
    );
    assert!(
        USAGE.contains("ps"),
        "usage must say --password shows in ps"
    );
}
