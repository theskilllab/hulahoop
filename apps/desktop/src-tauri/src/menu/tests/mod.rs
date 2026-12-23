use super::*;

#[test]
fn forwards_only_page_commands() {
    for id in [
        "settings",
        "new.task",
        "view.lumi",
        "go.prs",
        "theme:mocha",
        "status.new_task",
        "status.task:x",
        "whatsnew",
    ] {
        assert!(forwarded(id), "{id}");
    }
    for id in ["about", "quit", "theme", "settings.extra", "whatsnew.x", ""] {
        assert!(!forwarded(id), "{id}");
    }
}

#[test]
fn dispatch_embeds_the_id_as_json() {
    let script = dispatch_script("go.\"x\"</script>").unwrap();
    assert!(
        script.contains(r#"detail: "go.\"x\"</script>""#),
        "{script}"
    );
}
