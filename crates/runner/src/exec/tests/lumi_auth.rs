use super::{
    apply_credential, apply_credential_from, lumi_failure_category, read_home_file, refresh_login,
    refreshed_login, remove_home_file, seed_home_from, HostLogin, LoginFiles, CONNECTOR_MARKER,
};
use serde_json::json;

fn temp(name: &str) -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("hulahoop-{name}-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

/// A connector's login is gone once its run is over, and a host-login run
/// after it starts on the host's own Claude file — even when a killed runner
/// left the connector's files behind, newer than the host's. Pi has no host
/// login: the host's `auth.json` never reaches the run.
#[test]
fn a_connector_login_never_outlives_its_run() {
    let root = temp("leftover");
    let host = root.join("host");
    let home = root.join("home");
    std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
    std::fs::create_dir_all(host.join(".claude")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    std::fs::write(host.join(".pi/agent/auth.json"), "host-pi-login").unwrap();
    std::fs::write(host.join(".claude/.credentials.json"), "host-claude-login").unwrap();

    let connector = json!({ "credential": { "env": [], "files": [
        [".pi/agent/auth.json", "{\"opencode-go\":{\"type\":\"api_key\",\"key\":\"k\"}}"],
        [".claude/.credentials.json", "{\"claudeAiOauth\":{}}"],
    ]}});
    let login = LoginFiles::new(&connector, &home);
    apply_credential_from(&mut Vec::new(), &connector, &home, Some(&host)).unwrap();
    assert!(std::fs::read_to_string(home.join(".pi/agent/auth.json"))
        .unwrap()
        .contains("opencode-go"));
    drop(login);
    assert!(!home.join(".pi/agent/auth.json").exists());
    assert!(!home.join(".claude/.credentials.json").exists());

    // A killed runner never dropped its guard: the connector's files are
    // still here and newer than the host's.
    apply_credential_from(&mut Vec::new(), &connector, &home, Some(&host)).unwrap();
    let empty = json!({ "credential": { "env": [], "files": [] }});
    apply_credential_from(&mut Vec::new(), &empty, &home, Some(&host)).unwrap();
    assert!(
        !home.join(".pi/agent/auth.json").exists(),
        "neither the connector's nor the host's Pi login is left"
    );
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/.credentials.json")).unwrap(),
        "host-claude-login"
    );

    // With no host login at all, the run has none either.
    std::fs::remove_file(host.join(".claude/.credentials.json")).unwrap();
    apply_credential_from(&mut Vec::new(), &connector, &home, Some(&host)).unwrap();
    apply_credential_from(&mut Vec::new(), &empty, &home, Some(&host)).unwrap();
    assert!(!home.join(".claude/.credentials.json").exists());
    assert!(!home.join(".pi/agent/auth.json").exists());
    let _ = std::fs::remove_dir_all(root);
}

/// A host-login run whose CLI refreshed the token leaves the newer login in
/// the home. The next host-login run keeps it: the host's copy holds a
/// refresh token the provider may already have rotated away. Only Claude
/// Code has a host login; a Pi `auth.json` left in the home goes.
#[test]
fn a_host_login_refresh_survives_the_next_host_login_run() {
    let root = temp("host-refresh");
    let host = root.join("host");
    let home = root.join("home");
    for dir in [".claude", ".pi/agent"] {
        std::fs::create_dir_all(host.join(dir)).unwrap();
        std::fs::create_dir_all(home.join(dir)).unwrap();
    }
    std::fs::write(host.join(".claude/.credentials.json"), "host-claude-login").unwrap();
    std::fs::write(home.join(".claude/.credentials.json"), "refreshed-in-a-run").unwrap();
    std::fs::write(host.join(".pi/agent/auth.json"), "host-pi-login").unwrap();
    std::fs::write(home.join(".pi/agent/auth.json"), "refreshed-in-a-run").unwrap();

    let empty = json!({ "credential": { "env": [], "files": [] }});
    apply_credential_from(&mut Vec::new(), &empty, &home, Some(&host)).unwrap();
    assert_eq!(
        std::fs::read_to_string(home.join(".claude/.credentials.json")).unwrap(),
        "refreshed-in-a-run"
    );
    assert!(!home.join(".pi/agent/auth.json").exists());
    let _ = std::fs::remove_dir_all(root);
}

/// Runs have homes of their own that go with them, so a host-login run's
/// refresh is kept in the adapter's cache: the next host-login run starts
/// on it while it is newer than the host's file, a run that left its login
/// alone never puts an older one back, and a connector's login never gets
/// there.
#[test]
fn a_host_login_refresh_outlives_the_run_home() {
    let root = temp("host-cache");
    let (host, cache) = (root.join("host"), root.join("cache"));
    let home = |name: &str| {
        let home = root.join(name);
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        home
    };
    let set_time = |path: &std::path::Path, seconds: u64| {
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(seconds))
            .unwrap();
    };
    let auth = ".claude/.credentials.json";
    std::fs::create_dir_all(host.join(".claude")).unwrap();
    std::fs::write(host.join(auth), "host-login").unwrap();
    set_time(&host.join(auth), 1_000);
    let host_login = json!({ "credential": { "env": [], "files": [] }});

    // The first run starts on the host's file and its harness refreshes it.
    let first = home("first");
    std::fs::write(first.join(auth), "host-login").unwrap();
    let kept = HostLogin::take(&host_login, &first, &cache, Some(&host)).unwrap();
    assert_eq!(
        std::fs::read_to_string(first.join(auth)).unwrap(),
        "host-login"
    );
    std::fs::write(first.join(auth), "refreshed").unwrap();
    kept.keep(&first);
    assert_eq!(
        std::fs::read_to_string(cache.join(auth)).unwrap(),
        "refreshed"
    );
    set_time(&cache.join(auth), 2_000);

    // The next run starts on the refresh; leaving it alone keeps it.
    let second = home("second");
    std::fs::write(second.join(auth), "host-login").unwrap();
    let kept = HostLogin::take(&host_login, &second, &cache, Some(&host)).unwrap();
    assert_eq!(
        std::fs::read_to_string(second.join(auth)).unwrap(),
        "refreshed"
    );
    kept.keep(&second);
    assert_eq!(
        std::fs::read_to_string(cache.join(auth)).unwrap(),
        "refreshed"
    );

    // A person signing in again on the host makes the host's file newer.
    std::fs::write(host.join(auth), "signed-in-again").unwrap();
    set_time(&host.join(auth), 3_000);
    let third = home("third");
    std::fs::write(third.join(auth), "signed-in-again").unwrap();
    HostLogin::take(&host_login, &third, &cache, Some(&host)).unwrap();
    assert_eq!(
        std::fs::read_to_string(third.join(auth)).unwrap(),
        "signed-in-again"
    );

    // A connector run has nothing to do with the cache.
    let connector = json!({ "credential": { "env": [], "files": [[auth, "connector"]] }});
    assert!(HostLogin::take(&connector, &home("fourth"), &cache, Some(&host)).is_none());

    // The shared home of an older runner holding a connector's login is
    // no host login to start on.
    std::fs::write(cache.join(CONNECTOR_MARKER), "").unwrap();
    std::fs::write(cache.join(auth), "old-connector").unwrap();
    set_time(&cache.join(auth), 9_000);
    let fifth = home("fifth");
    std::fs::write(fifth.join(auth), "signed-in-again").unwrap();
    HostLogin::take(&host_login, &fifth, &cache, Some(&host)).unwrap();
    assert_eq!(
        std::fs::read_to_string(fifth.join(auth)).unwrap(),
        "signed-in-again"
    );
    assert!(!cache.join(auth).exists() && !cache.join(CONNECTOR_MARKER).exists());
    let _ = std::fs::remove_dir_all(root);
}

