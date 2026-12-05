//! Contract for `hulahoop_core::memory` (plan tracks B2/C). Pure functions only.
use hulahoop_core::memory;
use hulahoop_core::memory::*;

#[test]
fn constants_match_the_plan() {
    assert_eq!(MEMORY_WRITES_PER_RUN, 3);
    assert_eq!(MEMORY_INDEX_BUDGET_TOKENS, 1500);
    assert_eq!(MEMORY_TITLE_MAX, 120);
    assert_eq!(MEMORY_BODY_MAX, 600);
    assert_eq!(MEMORY_STALE_RUNS, 40);
    assert_eq!(MEMORY_ARCHIVE_RUNS, 200);
}

#[test]
fn similarity_detects_near_duplicates() {
    let a = "Envrc is blocked in review";
    let b = "review: the envrc is blocked";
    assert!(similarity(a, b) >= 0.6);
    assert!(similarity(a, "prototype lives in the milestone zip") < 0.3);
    assert_eq!(similarity(a, a), 1.0);
}

#[test]
fn similarity_ignores_connective_words() {
    let a = "The release is cut when the changelog is signed";
    let b = "The cache is cleared when the build is stale";
    assert!(similarity(a, b) < 0.3);
}

#[test]
fn normalize_tokens_is_case_and_punctuation_insensitive() {
    assert_eq!(
        normalize_tokens("Envrc, IS blocked!"),
        normalize_tokens("envrc is blocked")
    );
}

#[test]
fn fts_query_is_safe_and_none_for_empty() {
    assert_eq!(fts_query("  ?! "), None);
    let q = fts_query("blocking \"envrc\" OR (x*)").unwrap();
    assert!(!q.contains('(') && !q.contains('*'));
}

#[test]
fn fts_query_is_capped_and_keeps_every_search_word() {
    let long: String = (0..500).map(|i| format!("word{i} ")).collect();
    let q = fts_query(&long).unwrap();
    assert_eq!(q.matches(" OR ").count() + 1, FTS_QUERY_MAX_WORDS);
    assert_eq!(fts_query("a a a or").unwrap(), "\"a\" OR \"or\"");
}

#[test]
fn estimate_tokens_is_chars_over_four() {
    assert_eq!(estimate_tokens(&"a".repeat(400)), 100);
}

fn cand(seq: i64, title: &str) -> IndexCandidate {
    IndexCandidate {
        seq,
        scope: "project".into(),
        kind: "fact".into(),
        title: title.into(),
        stale: false,
        match_rank: None,
        use_count: 0,
        updated_at: seq,
    }
}

#[test]
fn index_never_exceeds_budget_header_included() {
    let cands: Vec<_> = (1..200)
        .map(|i| cand(i, &format!("note number {i} with a longish title")))
        .collect();
    for budget in [0usize, 20, 100, 1500] {
        let chosen = select_index(cands.clone(), budget);
        assert!(
            estimate_tokens(&render_index(&chosen)) <= budget || chosen.is_empty(),
            "budget {budget}"
        );
    }
    let chosen = select_index(cands, 100);
    assert!(!chosen.is_empty());
}

#[test]
fn index_order_is_fresh_then_match_then_used_then_newest() {
    let mut stale = cand(1, "stale");
    stale.stale = true;
    stale.match_rank = Some(0);
    let mut matched = cand(2, "matched");
    matched.match_rank = Some(0);
    let mut used = cand(3, "used");
    used.use_count = 9;
    let newest = cand(4, "newest");
    let order: Vec<i64> = select_index(vec![stale, newest, used, matched], 1500)
        .iter()
        .map(|c| c.seq)
        .collect();
    assert_eq!(order, vec![2, 3, 4, 1]);
}

#[test]
fn note_file_names_are_safe() {
    let n = note_file_name(7, "../../Etc/passwd: ÜBER !!");
    assert!(regex_like(&n), "{n}");
    assert!(n.starts_with("7-") || n.contains('7'));
}

fn regex_like(n: &str) -> bool {
    n.ends_with(".md")
        && n[..n.len() - 3]
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
        && n.len() > 3
}

#[test]
fn dedupe_threshold_is_named() {
    assert_eq!(MEMORY_DEDUPE_MIN, 0.6);
}

#[test]
fn one_line_collapses_whitespace_and_drops_control_characters() {
    assert_eq!(memory::one_line("  a\n\nb\t c\u{1b}[0m \r\n"), "a b c[0m");
}

#[test]
fn a_repository_scope_and_an_onboarding_kind_exist() {
    assert!(SCOPES.contains(&"repository"));
    assert_eq!(
        KINDS,
        [
            "decision",
            "convention",
            "preference",
            "fact",
            "gotcha",
            "onboarding"
        ]
    );
    assert_eq!(ONBOARDING, "onboarding");
    assert_eq!(ONBOARDING_FILE, "onboarding.md");
}

#[test]
fn only_an_onboarding_note_may_be_long() {
    assert_eq!(body_max(ONBOARDING), ONBOARDING_BODY_MAX);
    assert_eq!(ONBOARDING_BODY_MAX, 4000);
    for kind in ["decision", "convention", "preference", "fact", "gotcha"] {
        assert_eq!(body_max(kind), MEMORY_BODY_MAX, "{kind}");
    }
}

#[test]
fn an_onboarding_body_keeps_its_lines_and_others_stay_on_one() {
    let typed = "  ## Testing  \n\nRun `just test`.\t\u{7}\nOne test: `cargo test name`.   \n\n";
    assert_eq!(
        clean_body(ONBOARDING, typed),
        "## Testing\n\nRun `just test`.\nOne test: `cargo test name`."
    );
    assert_eq!(clean_body("fact", typed), one_line(typed));
}
