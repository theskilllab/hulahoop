use super::*;

/// Lowercasing `K` (the Kelvin sign) shortens it from three bytes to one,
/// so an offset found in a lowercased copy cut through the character and
/// the parser panicked on a document anyone could save.
#[test]
fn a_character_that_shrinks_in_lowercase_does_not_break_the_parser() {
    assert_eq!(strip_reason("\u{212A} - x"), "\u{212A}");
    assert_eq!(
        strip_reason("\u{212A}\u{212A} WHEN ready"),
        "\u{212A}\u{212A}"
    );
    assert_eq!(reason_in("\u{212A} - x").as_deref(), Some("x"));
    assert_eq!(strip_reason("Any"), "Any");
    assert_eq!(strip_reason(""), "");
    let document =
        parse("# Workflows\n\n## Todo\n\nUsers: \u{212A} - x\nNext: \u{212A} - because\n");
    assert!(document
        .sections
        .iter()
        .any(|section| section.agents == ["\u{212A}"]));
}

#[test]
fn turns_are_a_policy_line_the_document_owns() {
    // Absent: the default, which is two honest round trips.
    let bare = parse(DEFAULT_SOURCE);
    assert_eq!(bare.turns, DEFAULT_TURNS);
    assert!(bare.errors.is_empty(), "{:?}", bare.errors);

    // Under the title: the whole workflow.
    let body = DEFAULT_SOURCE
        .trim_start_matches("# Workflows")
        .trim_start();
    let document = parse(&format!("# Workflows\n\nTurns: 4\n\n{body}"));
    assert_eq!(document.turns, 4);
    assert!(document.errors.is_empty(), "{:?}", document.errors);

    // Inside a section: that status only, the workflow keeps its own.
    let with_override = format!(
        "{}Turns: 2\n",
        DEFAULT_SOURCE.replace("## In review\n", "## In review\n\nTurns: 2\n")
    );
    let per_status = parse(&with_override);
    assert_eq!(
        per_status
            .sections
            .iter()
            .find(|section| section.status == IssueStatus::InReview)
            .and_then(|section| section.turns),
        Some(2)
    );
    assert_eq!(per_status.turns, DEFAULT_TURNS);
}

#[test]
fn rounds_are_a_policy_line_the_document_owns() {
    let bare = parse(DEFAULT_SOURCE);
    assert_eq!(bare.rounds, DEFAULT_ROUNDS);
    const { assert!(DEFAULT_ROUNDS * 2 < DEFAULT_TURNS, "the notice comes first") };

    let body = DEFAULT_SOURCE
        .trim_start_matches("# Workflows")
        .trim_start();
    let document = parse(&format!("# Workflows\n\nRounds: 3\n\n{body}"));
    assert_eq!(document.rounds, 3);
    assert!(document.errors.is_empty(), "{:?}", document.errors);

    let with_override = DEFAULT_SOURCE.replace("## In review\n", "## In review\n\nRounds: 1\n");
    let per_status = parse(&with_override);
    assert_eq!(
        per_status
            .sections
            .iter()
            .find(|section| section.status == IssueStatus::InReview)
            .and_then(|section| section.rounds),
        Some(1)
    );
    assert_eq!(per_status.rounds, DEFAULT_ROUNDS);
}

#[test]
fn a_round_count_that_cannot_work_is_refused_loudly() {
    for bad in ["0", "13", "two", "-1"] {
        let document = parse(&format!("Rounds: {bad}\n{DEFAULT_SOURCE}"));
        assert!(
            document
                .errors
                .iter()
                .any(|error| error.contains("Rounds") && error.contains("whole number from 1 to")),
            "`Rounds: {bad}` was accepted"
        );
        assert_eq!(document.rounds, DEFAULT_ROUNDS);
    }
}

#[test]
fn a_turn_cap_that_cannot_work_is_refused_loudly() {
    for bad in ["0", "13", "six", "-2"] {
        let document = parse(&format!("Turns: {bad}\n{DEFAULT_SOURCE}"));
        assert!(
            document
                .errors
                .iter()
                .any(|error| error.contains("whole number from 1 to")),
            "`Turns: {bad}` was accepted"
        );
        assert_eq!(
            document.turns, DEFAULT_TURNS,
            "`Turns: {bad}` still applied"
        );
    }
}

#[test]
fn the_default_source_is_complete() {
    let workflow = parse(DEFAULT_SOURCE);
    assert!(workflow.errors.is_empty(), "{:?}", workflow.errors);
    assert!(workflow.is_complete());
    assert_eq!(workflow.board().first(), Some(&IssueStatus::Backlog));
    assert_eq!(workflow.agent_for(IssueStatus::Todo), Some("Implementer"));
    assert_eq!(workflow.agent_for(IssueStatus::Backlog), None);
}

#[test]
fn a_section_without_users_is_a_persons_column_and_not_an_error() {
    let mut source = String::from(DEFAULT_SOURCE);
    source = source.replace("## Done\n\nThe pull request merged.", "## Done\n\nMerged.");
    let workflow = parse(&source);
    assert!(workflow.errors.is_empty(), "{:?}", workflow.errors);
    assert_eq!(
        workflow.section(IssueStatus::Done).map(|s| s.owner),
        Some(Owner::Human)
    );
}

