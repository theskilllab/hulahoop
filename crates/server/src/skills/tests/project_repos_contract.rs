/// The contract with its line breaks folded, so a phrase can be found
/// wherever the markdown wraps it.
fn folded() -> String {
    super::CONTRACT
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// A run is told what `project_repos` lists, that each path is a read-only
/// reference copy at the base, and that changes go only in its checkout.
#[test]
fn the_run_contract_explains_project_repos_and_reference_copies() {
    let contract = folded();
    assert!(
        contract.contains("project_repos"),
        "the section is not named"
    );
    assert!(
        contract.contains("reference copy"),
        "reference copies are not explained"
    );
    assert!(
        contract.contains("Changes go only in your own checkout"),
        "the contract does not say where changes go"
    );
    assert!(
        contract.contains("A reference copy is the base, not another task's work in progress"),
        "the contract does not say a reference copy is the base"
    );
    assert!(
        contract.contains("A `path` that does not exist could not be prepared"),
        "the contract does not say what a missing path means"
    );
}

/// The bullet sits under "What you were given", right after `project_files`.
#[test]
fn project_repos_is_listed_after_project_files_in_what_you_were_given() {
    let contract = super::CONTRACT;
    let given = contract
        .find("## What you were given")
        .expect("the contract has no \"What you were given\" section");
    let rest = &contract[given + 2..];
    let section = &rest[..rest.find("\n## ").unwrap_or(rest.len())];
    let files = section
        .find("- `project_files`")
        .expect("project_files is not a bullet of the section");
    let repos = section
        .find("- `project_repos`")
        .expect("project_repos is not a bullet of the section");
    assert!(repos > files, "project_repos comes before project_files");
}

/// A run is told that an entry carries `full_name` for a repository on GitHub
/// and `empty` while its base has no files.
#[test]
fn the_run_contract_names_full_name_and_empty() {
    let contract = folded();
    assert!(
        contract.contains("`full_name` when it is on GitHub"),
        "the contract does not explain full_name"
    );
    assert!(
        contract.contains("`empty` when its base has no files yet"),
        "the contract does not explain empty"
    );
}
