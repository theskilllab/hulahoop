use super::{contract, host_repository, job_cleanup, job_forget_mirror, job_land, owned_checkout};
use std::path::Path;
use std::process::Command;

fn sh(cwd: &Path, program: &str, args: &[&str]) -> String {
    // CI machines have no jj identity, and jj will not push a commit without one.
    let output = Command::new(program)
        .args(args)
        .current_dir(cwd)
        .env("JJ_USER", "t")
        .env("JJ_EMAIL", "t@example.test")
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// A repository with no url has nothing to clone, and the run says so
/// instead of working in some other directory.
#[tokio::test]
async fn a_repository_without_a_url_fails_clearly() {
    let mirror = std::env::temp_dir().join(format!("hulahoop-mirror-{}", uuid::Uuid::now_v7()));
    let spec = serde_json::json!({
        "repo_path": mirror,
        "clone_url": null,
    });
    let error = host_repository(&spec).await.unwrap_err().to_string();
    assert!(error.contains("no url to clone from"), "{error}");
    assert!(
        !mirror.exists(),
        "nothing is created for a repository without a url"
    );
}

/// The first use clones the url into the mirror through a temporary
/// directory that does not outlive it.
#[tokio::test]
async fn a_mirror_is_cloned_into_place() {
    let root = std::env::temp_dir().join(format!("hulahoop-clone-{}", uuid::Uuid::now_v7()));
    let origin = root.join("origin");
    std::fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "-b", "main"]);
    std::fs::write(origin.join("a.txt"), "one\n").unwrap();
    sh(&origin, "git", &["add", "-A"]);
    sh(
        &origin,
        "git",
        &[
            "-c",
            "user.email=t@example.test",
            "-c",
            "user.name=t",
            "commit",
            "-qm",
            "one",
        ],
    );
    let mirror = root.join("data/mirrors/repo");
    let spec = serde_json::json!({
        "repo_path": mirror,
        "clone_url": origin,
    });
    assert_eq!(host_repository(&spec).await.unwrap(), mirror);
    assert!(mirror.join(".jj").exists() && mirror.join("a.txt").exists());
    // The second use fetches the mirror it has.
    assert_eq!(host_repository(&spec).await.unwrap(), mirror);
    let left: Vec<_> = std::fs::read_dir(root.join("data/mirrors"))
        .unwrap()
        .flatten()
        .map(|entry| entry.file_name())
        .collect();
    assert_eq!(left, vec![std::ffi::OsString::from("repo")]);
    let _ = std::fs::remove_dir_all(&root);
}

/// A checkout is always `checkouts/<project id>/<task id>` under the data
/// directory: ids that are not ids, and a symlink that leads out of it, are
/// refused.
#[test]
fn a_checkout_is_derived_from_ids_and_stays_inside() {
    let data = std::env::temp_dir().join(format!("hulahoop-owned-{}", uuid::Uuid::now_v7()));
    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let ids = |p: &str, i: &str| (serde_json::json!(p), serde_json::json!(i));

    let (p, i) = ids(&project.to_string(), &issue.to_string());
    let checkout = owned_checkout(&data, &p, &i).unwrap();
    assert_eq!(
        checkout,
        data.join("checkouts")
            .join(project.to_string())
            .join(issue.to_string())
    );
    for (p, i) in [
        ids("project", &issue.to_string()),
        ids("../../mirrors", &issue.to_string()),
        ids(&project.to_string(), ""),
    ] {
        assert!(owned_checkout(&data, &p, &i).is_err(), "{p} {i}");
    }

    // A project directory that is a symlink to the mirrors is not a checkout.
    let mirrors = data.join("mirrors");
    std::fs::create_dir_all(&mirrors).unwrap();
    std::fs::create_dir_all(data.join("checkouts")).unwrap();
    std::os::unix::fs::symlink(&mirrors, data.join("checkouts").join(project.to_string())).unwrap();
    let (p, i) = ids(&project.to_string(), &issue.to_string());
    assert!(owned_checkout(&data, &p, &i).is_err());
    let _ = std::fs::remove_dir_all(&data);
}

/// A cleanup deletes the task's checkout under the data directory and
/// nothing else; a payload that names no task is refused.
#[test]
fn a_cleanup_only_deletes_task_checkouts() {
    let data = std::env::temp_dir().join(format!("hulahoop-cleanup-{}", uuid::Uuid::now_v7()));
    let (project, issue) = (uuid::Uuid::now_v7(), uuid::Uuid::now_v7());
    let checkout = data
        .join("checkouts")
        .join(project.to_string())
        .join(issue.to_string());
    let mirror = data.join("mirrors").join("repo");
    std::fs::create_dir_all(checkout.join("target")).unwrap();
    std::fs::create_dir_all(&mirror).unwrap();

    for payload in [
        serde_json::json!({ "checkout": mirror }),
        serde_json::json!({ "project_id": "..", "issue_id": issue }),
        serde_json::json!({ "project_id": project }),
    ] {
        let spec = serde_json::json!({
            "repo_path": data.join("mirrors/none"),
            "payload": payload,
        });
        assert!(job_cleanup(&data, &spec).is_err(), "{payload}");
    }
    assert!(mirror.exists() && checkout.exists());

    // The mirror is not a repository here, so only the directory goes.
    let spec = serde_json::json!({
        "repo_path": data.join("mirrors/none"),
        "payload": { "project_id": project, "issue_id": issue },
    });
    job_cleanup(&data, &spec).expect("cleanup");
    assert!(!checkout.exists());
    // Already gone is done, not an error.
    job_cleanup(&data, &spec).expect("cleanup again");
    let _ = std::fs::remove_dir_all(&data);
}

