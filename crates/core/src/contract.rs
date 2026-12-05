//! The repo contract: the files a repo must carry, the commands Hulahoop runs,
//! and the environment a run is allowed to see.

use crate::RunFlag;
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

/// Preflight for one adapter: the bare command line that shows its CLI can
/// be started. The caller runs it on the PATH the repository's environment
/// gives, so the probe itself names no environment.
pub fn probe_command(adapter: crate::Adapter, model: &str) -> Vec<String> {
    use crate::Adapter;
    match adapter {
        Adapter::Pi => vec!["pi".into(), "--version".into()],
        Adapter::ClaudeCode => vec!["claude".into(), "--version".into()],
        // The scripted adapter has no CLI, so there is nothing to look up on a
        // PATH: the probe is the shell itself.
        // The model is an argument, never part of the script: it is text a
        // person typed, and the shell must not read it as commands.
        Adapter::Fake => vec![
            "sh".into(),
            "-c".into(),
            r#"echo fake "$1""#.into(),
            "sh".into(),
            model.to_string(),
        ],
    }
}

/// Variables Hulahoop sets itself. Passed by name, never inherited wholesale.
pub const HULAHOOP_ENV: [&str; 9] = [
    "HULAHOOP_INPUT",
    "HULAHOOP_RUN_ID",
    "HULAHOOP_AGENT",
    "HULAHOOP_CHECKOUT",
    "HULAHOOP_ARTIFACT_DIR",
    "HULAHOOP_BASE_BOOKMARK",
    "HULAHOOP_PROMPT",
    "HULAHOOP_MCP_URL",
    "HULAHOOP_MCP_TOKEN",
];

