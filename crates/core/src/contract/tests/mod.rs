use super::*;
use std::os::unix::fs::symlink;
use std::process::Command;
use std::{env, fs};

/// Pi has no login of its own: the host's `PI_API_KEY` is not a
/// credential a run may inherit.
#[test]
fn the_hosts_pi_key_is_not_a_run_credential() {
    assert!(!CREDENTIAL_ENV.contains(&"PI_API_KEY"));
    assert!(CREDENTIAL_ENV.contains(&"ANTHROPIC_API_KEY"));
}

/// The model is text a person typed. It reaches the scripted adapter's
/// probe as an argument, so the shell prints it and never runs it.
#[test]
fn the_scripted_probe_does_not_run_its_model() {
    let model = "x; echo injected $(echo sub) `echo tick`";
    let command = probe_command(crate::Adapter::Fake, model);
    assert!(
        !command[2].contains("injected"),
        "the model is in the script"
    );
    let output = Command::new(&command[0])
        .args(&command[1..])
        .output()
        .expect("sh runs");
    assert_eq!(
        String::from_utf8_lossy(&output.stdout).trim(),
        format!("fake {model}")
    );
}

/// Every run is handed the MCP address and its run token by name.
#[test]
fn a_run_is_handed_the_mcp_variables() {
    for name in ["HULAHOOP_MCP_URL", "HULAHOOP_MCP_TOKEN"] {
        assert!(
            HULAHOOP_ENV.contains(&name),
            "{name} is not in HULAHOOP_ENV"
        );
    }
}

#[test]
fn a_task_has_one_checkout_findable_by_project_and_issue() {
    let project = uuid::Uuid::nil();
    let issue = uuid::Uuid::now_v7();
    let path = checkout_dir(Path::new("/data"), &project.to_string(), &issue);
    assert_eq!(
        path,
        Path::new("/data/checkouts")
            .join(project.to_string())
            .join(issue.to_string())
    );
}

#[test]
fn only_checkouts_named_by_project_and_task_ids_are_owned() {
    let data = Path::new("/data");
    let (p, i) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let owned = checkout_dir(data, &p.to_string(), &i);
    assert!(is_owned_checkout(data, &owned));
    let checkouts = data.join("checkouts");
    for path in [
        checkouts.clone(),
        checkouts.join(p.to_string()),
        owned.join("target"),
        checkouts.join("p").join(i.to_string()),
        checkouts.join(p.to_string()).join("i"),
        checkouts
            .join(p.to_string())
            .join(i.to_string().to_uppercase()),
        data.join("mirrors").join(p.to_string()).join(i.to_string()),
        Path::new("/home/me/src/repo").to_path_buf(),
        checkouts.join(p.to_string()).join("..").join(i.to_string()),
        Path::new("/elsewhere/checkouts")
            .join(p.to_string())
            .join(i.to_string()),
    ] {
        assert!(!is_owned_checkout(data, &path), "{}", path.display());
    }
}