/// Pi has no host login: the login cache neither starts a run on a cached
/// Pi `auth.json` nor keeps one a run rewrote.
#[test]
fn the_host_login_cache_holds_no_pi_login() {
    let root = temp("host-cache-pi");
    let (host, cache, home) = (root.join("host"), root.join("cache"), root.join("home"));
    let auth = ".pi/agent/auth.json";
    for dir in [&host, &cache, &home] {
        std::fs::create_dir_all(dir.join(".pi/agent")).unwrap();
    }
    std::fs::write(host.join(auth), "host-pi-login").unwrap();
    std::fs::write(cache.join(auth), "cached-pi-login").unwrap();
    let file = std::fs::OpenOptions::new()
        .write(true)
        .open(cache.join(auth))
        .unwrap();
    file.set_modified(std::time::SystemTime::now() + std::time::Duration::from_secs(3_600))
        .unwrap();
    let host_login = json!({ "credential": { "env": [], "files": [] }});

    let kept = HostLogin::take(&host_login, &home, &cache, Some(&host)).unwrap();
    assert!(
        !home.join(auth).exists(),
        "a run was started on a cached Pi login"
    );
    std::fs::remove_file(cache.join(auth)).unwrap();
    std::fs::write(home.join(auth), "written-by-the-harness").unwrap();
    kept.keep(&home);
    assert!(
        !cache.join(auth).exists(),
        "a Pi login was kept in the cache"
    );
    let _ = std::fs::remove_dir_all(root);
}

