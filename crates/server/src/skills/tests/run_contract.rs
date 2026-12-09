use super::CONTRACT;

/// Two agents that cannot settle a finding must reach a person: the
/// contract says to ask, and not to hide missing work behind `done`.
#[test]
fn the_run_contract_asks_instead_of_repeating_or_hiding() {
    let contract = CONTRACT.to_lowercase();
    let (_, section) = contract
        .split_once("## when you cannot settle it")
        .expect("a section for what cannot be settled");
    let section = section.split("\n## ").next().unwrap();
    assert!(section.contains("previous review"), "names the repeat");
    assert!(section.contains("still open"), "names the open finding");
    assert!(
        section.contains("cannot") && section.contains("will not"),
        "the other agent cannot or will not resolve it"
    );
    assert!(section.contains("ask_question"), "asks with the tool");
    assert!(
        section.contains("part of the task") && section.contains("done"),
        "partial work is not a done handover"
    );
}

/// The run contract is where an agent learns about the plan: where to write
/// it, that the input carries it, and that departing from it is a question.
#[test]
fn the_run_contract_describes_the_plan() {
    let contract = CONTRACT;
    let (_, section) = contract.split_once("## The plan").expect("a plan section");
    let section = section.split("\n## ").next().unwrap();
    assert!(section.contains("plan.md"), "names plan.md");
    assert!(
        section.contains("$HULAHOOP_ARTIFACT_DIR"),
        "says where it goes"
    );
    assert!(section.contains("binding"), "says the plan is binding");
    assert!(
        section.contains("ask_question") && section.contains("deviate"),
        "a deviation is asked as a question"
    );
    let (_, input) = contract
        .split_once("The `plan` section")
        .expect("the input bullet");
    let input = input.split("\n- ").next().unwrap();
    assert!(input.contains("binding"));
    assert!(
        !input.contains("folded"),
        "nothing folds a comment into the plan"
    );
    assert!(
        input.contains("`plan.md`"),
        "a correction goes back into plan.md"
    );
}

/// The contract says what may send work back and how a later review runs.
#[test]
fn the_contract_defines_blocking_findings_and_later_rounds() {
    let contract = CONTRACT;
    assert!(contract.contains("`previous_review`"), "input is described");
    let (_, section) = contract
        .split_once("# Reviewing")
        .expect("a Reviewing section");
    for phrase in [
        "Done when",
        "the house rules or the repository's own instructions",
        "defect in the changed code",
        "Follow-ups",
        "never changes the verdict",
        "fixed or still open",
        "rework itself introduced",
        "break the task's goal",
    ] {
        assert!(section.contains(phrase), "Reviewing lacks: {phrase}");
    }
}

/// The turn that writes the plan learns it may propose a split into
/// sub-tasks, and a turn on a parent learns what its `sub_tasks` input means.
#[test]
fn the_run_contract_tells_the_planning_turn_about_sub_tasks() {
    let contract = CONTRACT;
    let (_, plan) = contract.split_once("## The plan").expect("a plan section");
    let plan = plan.split("\n## ").next().unwrap();
    assert!(plan.contains("propose_split"), "names the tool");
    let lower = plan.to_lowercase();
    for phrase in ["sub-task", "after", "accept", "8"] {
        assert!(lower.contains(phrase), "the plan section misses {phrase:?}");
    }
    assert!(
        !lower.contains("cannot be split"),
        "a sub-task can be split now"
    );
    for phrase in ["same parent", "first piece"] {
        assert!(
            lower.contains(phrase),
            "says what a sub-task's split does: {phrase:?}"
        );
    }
    assert!(!lower.contains("subtask"), "the word is \"sub-task\"");

    let (_, input) = contract
        .split_once("`sub_tasks`")
        .expect("an input bullet for `sub_tasks`");
    let input = input.split("\n- ").next().unwrap();
    assert!(input.contains("started"), "says which have started");
    assert!(
        input.contains("not started"),
        "a new split replaces only what has not started"
    );
}
