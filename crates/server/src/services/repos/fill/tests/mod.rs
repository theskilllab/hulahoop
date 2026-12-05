use super::*;

fn from_justfile(text: &str) -> Commands {
    let files = HashMap::from([("justfile".to_string(), text.to_string())]);
    commands_from(&files)
}

#[test]
fn both_recipes_give_both_commands() {
    let commands = from_justfile("setup:\n    npm ci\n\nfmt:\n    cargo fmt\n");
    assert_eq!(commands.setup, "just setup");
    assert_eq!(commands.format, "just fmt");
    assert_eq!(commands.files, vec!["justfile"]);
}

#[test]
fn only_setup_gives_no_format() {
    let commands = from_justfile("setup:\n    npm ci\ntest:\n    npm test\n");
    assert_eq!(commands.setup, "just setup");
    assert_eq!(commands.format, "");
    assert_eq!(commands.files, vec!["justfile"]);
}

#[test]
fn a_quiet_recipe_counts() {
    assert_eq!(from_justfile("@fmt:\n    cargo fmt\n").format, "just fmt");
}

#[test]
fn a_recipe_with_parameters_counts() {
    assert_eq!(
        from_justfile("setup arg:\n    echo {{arg}}\n").setup,
        "just setup"
    );
}

#[test]
fn an_alias_counts() {
    let commands = from_justfile("alias fmt := format\n\nformat:\n    cargo fmt\n");
    assert_eq!(commands.format, "just fmt");
    assert_eq!(commands.setup, "");
}

#[test]
fn a_variable_is_not_a_recipe() {
    let commands = from_justfile("setup := \"x\"\n");
    assert_eq!(commands, Commands::default());
}

#[test]
fn a_longer_name_or_an_indented_line_is_not_the_recipe() {
    let commands = from_justfile("setup-db:\n    x\nformat:\n    fmt: y\n");
    assert_eq!(commands, Commands::default());
}

#[test]
fn no_justfile_gives_no_commands() {
    assert_eq!(commands_from(&HashMap::new()), Commands::default());
}