/// A repository whose url changed loses its mirror and nothing else: the
/// path has to be `mirrors/<repository id>`, whatever the server sent.
#[tokio::test]
async fn forgetting_a_mirror_only_deletes_that_mirror() {
    let data = std::env::temp_dir().join(format!("hulahoop-forget-{}", uuid::Uuid::now_v7()));
    let repo = uuid::Uuid::now_v7();
    let mirror = contract::mirror_dir(&data, &repo);
    let other = contract::mirror_dir(&data, &uuid::Uuid::now_v7());
    std::fs::create_dir_all(mirror.join(".jj")).unwrap();
    std::fs::create_dir_all(&other).unwrap();

    for spec in [
        serde_json::json!({ "repo_path": mirror }),
        serde_json::json!({ "repo_id": repo, "repo_path": other }),
        serde_json::json!({ "repo_id": repo, "repo_path": data }),
        serde_json::json!({ "repo_id": repo, "repo_path": other.join("..").join(repo.to_string()) }),
        serde_json::json!({ "repo_id": repo, "repo_path": format!("mirrors/{repo}") }),
    ] {
        assert!(job_forget_mirror(&data, &spec).await.is_err(), "{spec}");
    }
    assert!(mirror.exists() && other.exists());

    let spec = serde_json::json!({ "repo_id": repo, "repo_path": mirror });
    job_forget_mirror(&data, &spec).await.expect("forget");
    assert!(!mirror.exists() && other.exists());
    // Already gone is done, not an error.
    job_forget_mirror(&data, &spec).await.expect("forget again");
    let _ = std::fs::remove_dir_all(&data);
}

/// A merge without a pull request moves the base forward to the merged
/// head and pushes it, so the remote has the merge; a base that moved on
/// sideways is refused instead of losing its work.
#[test]
fn a_landing_pushes_the_base_forward_only() {
    let root = std::env::temp_dir().join(format!("hulahoop-land-{}", uuid::Uuid::now_v7()));
    let origin = root.join("origin.git");
    std::fs::create_dir_all(&origin).unwrap();
    sh(&origin, "git", &["init", "-q", "--bare", "-b", "main"]);
    let seed = root.join("seed");
    std::fs::create_dir_all(&seed).unwrap();
    sh(&seed, "git", &["init", "-q", "-b", "main"]);
    std::fs::write(seed.join("a.txt"), "one\n").unwrap();
    sh(&seed, "git", &["add", "-A"]);
    let identity = ["-c", "user.email=t@example.test", "-c", "user.name=t"];
    sh(
        &seed,
        "git",
        &[&identity[..], &["commit", "-qm", "one"]].concat(),
    );
    sh(
        &seed,
        "git",
        &["push", "-q", &origin.to_string_lossy(), "main"],
    );

    let mirror = root.join("mirror");
    sh(
        &root,
        "jj",
        &[
            "git",
            "clone",
            "--colocate",
            "--",
            &origin.to_string_lossy(),
            "mirror",
        ],
    );
    // The task's head, on top of main.
    sh(&mirror, "jj", &["new", "main", "-m", "task"]);
    std::fs::write(mirror.join("b.txt"), "b\n").unwrap();
    let head = sh(
        &mirror,
        "jj",
        &["log", "-r", "@", "--no-graph", "-T", "commit_id"],
    );
    sh(&mirror, "jj", &["new"]);

    let spec = serde_json::json!({
        "base_bookmark": "main",
        "payload": { "revision": head },
    });
    let landed = job_land(&mirror, &spec).unwrap();
    assert_eq!(landed["base_revision"].as_str(), Some(head.as_str()));
    assert_eq!(sh(&origin, "git", &["rev-parse", "main"]), head);

    // main moves on elsewhere; an older sibling head cannot land on it.
    sh(&mirror, "jj", &["new", "main-", "-m", "other"]);
    std::fs::write(mirror.join("c.txt"), "c\n").unwrap();
    let sideways = sh(
        &mirror,
        "jj",
        &["log", "-r", "@", "--no-graph", "-T", "commit_id"],
    );
    let spec = serde_json::json!({
        "base_bookmark": "main",
        "payload": { "revision": sideways },
    });
    let error = job_land(&mirror, &spec).unwrap_err();
    assert!(
        format!("{error:#}").contains("could not move forward"),
        "{error:#}"
    );
    assert_eq!(sh(&origin, "git", &["rev-parse", "main"]), head);
    let _ = std::fs::remove_dir_all(&root);
}