/// Adapter credentials that must survive the clean environment.
pub const CREDENTIAL_ENV: [&str; 7] = [
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "OPENAI_API_KEY",
    "OPENAI_BASE_URL",
    "PI_MODEL",
    "CLAUDE_CONFIG_DIR",
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PathVerdict {
    /// Implementation code, free to change.
    Allowed,
    /// A contract file: allowed, but the approval has to acknowledge it.
    Gated(RunFlag),
}

/// Classify one changed path against the files a run's approval has to
/// acknowledge: the ones that define the repository's environment and the ones
/// its setup and format commands name. They change the toolchain or the
/// checks themselves.
pub fn classify_path(path: &str, gated: &[String]) -> PathVerdict {
    let normalized = path.trim_start_matches("./");
    if gated
        .iter()
        .any(|file| file.trim_start_matches("./") == normalized)
    {
        return PathVerdict::Gated(RunFlag::TouchedContract);
    }
    PathVerdict::Allowed
}

/// Paths that must never enter a run diff.
pub fn is_excluded(path: &str) -> bool {
    let p = path.trim_start_matches("./");
    p == ".envrc" || p == ".hulahoop" || p.starts_with(".hulahoop/")
}

/// The one checkout a task works in, shared by every turn of that task:
/// `checkouts/<project>/<issue>`. Keeping it between turns keeps what the
/// project built (target/, node_modules, .venv) so a rework starts warm. It is
/// deleted when the task is merged, closed or cancelled.
pub fn checkout_dir(data_dir: &Path, project: &str, issue: &uuid::Uuid) -> PathBuf {
    data_dir
        .join("checkouts")
        .join(project)
        .join(issue.to_string())
}

/// The Hulahoop-owned clone of a repository's url that every checkout of it is
/// a workspace of.
pub fn mirror_dir(data_dir: &Path, repo_id: &uuid::Uuid) -> PathBuf {
    data_dir.join("mirrors").join(repo_id.to_string())
}

/// The reference copy of a repository: a workspace of its mirror kept at the
/// repository's base, shown read-only to every run of its project.
pub fn reference_dir(data_dir: &Path, repo_id: &uuid::Uuid) -> PathBuf {
    data_dir.join("reference").join(repo_id.to_string())
}

/// The longest a one-line description may be, in characters.
const ONE_LINE_MAX: usize = 200;

/// `text` as one line: every run of whitespace becomes one space, the ends are
/// trimmed, and it is cut to 200 characters.
pub fn one_line(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(ONE_LINE_MAX)
        .collect()
}

/// The line a README opens with: its first line that is not blank, a badge or
/// HTML, without a heading's `#`s, as one line. `None` when there is none.
pub fn readme_summary(text: &str) -> Option<String> {
    text.lines()
        .map(str::trim)
        .filter(|line| {
            !line.starts_with('<') && !line.starts_with("![") && !line.starts_with("[![")
        })
        .map(|line| one_line(line.trim_start_matches('#').trim_end_matches('#')))
        .find(|line| !line.is_empty())
}

/// Whether `path` is a task checkout this data directory owns, and so one a
/// runner may rebuild or delete: exactly `checkouts/<project id>/<task id>`
/// below the data directory, every part of it a plain name, and none of the
/// parts that exist on disk a symlink that could lead somewhere else. The data
/// directory itself is compared by its canonical path, so a data directory
/// reached through a symlink still owns its checkouts.
pub fn is_owned_checkout(data_dir: &Path, path: &Path) -> bool {
    use std::path::Component;
    let canonical = data_dir
        .canonicalize()
        .unwrap_or_else(|_| data_dir.to_path_buf());
    let resolved = resolve_existing(path);
    let Some(rest) = path
        .strip_prefix(data_dir)
        .or_else(|_| path.strip_prefix(&canonical))
        .or_else(|_| resolved.strip_prefix(&canonical))
        .ok()
    else {
        return false;
    };
    let parts: Vec<_> = rest.components().collect();
    let [Component::Normal(checkouts), Component::Normal(project), Component::Normal(issue)] =
        parts.as_slice()
    else {
        return false;
    };
    let is_id = |part: &OsStr| {
        part.to_str()
            .is_some_and(|text| uuid::Uuid::parse_str(text).is_ok_and(|id| id.to_string() == text))
    };
    if *checkouts != "checkouts" || !is_id(project) || !is_id(issue) {
        return false;
    }
    let mut below = canonical;
    for part in [checkouts, project, issue] {
        below.push(part);
        match fs::symlink_metadata(&below) {
            Ok(meta) if meta.file_type().is_symlink() => return false,
            Ok(_) => {}
            // Not there yet: nothing below it can be a symlink either.
            Err(_) => break,
        }
    }
    true
}

/// The path with only its data-directory part canonicalized: the directory three
/// levels up (where `checkouts/<project>/<issue>` hangs), so the same directory
/// reached by two spellings (macOS `/var` and `/private/var`) compares equal.
/// The three parts below are left as written, so a symlink among them is still
/// seen and refused.
fn resolve_existing(path: &Path) -> PathBuf {
    let Some(top) = path.ancestors().nth(3) else {
        return path.to_path_buf();
    };
    let Ok(below) = path.strip_prefix(top) else {
        return path.to_path_buf();
    };
    match top.canonicalize() {
        Ok(top) => top.join(below),
        Err(_) => path.to_path_buf(),
    }
}

pub fn run_artifact_dir(data_dir: &Path, run_id: &uuid::Uuid) -> PathBuf {
    data_dir.join("runs").join(run_id.to_string())
}

/// The empty working directory a run on a task with no repository works in.
/// Private to the run, created fresh before the agent starts and deleted after.
pub fn scratch_dir(data_dir: &Path, run_id: &uuid::Uuid) -> PathBuf {
    data_dir.join("scratch").join(run_id.to_string())
}

pub fn scratch_home(data_dir: &Path, adapter: crate::Adapter) -> PathBuf {
    data_dir.join("home").join(adapter.as_str())
}

pub fn connection_file(data_dir: &Path) -> PathBuf {
    data_dir.join("connection.json")
}

pub fn database_file(data_dir: &Path) -> PathBuf {
    data_dir.join("hulahoop.sqlite")
}

#[cfg(test)]
mod tests {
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
}
