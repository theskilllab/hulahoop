use super::*;

fn proposed(entries: Vec<Entry>) -> Proposed {
    Proposed {
        from: "propose_split".into(),
        reason: "The parts ship apart.".into(),
        entries,
    }
}

fn entry(title: &str, repo_id: Option<Uuid>, after: Vec<After>) -> Entry {
    Entry {
        title: title.into(),
        plan: "Do it.".into(),
        repo_id,
        after,
        task_id: None,
    }
}

#[tokio::test]
async fn the_question_lists_the_sub_tasks_in_order_with_their_repository_and_links() {
    let (api, web) = (Uuid::now_v7(), Uuid::now_v7());
    let kept = task("SHP-4", "in_progress").await;
    let replaced = task("SHP-5", "todo").await;
    let names = HashMap::from([(api, "api".to_string()), (web, "web".to_string())]);
    let keys = HashMap::from([(kept.id, "SHP-4".to_string())]);
    let split = proposed(vec![
        entry("Add the column", Some(api), vec![]),
        entry(
            "Read it in the storefront",
            Some(web),
            vec![After::Position { position: 1 }],
        ),
        entry(
            "Document it",
            Some(api),
            vec![
                After::Position { position: 1 },
                After::Task { task: kept.id },
            ],
        ),
    ]);
    let standing = Standing {
        kept: vec![kept],
        replaced: vec![replaced],
    };
    let text = question("SHP-1", &split, &names, &keys, &standing);
    assert_eq!(
        text,
        "I propose splitting this task into 3 sub-tasks, started in this order:\n\n\
         1. **Add the column** · `api`\n\
         2. **Read it in the storefront** · `web` · after 1\n\
         3. **Document it** · `api` · after 1, SHP-4\n\n\
         Why: The parts ship apart.\n\n\
         Keeps: SHP-4 (in progress). Replaces: SHP-5 (not started).\n\n\
         Accept it with `accept_split` (ask Lumi to accept the split on SHP-1). Answering this question rejects the split: your answer is the reason the next planning turn reads."
    );
}

#[test]
fn a_project_with_one_repository_and_no_sub_tasks_shows_neither() {
    let split = proposed(vec![
        entry("First", Some(Uuid::now_v7()), vec![]),
        entry("Second", None, vec![]),
    ]);
    let standing = Standing {
        kept: vec![],
        replaced: vec![],
    };
    let text = question("SOL-1", &split, &HashMap::new(), &HashMap::new(), &standing);
    assert!(text.contains("1. **First**\n2. **Second**\n"), "{text}");
    assert!(!text.contains("Keeps"), "{text}");
    assert!(
        !text.contains('`') || text.contains("`accept_split`"),
        "{text}"
    );
}
