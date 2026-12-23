use super::parse_agent_sandbox;

#[test]
fn it_is_on_unless_told_off() {
    assert!(parse_agent_sandbox(None).unwrap());
    assert!(parse_agent_sandbox(Some("on")).unwrap());
    assert!(!parse_agent_sandbox(Some("off")).unwrap());
}

#[test]
fn a_bad_value_refuses_to_start() {
    let error = parse_agent_sandbox(Some("of")).unwrap_err().to_string();
    assert!(error.contains("`of`"), "{error}");
}