#[test]
fn next_lines_name_a_status() {
    let workflow = parse("## Backlog\nOwner: human\nNext: To do\n");
    let section = workflow.section(IssueStatus::Backlog).unwrap();
    assert_eq!(
        section.transitions,
        vec![Transition {
            to: IssueStatus::Todo,
            when: None
        }]
    );
}

#[test]
fn an_unknown_heading_is_an_error_not_a_column() {
    let workflow = parse("## Reviewing\nOwner: human\n");
    assert!(workflow.errors.iter().any(|e| e.contains("Reviewing")));
    assert!(workflow.sections.is_empty());
}

#[test]
fn a_document_written_by_hand_is_read() {
    let workflow = parse(
            "## To do\n\nUsers: @TestAuthor, @Reviewer\nNext: In progress - when it is picked up\nNext: Blocked - when a decision is needed, and the agent cannot make it\n",
        );
    let section = workflow.section(IssueStatus::Todo).unwrap();
    assert_eq!(section.agents, vec!["TestAuthor", "Reviewer"]);
    assert_eq!(
        section.transitions.iter().map(|m| m.to).collect::<Vec<_>>(),
        vec![IssueStatus::InProgress, IssueStatus::Blocked]
    );
    assert_eq!(section.owner, Owner::Agent);
}

#[test]
fn several_next_lines_each_keep_their_reason() {
    let lines = [
        "## In progress",
        "User: human, @Implementer, @Reviewer",
        "Next: In review - @Reviewer has read the work",
        "Next: Blocked - an agent needs a decision",
        "Next: In progress - @Reviewer found something to fix",
        "",
    ];
    let source = lines.join("\n");
    let workflow = parse(&source);
    let moves = workflow.transitions_of(IssueStatus::InProgress);
    assert_eq!(moves.len(), 3);
    assert_eq!(moves[0].to, IssueStatus::InReview);
    assert_eq!(
        moves[0].when.as_deref(),
        Some("@Reviewer has read the work")
    );
    assert_eq!(moves[2].to, IssueStatus::InProgress);
    // The document is short on purpose; only the moves are under test.
    assert!(
        !workflow
            .errors
            .iter()
            .any(|error| error.contains("names no status")),
        "{:?}",
        workflow.errors
    );
}

#[test]
fn one_user_line_names_a_person_and_agents() {
    let workflow = parse("## In progress\nUser: human, @Implementer, @Reviewer\nNext: In review\n");
    let section = workflow.section(IssueStatus::InProgress).unwrap();
    assert_eq!(section.owner, Owner::Agent);
    assert_eq!(section.agents, vec!["Implementer", "Reviewer"]);

    let only_people = parse("## In review\nUser: human\nNext: Done\n");
    let section = only_people.section(IssueStatus::InReview).unwrap();
    assert_eq!(section.owner, Owner::Human);
    assert!(section.agents.is_empty());
}

#[test]
fn a_team_written_document_loads_without_complaint() {
    // The shape a person actually writes: `Users:` with an `@`, two agents
    // on one status, a reason containing commas, `Next: none` at the end.
    let source = "\
# Workflows

## Backlog

Users: human
Next: To do

Work you still want to do yourself.

## To do

Users: @TestAuthor
Next: In progress

Ready for the team.

## In progress

Users: @Implementer, @Reviewer
Next: Blocked - needs a decision, a harness, or a host
Next: In review

An agent is working.

## Blocked

Users: human
Next: To do

A question was asked.

## In review

Users: any
Next: Done

A pull request is open.

## Done

Next: none

Merged.
";
    let workflow = parse(source);
    assert!(workflow.errors.is_empty(), "{:?}", workflow.errors);
    assert!(workflow.is_complete());
    assert_eq!(workflow.agent_for(IssueStatus::Todo), Some("TestAuthor"));
    assert_eq!(
        workflow.section(IssueStatus::InProgress).unwrap().owner,
        Owner::Agent
    );
    assert!(workflow.next_of(IssueStatus::Done).is_empty());
}

#[test]
fn a_next_that_names_nothing_is_reported_with_the_options() {
    let workflow = parse("## Backlog\nNext: somewhere\n");
    let error = workflow
        .errors
        .iter()
        .find(|e| e.contains("somewhere"))
        .expect("an unknown status is an error");
    assert!(
        error.contains("Backlog"),
        "the message lists the statuses: {error}"
    );
}

#[test]
fn a_reason_may_contain_commas() {
    let workflow =
        parse("## In progress\nNext: Blocked - needs a decision, a harness, or a host system.\n");
    assert!(
        !workflow
            .errors
            .iter()
            .any(|e| e.contains("names no status")),
        "a comma inside the reason is not a status: {:?}",
        workflow.errors
    );
    let move_ = &workflow
        .section(IssueStatus::InProgress)
        .unwrap()
        .transitions[0];
    assert_eq!(move_.to, IssueStatus::Blocked);
    assert_eq!(
        move_.when.as_deref(),
        Some("needs a decision, a harness, or a host system.")
    );
}

#[test]
fn a_missing_section_is_reported() {
    let workflow = parse("## Backlog\nUsers: human\n");
    assert!(workflow.errors.iter().any(|e| e.contains("To do")));
    assert!(!workflow.is_complete());
}

#[test]
fn the_body_keeps_its_wording() {
    let workflow = parse("## To do\nUsers: Implementer\n\nWrite a test first.\n");
    assert_eq!(
        workflow.section(IssueStatus::Todo).unwrap().body,
        "Write a test first."
    );
}
