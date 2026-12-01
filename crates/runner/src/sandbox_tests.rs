//! The sandbox's contract, one test per path (Done-when 1). These need the real
//! tool (bwrap on Linux, sandbox-exec on macOS) and fail when it is missing,
//! unless `HULAHOOP_SKIP_SANDBOX_TESTS=1`.

#[cfg(not(target_os = "macos"))]
use crate::sandbox::check_tool;
use crate::sandbox::{check_available, wrap, Profile, TurnPaths};
use std::path::{Path, PathBuf};
use std::process::Command;

struct World {
    root: PathBuf,
    data: PathBuf,
    checkout: PathBuf,
    home: PathBuf,
    artifact: PathBuf,
    mirror: PathBuf,
    cache: PathBuf,
    person_home: PathBuf,
    profile: Profile,
}

fn skip() -> bool {
    std::env::var("HULAHOOP_SKIP_SANDBOX_TESTS").as_deref() == Ok("1")
}

fn world(name: &str) -> Option<World> {
    if skip() {
        return None;
    }
    check_available().expect("the sandbox tool must be available to run these tests");
    let root = std::fs::canonicalize(std::env::temp_dir())
        .unwrap()
        .join(format!("hh-sandbox-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let data = root.join("data");
    let dirs = [
        "secrets",
        "checkouts/task-a",
        "checkouts/task-b",
        "home/runs/run-a",
        "home/runs/run-b",
        "runs/run-a",
        "runs/run-b",
        "mirrors/repo/.git/hooks",
        "mirrors/repo/.jj/repo",
        "cache/repo",
        "cache/other",
    ];
    for d in dirs {
        std::fs::create_dir_all(data.join(d)).unwrap();
    }
    std::fs::create_dir_all(root.join("person/.ssh")).unwrap();
    for f in [
        "secrets/vault.key",
        "hulahoop.sqlite",
        "connection.json",
        "checkouts/task-b/file",
        "home/runs/run-b/secret",
        "mirrors/repo/.git/config",
        "mirrors/repo/README",
    ] {
        std::fs::write(data.join(f), "secret").unwrap();
    }
    std::fs::write(root.join("person/.ssh/id_ed25519"), "secret").unwrap();
    std::fs::create_dir_all(data.join("home/runs/run-a/tmp")).unwrap();
    let mirror = data.join("mirrors/repo");
    let paths = TurnPaths {
        workdir: &data.join("checkouts/task-a"),
        home: &data.join("home/runs/run-a"),
        artifact_dir: &data.join("runs/run-a"),
        mirror: Some(&mirror),
        cache: Some(&data.join("cache/repo")),
    };
    let profile = Profile::for_paths(&paths, &data).unwrap();
    Some(World {
        checkout: data.join("checkouts/task-a"),
        home: data.join("home/runs/run-a"),
        artifact: data.join("runs/run-a"),
        cache: data.join("cache/repo"),
        mirror,
        person_home: root.join("person"),
        data,
        root,
        profile,
    })
}

fn run(w: &World, script: &str) -> bool {
    let argv = vec!["sh".to_string(), "-c".into(), script.to_string()];
    let wrapped = wrap(&w.profile, &w.checkout, &argv).unwrap();
    Command::new(&wrapped[0])
        .args(&wrapped[1..])
        .current_dir(&w.checkout)
        .status()
        .unwrap()
        .success()
}

fn cannot_read(name: &str, pick: impl Fn(&World) -> PathBuf) {
    let Some(w) = world(name) else { return };
    let p = pick(&w);
    assert!(
        !run(&w, &format!("cat '{}' >/dev/null", p.display())),
        "read {p:?}"
    );
}

fn cannot_write(name: &str, pick: impl Fn(&World) -> PathBuf) {
    let Some(w) = world(name) else { return };
    let p = pick(&w);
    assert!(!run(&w, &format!(": > '{}'", p.display())), "wrote {p:?}");
    assert!(
        !p.exists() || std::fs::read_to_string(&p).unwrap_or_default() == "secret",
        "{p:?} changed on the host"
    );
}

fn can_write(name: &str, pick: impl Fn(&World) -> PathBuf) {
    let Some(w) = world(name) else { return };
    let p = pick(&w);
    assert!(
        run(&w, &format!("echo ok > '{}'", p.display())),
        "could not write {p:?}"
    );
    assert_eq!(std::fs::read_to_string(&p).unwrap().trim(), "ok");
}

#[test]
fn reading_the_vault_key_fails() {
    cannot_read("vk", |w| w.data.join("secrets/vault.key"));
}
/// A file the run was handed (a task's attachment, a project's artifact) can be
/// read where the artifact store keeps it, and cannot be changed. Its
/// neighbours in the store, which the run was not handed, stay hidden.
#[test]
fn reading_a_handed_file_works_and_the_rest_of_the_store_stays_hidden() {
    let Some(mut w) = world("handed") else { return };
    let store = w.data.join("artifacts");
    for (dir, name) in [
        ("mine", "prototype.zip"),
        ("mine", "other.md"),
        ("theirs", "spec.md"),
    ] {
        std::fs::create_dir_all(store.join(dir)).unwrap();
        std::fs::write(store.join(dir).join(name), "secret").unwrap();
    }
    let handed = store.join("mine/prototype.zip");
    w.profile.with_reference_files(&[
        handed.clone(),
        // Not in the store, or not there at all: never shown.
        w.data.join("connection.json"),
        store.join("mine/missing.md"),
    ]);
    assert!(run(
        &w,
        &format!("test \"$(cat '{}')\" = secret", handed.display())
    ));
    assert!(
        !run(&w, &format!(": > '{}'", handed.display())),
        "wrote a handed file"
    );
    assert_eq!(std::fs::read_to_string(&handed).unwrap(), "secret");
    for hidden in [
        store.join("mine/other.md"),
        store.join("theirs/spec.md"),
        w.data.join("connection.json"),
    ] {
        assert!(
            !run(&w, &format!("cat '{}' >/dev/null", hidden.display())),
            "read {hidden:?}"
        );
    }
}

#[test]
fn reading_the_database_fails() {
    cannot_read("db", |w| w.data.join("hulahoop.sqlite"));
}
#[test]
fn reading_connection_json_fails() {
    cannot_read("cj", |w| w.data.join("connection.json"));
}
#[test]
fn reading_another_tasks_checkout_fails() {
    cannot_read("oc", |w| w.data.join("checkouts/task-b/file"));
}
#[test]
fn reading_another_runs_home_fails() {
    cannot_read("oh", |w| w.data.join("home/runs/run-b/secret"));
}
#[test]
fn reading_the_persons_ssh_key_fails() {
    cannot_read("ssh", |w| w.person_home.join(".ssh/id_ed25519"));
}
#[test]
fn reading_the_real_host_ssh_dir_fails() {
    let Some(w) = world("realssh") else { return };
    let Some(home) = std::env::var_os("HOME") else {
        return;
    };
    let ssh = Path::new(&home).join(".ssh");
    if !ssh.is_dir() {
        return;
    }
    assert!(!run(&w, &format!("ls '{}' >/dev/null", ssh.display())));
}
#[test]
fn reading_the_mirrors_working_tree_fails() {
    cannot_read("mw", |w| w.mirror.join("README"));
}

#[test]
fn writing_the_data_dir_root_fails() {
    cannot_write("dr", |w| w.data.join("planted"));
}
#[test]
fn writing_the_mirrors_working_tree_fails() {
    cannot_write("mwt", |w| w.mirror.join("planted"));
}
#[test]
fn writing_the_mirrors_git_config_fails() {
    cannot_write("gc", |w| w.mirror.join(".git/config"));
}
#[test]
fn writing_a_mirror_git_hook_fails() {
    cannot_write("gh", |w| w.mirror.join(".git/hooks/pre-push"));
}
#[test]
fn writing_another_repos_cache_fails() {
    cannot_write("oc2", |w| w.data.join("cache/other/x"));
}
#[test]
fn writing_the_root_fails() {
    cannot_write("root", |_| PathBuf::from("/hulahoop-planted"));
}

#[test]
fn writing_the_checkout_works() {
    can_write("wc", |w| w.checkout.join("out.txt"));
}
#[test]
fn writing_the_run_home_works() {
    can_write("wh", |w| w.home.join("out.txt"));
}
#[test]
fn writing_the_run_tmp_works() {
    can_write("wt", |w| w.home.join("tmp/out.txt"));
}
#[test]
fn writing_the_artifact_dir_works() {
    can_write("wa", |w| w.artifact.join("out.txt"));
}
#[test]
fn writing_the_jj_store_works() {
    can_write("wj", |w| w.mirror.join(".jj/repo/op"));
}
#[test]
fn writing_the_repo_cache_works() {
    can_write("wk", |w| w.cache.join("out.txt"));
}

#[cfg(target_os = "linux")]
#[test]
fn proc_shows_only_the_sandboxs_processes() {
    let Some(w) = world("proc") else { return };
    // The host runs far more than a handful of processes; inside, only the shell.
    assert!(run(
        &w,
        "n=$(ls /proc | grep -c '^[0-9][0-9]*$'); [ \"$n\" -le 5 ]"
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn the_argv_has_the_isolation_flags_and_no_new_session() {
    let Some(w) = world("argv") else { return };
    let argv = wrap(&w.profile, &w.checkout, &["true".to_string()]).unwrap();
    for flag in ["--die-with-parent", "--unshare-pid"] {
        assert!(argv.iter().any(|a| a == flag), "missing {flag}: {argv:?}");
    }
    assert!(!argv.iter().any(|a| a == "--new-session"), "{argv:?}");
    let remount = argv.iter().position(|a| a == "--remount-ro").unwrap();
    let last_bind = argv.iter().rposition(|a| a.ends_with("bind")).unwrap();
    assert!(
        remount > last_bind,
        "--remount-ro must come after every bind"
    );
}

#[cfg(target_os = "linux")]
#[test]
fn read_only_over_binds_come_after_the_writable_ones() {
    let Some(w) = world("order") else { return };
    let argv = wrap(&w.profile, &w.checkout, &["true".to_string()]).unwrap();
    let config = w.mirror.join(".git/config").display().to_string();
    let at = |needle: &str, from: usize| {
        argv.iter()
            .enumerate()
            .skip(from)
            .find(|(_, a)| a.as_str() == needle)
            .map(|(i, _)| i)
    };
    let rw = argv
        .iter()
        .position(|a| a == &w.mirror.join(".git").display().to_string())
        .expect("the mirror's .git is bound writable");
    let ro = argv
        .iter()
        .position(|a| a == &config)
        .expect("config bound read-only");
    assert!(ro > rw);
    assert_eq!(argv[ro - 1], "--ro-bind", "{:?}", at("--ro-bind", 0));
}

// On macOS `check_tool` ignores its argument and probes `sandbox-exec`.
#[cfg(not(target_os = "macos"))]
#[test]
fn a_missing_tool_gives_a_clear_error() {
    if skip() {
        return;
    }
    // Naming the tool directly keeps this test off the process environment,
    // which every other test here reads.
    let err = check_tool("/nonexistent/bwrap");
    let msg = format!("{:#}", err.expect_err("a missing tool must fail"));
    assert!(msg.contains("HULAHOOP_AGENT_SANDBOX=off"), "{msg}");
    assert!(msg.contains("HULAHOOP_BWRAP"), "{msg}");
}

#[test]
fn the_fingerprint_names_the_tool() {
    let Some(w) = world("fp") else { return };
    let fp = w.profile.fingerprint();
    let (tool, hex) = fp.split_once(':').unwrap();
    assert!(tool == "bwrap" || tool == "seatbelt", "{fp}");
    assert_eq!(hex.len(), 16, "{fp}");
    let _ = &w.root;
}

/// pnpm reads `pnpm_config_store_dir`, not npm's name for it. Without a store it
/// may write, it makes one in the checkout, and a turn's commit carries it into
/// the pull request. Both names point at the repository's cache.
#[test]
fn pnpm_keeps_its_store_in_the_repositorys_cache_not_the_checkout() {
    let Some(w) = world("pnpm") else { return };
    let confine = crate::sandbox::Confinement::new(w.profile.clone(), &w.home, Some(&w.cache));
    let env = confine.env();
    let store = w.cache.join("pnpm-store").to_string_lossy().to_string();
    for key in ["pnpm_config_store_dir", "npm_config_store_dir"] {
        let value = env.iter().find(|(name, _)| name == key).map(|(_, v)| v);
        assert_eq!(value, Some(&store), "{key}");
    }
    assert!(!Path::new(&store).starts_with(&w.checkout));
}

/// Every repository of the run's project is shown as a reference copy:
/// `reference/<uuid>` under the data directory, readable and never writable.
/// Anything else handed in its place is ignored.
#[test]
fn a_reference_copy_is_readable_and_nothing_else_is_taken_for_one() {
    let Some(mut w) = world("refrepo") else {
        return;
    };
    let id = uuid::Uuid::now_v7().to_string();
    let reference = w.data.join("reference").join(&id);
    std::fs::create_dir_all(reference.join("sub")).unwrap();
    std::fs::write(reference.join("api.txt"), "contract").unwrap();
    let mirror_like = w.data.join("mirrors").join(&id);
    std::fs::create_dir_all(&mirror_like).unwrap();
    std::fs::write(mirror_like.join("file"), "secret").unwrap();
    let not_uuid = w.data.join("reference").join("not-a-uuid");
    std::fs::create_dir_all(&not_uuid).unwrap();
    std::fs::write(not_uuid.join("file"), "secret").unwrap();
    let outside = w.root.join("elsewhere").join("reference").join(&id);
    std::fs::create_dir_all(&outside).unwrap();
    std::fs::write(outside.join("file"), "secret").unwrap();

    let before = w.profile.read.clone();
    w.profile.with_reference_repos(&[
        reference.join("sub"),
        mirror_like.clone(),
        w.data.join("secrets"),
        not_uuid.clone(),
        outside.clone(),
        w.data
            .join("reference")
            .join(uuid::Uuid::now_v7().to_string()),
    ]);
    assert_eq!(
        w.profile.read, before,
        "took a path that is not a reference copy"
    );

    w.profile
        .with_reference_repos(&[reference.clone(), reference.clone()]);
    let canonical = std::fs::canonicalize(&reference).unwrap();
    assert_eq!(
        w.profile.read.iter().filter(|p| **p == canonical).count(),
        1,
        "{:?}",
        w.profile.read
    );
    assert!(run(
        &w,
        &format!(
            "test \"$(cat '{}')\" = contract",
            reference.join("api.txt").display()
        )
    ));
    assert!(
        !run(
            &w,
            &format!("echo x > '{}'", reference.join("new.txt").display())
        ),
        "wrote into a reference copy"
    );
    assert!(!reference.join("new.txt").exists());
    assert!(
        !run(
            &w,
            &format!(": > '{}'", reference.join("api.txt").display())
        ),
        "changed a file of a reference copy"
    );
    assert_eq!(
        std::fs::read_to_string(reference.join("api.txt")).unwrap(),
        "contract"
    );
    for hidden in [
        mirror_like.join("file"),
        not_uuid.join("file"),
        w.data.join("secrets/vault.key"),
    ] {
        assert!(
            !run(&w, &format!("cat '{}' >/dev/null", hidden.display())),
            "read {hidden:?}"
        );
    }
    let _ = std::fs::remove_dir_all(&w.root);
}