/// Neither a run without a credential nor one with a token-only credential
/// takes the host's Pi `auth.json`; Pi's model catalogue still comes along.
#[test]
fn the_hosts_pi_login_never_reaches_a_run() {
    let root = temp("host-pi");
    let host = root.join("host");
    std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
    std::fs::write(host.join(".pi/agent/auth.json"), "host-pi-login").unwrap();
    std::fs::write(host.join(".pi/agent/models-store.json"), "catalogue").unwrap();
    for (name, spec) in [
        ("none", json!({ "credential": { "env": [], "files": [] }})),
        (
            "token",
            json!({ "credential": { "env": [["ANTHROPIC_OAUTH_TOKEN", "sk-ant-oat"]], "files": [] }}),
        ),
    ] {
        let home = root.join(name);
        std::fs::create_dir_all(&home).unwrap();
        seed_home_from(&home, Some(&host));
        apply_credential_from(&mut Vec::new(), &spec, &home, Some(&host)).unwrap();
        assert!(!home.join(".pi/agent/auth.json").exists(), "{name}");
        assert_eq!(
            std::fs::read_to_string(home.join(".pi/agent/models-store.json")).unwrap(),
            "catalogue",
            "{name}"
        );
    }
    let _ = std::fs::remove_dir_all(root);
}

