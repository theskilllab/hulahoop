/// A rework turn is told the `pull_request` section exists and that fixing
/// what it lists is part of the rework.
#[test]
fn the_run_contract_names_the_pull_request_section() {
    let contract = super::CONTRACT;
    assert!(
        contract.contains("pull_request"),
        "the section is not named"
    );
    let lower = contract.to_lowercase();
    assert!(
        lower.contains("review comment"),
        "review comments are not mentioned"
    );
    assert!(lower.contains("check"), "failing checks are not mentioned");
    assert!(lower.contains("rework"), "the rework duty is not stated");
}