/// A symlink anywhere below the data directory could point a deletion
/// somewhere else, so a checkout reached through one is not owned; a data
/// directory reached through one still owns its checkouts.
#[cfg(unix)]
#[test]
fn a_symlinked_checkout_is_not_owned() {
    let root = env::temp_dir().join(format!("hulahoop-owned-{}", uuid::Uuid::now_v7()));
    let data = root.join("data");
    let (p, i) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let checkout = checkout_dir(&data, &p.to_string(), &i);
    fs::create_dir_all(&checkout).unwrap();
    assert!(is_owned_checkout(&data, &checkout));

    let link = root.join("link");
    symlink(&data, &link).unwrap();
    assert!(is_owned_checkout(
        &link,
        &checkout_dir(&link, &p.to_string(), &i)
    ));
    assert!(is_owned_checkout(&link, &checkout));

    let elsewhere = root.join("elsewhere");
    fs::create_dir_all(&elsewhere).unwrap();
    let other = uuid::Uuid::now_v7();
    symlink(&elsewhere, data.join("checkouts").join(other.to_string())).unwrap();
    assert!(!is_owned_checkout(
        &data,
        &checkout_dir(&data, &other.to_string(), &i)
    ));
    symlink(&elsewhere, checkout_dir(&data, &p.to_string(), &other)).unwrap();
    assert!(!is_owned_checkout(
        &data,
        &checkout_dir(&data, &p.to_string(), &other)
    ));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_files_named_as_gated_are_gated() {
    let gated = vec!["Makefile".to_string(), "flake.nix".to_string()];
    assert_eq!(
        classify_path("./Makefile", &gated),
        PathVerdict::Gated(RunFlag::TouchedContract)
    );
    assert_eq!(classify_path("calc.py", &gated), PathVerdict::Allowed);
}

/// No file is gated by its name alone: a justfile nothing names is code.
#[test]
fn a_file_nothing_names_is_allowed() {
    assert_eq!(classify_path("justfile", &[]), PathVerdict::Allowed);
    assert_eq!(classify_path("flake.nix", &[]), PathVerdict::Allowed);
}

#[test]
fn the_probe_is_the_bare_cli() {
    assert_eq!(
        probe_command(crate::Adapter::Pi, "m"),
        vec!["pi", "--version"]
    );
    assert_eq!(
        probe_command(crate::Adapter::ClaudeCode, "m"),
        vec!["claude", "--version"]
    );
}

#[test]
fn generated_envrc_never_reaches_a_diff() {
    assert!(is_excluded(".envrc"));
    assert!(is_excluded("./.hulahoop/junit.xml"));
    assert!(!is_excluded("justfile"));
}

/// Every repository of a multi-repository project has one reference copy,
/// beside its mirror, named by the repository's id.
#[test]
fn a_repository_has_one_reference_copy_under_the_data_dir() {
    let repo = uuid::Uuid::now_v7();
    assert_eq!(
        reference_dir(Path::new("/data"), &repo),
        Path::new("/data/reference").join(repo.to_string())
    );
    assert_ne!(
        reference_dir(Path::new("/data"), &repo),
        mirror_dir(Path::new("/data"), &repo)
    );
}

#[test]
fn one_line_collapses_whitespace_and_newlines() {
    assert_eq!(
        one_line("  The API\n\n  server,\tin   Rust.  \r\n"),
        "The API server, in Rust."
    );
    assert_eq!(one_line(" \n\t "), "");
}

#[test]
fn one_line_is_cut_to_200_characters_on_a_char_boundary() {
    let long = "é".repeat(300);
    let cut = one_line(&long);
    assert_eq!(cut.chars().count(), 200);
    assert!(cut.chars().all(|c| c == 'é'));
    let exact = "a".repeat(200);
    assert_eq!(one_line(&exact), exact);
}

#[test]
fn readme_summary_takes_the_first_heading_without_its_hashes() {
    assert_eq!(
        readme_summary("\n# Hulahoop\n\ntext"),
        Some("Hulahoop".to_string())
    );
    assert_eq!(
        readme_summary("## Billing API ##\nmore"),
        Some("Billing API".to_string())
    );
}

#[test]
fn readme_summary_skips_badges_and_html() {
    let text = "[![CI](https://ci/badge.svg)](https://ci)\n\
                    ![logo](logo.png)\n\
                    <p align=\"center\">\n\
                    \n\
                    The web client for Hulahoop.\n";
    assert_eq!(
        readme_summary(text),
        Some("The web client for Hulahoop.".to_string())
    );
}

#[test]
fn readme_summary_is_none_for_an_empty_file() {
    assert_eq!(readme_summary(""), None);
    assert_eq!(readme_summary("\n  \n#\n![badge](b.svg)\n"), None);
}

#[test]
fn readme_summary_is_one_line_of_at_most_200_characters() {
    let line = format!("# {}", "word ".repeat(100));
    let summary = readme_summary(&line).unwrap();
    assert!(summary.chars().count() <= 200);
    assert!(!summary.contains('\n'));
}