/// A harness home holds Claude's login and Pi's model catalogue, nothing of the
/// user's own setup — also when an earlier version copied it in, or an
/// agent planted a link to the host's directory.
#[test]
fn a_harness_home_keeps_only_the_login() {
    let root = temp("clean-home");
    let host = root.join("host");
    let home = root.join("home");
    for dir in [".pi/agent/npm", ".pi/agent/skills/x", ".claude/plugins"] {
        std::fs::create_dir_all(host.join(dir)).unwrap();
    }
    for (file, text) in [
        (".pi/agent/auth.json", "pi-login"),
        (".pi/agent/models-store.json", "catalogue"),
        (".pi/agent/settings.json", "{\"packages\":[\"npm:x\"]}"),
        (".pi/agent/AGENTS.md", "personal"),
        (".claude/.credentials.json", "claude-login"),
        (".claude/settings.json", "{\"hooks\":{}}"),
        (".claude/CLAUDE.md", "personal"),
    ] {
        std::fs::write(host.join(file), text).unwrap();
    }
    // What an earlier version (or the harness itself) left in the home.
    std::fs::create_dir_all(home.join(".pi/agent/npm/node_modules")).unwrap();
    std::fs::write(home.join(".pi/agent/settings.json"), "old").unwrap();
    std::fs::create_dir_all(home.join(".claude/skills/y")).unwrap();
    std::fs::write(home.join(".claude.json"), "{\"mcpServers\":{}}").unwrap();

    seed_home_from(&home, Some(&host));
    let names = |dir: &str| {
        let mut names: Vec<String> = std::fs::read_dir(home.join(dir))
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        names.sort();
        names
    };
    assert_eq!(names(".pi/agent"), ["models-store.json"]);
    assert_eq!(names(".claude"), [".credentials.json"]);
    assert!(!home.join(".claude.json").exists());

    // A planted link to the host's `.pi` goes as a link; the host keeps
    // everything it had.
    #[cfg(unix)]
    {
        std::fs::remove_dir_all(home.join(".pi")).unwrap();
        std::os::unix::fs::symlink(host.join(".pi"), home.join(".pi")).unwrap();
        seed_home_from(&home, Some(&host));
        assert!(host.join(".pi/agent/settings.json").exists());
        assert!(host.join(".pi/agent/npm").exists());
        assert!(!std::fs::symlink_metadata(home.join(".pi"))
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(names(".pi/agent"), ["models-store.json"]);
    }
    let _ = std::fs::remove_dir_all(root);
}

/// The agent owns its home. A symlinked `.pi` pointing at the host's login
/// is neither handed back as the connector's login nor deleted through.
#[cfg(unix)]
#[test]
fn a_symlinked_login_directory_is_neither_read_nor_removed_through() {
    let root = temp("symlinked");
    let host = root.join("host");
    let home = root.join("home");
    std::fs::create_dir_all(host.join(".pi/agent")).unwrap();
    std::fs::create_dir_all(&home).unwrap();
    let host_login = json!({"openai-codex": {"type": "oauth", "access": "host", "refresh": "host", "expires": 9}});
    std::fs::write(host.join(".pi/agent/auth.json"), host_login.to_string()).unwrap();
    std::os::unix::fs::symlink(host.join(".pi"), home.join(".pi")).unwrap();

    let spec = json!({ "credential": {
        "env": [],
        "files": [[".pi/agent/auth.json", "{}"]],
        "refresh": {"connector": "codex-sub", "row": uuid::Uuid::now_v7(), "file": ".pi/agent/auth.json",
                    "key": "openai-codex", "format": "pi"},
    }});
    assert!(refreshed_login(&spec, &home).is_none());
    assert!(remove_home_file(&home, ".pi/agent/auth.json").is_err());
    assert!(apply_credential_from(&mut Vec::new(), &spec, &home, None).is_err());
    drop(LoginFiles::new(&spec, &home));
    assert!(
        host.join(".pi/agent/auth.json").exists(),
        "the host login stays"
    );

    // A symlink in the file's own place is removed as a link.
    std::fs::remove_file(home.join(".pi")).unwrap();
    std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
    std::os::unix::fs::symlink(
        host.join(".pi/agent/auth.json"),
        home.join(".pi/agent/auth.json"),
    )
    .unwrap();
    assert!(read_home_file(&home, ".pi/agent/auth.json").is_err());
    remove_home_file(&home, ".pi/agent/auth.json").unwrap();
    assert!(host.join(".pi/agent/auth.json").exists());
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn an_oversized_login_file_is_not_read() {
    let home = temp("oversized");
    std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
    std::fs::write(home.join(".pi/agent/auth.json"), vec![b' '; 65 * 1024]).unwrap();
    assert!(read_home_file(&home, ".pi/agent/auth.json").is_err());
    std::fs::write(home.join(".pi/agent/auth.json"), "{}").unwrap();
    assert_eq!(read_home_file(&home, ".pi/agent/auth.json").unwrap(), "{}");
    let _ = std::fs::remove_dir_all(home);
}

/// A Claude setup token reaches Pi in the environment with no file, and the
/// host's stale `auth.json` must still go, or Pi would sign in as the host.
#[test]
fn a_token_only_credential_still_removes_the_host_login() {
    let home = std::env::temp_dir().join(format!("hulahoop-token-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
    std::fs::write(home.join(".pi/agent/auth.json"), "{\"anthropic\":{}}").unwrap();
    let mut env = Vec::new();
    apply_credential(
        &mut env,
        &json!({ "credential": { "env": [["ANTHROPIC_OAUTH_TOKEN", "sk-ant-oat"]], "files": [] }}),
        &home,
    )
    .unwrap();
    assert!(!home.join(".pi/agent/auth.json").exists());
    assert!(env.contains(&("ANTHROPIC_OAUTH_TOKEN".into(), "sk-ant-oat".into())));
    let _ = std::fs::remove_dir_all(home);
}

/// Only a login the harness changed is handed back, and a Claude Code file
/// is handed back in Pi's entry format.
#[test]
fn a_refreshed_login_is_found_only_when_it_changed() {
    let home = std::env::temp_dir().join(format!("hulahoop-refresh-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&home).unwrap();
    let row = uuid::Uuid::now_v7();
    let written =
        json!({"openai-codex": {"type": "oauth", "access": "a1", "refresh": "r1", "expires": 1}});
    let spec = json!({ "credential": {
        "env": [],
        "files": [[".pi/agent/auth.json", written.to_string()]],
        "refresh": {"connector": "codex-sub", "row": row, "file": ".pi/agent/auth.json",
                    "key": "openai-codex", "format": "pi"},
    }});
    apply_credential(&mut Vec::new(), &spec, &home).unwrap();
    assert!(
        refreshed_login(&spec, &home).is_none(),
        "nothing changed yet"
    );

    let refreshed = json!({"openai-codex": {"type": "oauth", "access": "a2", "refresh": "r2", "expires": 2, "accountId": "acc"}});
    std::fs::write(home.join(".pi/agent/auth.json"), refreshed.to_string()).unwrap();
    let (refresh, entry) = refreshed_login(&spec, &home).expect("a changed login");
    assert_eq!(refresh.connector, "codex-sub");
    assert_eq!(refresh.row, row);
    assert_eq!(entry, refreshed["openai-codex"]);

    let claude = json!({ "credential": {
        "env": [],
        "files": [[".claude/.credentials.json", "{\"claudeAiOauth\":{\"accessToken\":\"a\",\"refreshToken\":\"r\",\"expiresAt\":1}}"]],
        "refresh": {"connector": "claude-sub", "row": row, "file": ".claude/.credentials.json",
                    "key": null, "format": "claude"},
    }});
    apply_credential(&mut Vec::new(), &claude, &home).unwrap();
    std::fs::write(
        home.join(".claude/.credentials.json"),
        "{\"claudeAiOauth\":{\"accessToken\":\"b\",\"refreshToken\":\"s\",\"expiresAt\":9}}",
    )
    .unwrap();
    let (_, entry) = refreshed_login(&claude, &home).expect("a changed Claude login");
    assert_eq!(
        entry,
        json!({"type": "oauth", "access": "b", "refresh": "s", "expires": 9})
    );
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn stored_connector_replaces_host_login_and_passes_its_secret() {
    let home = std::env::temp_dir().join(format!("hulahoop-lumi-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(home.join(".pi/agent")).unwrap();
    std::fs::write(home.join(".pi/agent/auth.json"), "stale-host-login").unwrap();
    let mut env = Vec::new();
    apply_credential(
        &mut env,
        &json!({ "credential": {
            "env": [["ANTHROPIC_API_KEY", "connector-secret"]],
            "files": []
        }}),
        &home,
    )
    .unwrap();
    assert!(!home.join(".pi/agent/auth.json").exists());
    assert!(env.contains(&("ANTHROPIC_API_KEY".into(), "connector-secret".into())));
    let _ = std::fs::remove_dir_all(home);
}

#[test]
fn next_question_uses_rotated_login() {
    let dir = std::env::temp_dir().join(format!("hulahoop-login-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source");
    let destination = dir.join("destination");
    std::fs::write(&source, "first").unwrap();
    refresh_login(&source, &destination, &dir);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&source, "rotated").unwrap();
    refresh_login(&source, &destination, &dir);
    assert_eq!(std::fs::read_to_string(destination).unwrap(), "rotated");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn cli_refreshed_login_survives_older_host_file() {
    let dir = std::env::temp_dir().join(format!("hulahoop-login-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source");
    let destination = dir.join("destination");
    std::fs::write(&source, "expired").unwrap();
    refresh_login(&source, &destination, &dir);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&destination, "cli-rotated").unwrap();
    refresh_login(&source, &destination, &dir);
    assert_eq!(
        std::fs::read_to_string(&destination).unwrap(),
        "cli-rotated"
    );
    std::fs::remove_file(&source).unwrap();
    refresh_login(&source, &destination, &dir);
    assert!(!destination.exists());
    let _ = std::fs::remove_dir_all(dir);
}

#[cfg(unix)]
#[test]
fn login_refresh_rejects_symlinked_destination() {
    let dir = std::env::temp_dir().join(format!("hulahoop-login-{}", uuid::Uuid::now_v7()));
    std::fs::create_dir_all(&dir).unwrap();
    let source = dir.join("source");
    let target = dir.join("checkout-file");
    let destination = dir.join("destination");
    std::fs::write(&source, "host-secret").unwrap();
    std::fs::write(&target, "untouched").unwrap();
    std::os::unix::fs::symlink(&target, &destination).unwrap();
    refresh_login(&source, &destination, &dir);
    assert_eq!(std::fs::read_to_string(target).unwrap(), "untouched");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn diagnostics_expose_a_category_without_the_private_error() {
    let error = lumi_failure_category("Invalid API key: secret-value", "");
    assert!(error.contains("authentication"));
    assert!(!error.contains("secret-value"));
    assert!(lumi_failure_category("rate limit 429", "").contains("rate limit"));
}
