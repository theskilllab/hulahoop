use super::{agent_env, seed_home_from};
use crate::environment;
use serde_json::{json, Value};
use std::path;
use std::path::PathBuf;
use std::{env, fs};

const JWT: &str = "eyJhbGciOiJSUzI1NiJ9.eyJpc3MiOiIxMjMifQ.c2lnbmF0dXJlc2lnbmF0dXJl";

fn temp(name: &str) -> PathBuf {
    let dir = env::temp_dir().join(format!("hulahoop-{name}-{}", uuid::Uuid::now_v7()));
    fs::create_dir_all(&dir).unwrap();
    dir.canonicalize().unwrap()
}

fn env_for(spec: &Value) -> Vec<(String, String)> {
    let root = temp("ghenv");
    let home = root.join("home");
    fs::create_dir_all(&home).unwrap();
    let env = agent_env(spec, &root, &root, &home, None, environment::host()).unwrap();
    let _ = fs::remove_dir_all(root);
    env
}

fn get<'a>(env: &'a [(String, String)], name: &str) -> Option<&'a str> {
    env.iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

#[test]
fn the_scoped_token_is_both_github_token_and_gh_token() {
    let env = env_for(&json!({ "agent_name": "dev", "github_token": "ghs_scoped" }));
    assert_eq!(get(&env, "GITHUB_TOKEN"), Some("ghs_scoped"));
    assert_eq!(get(&env, "GH_TOKEN"), Some("ghs_scoped"));
}

#[test]
fn a_missing_or_empty_token_sets_neither_variable() {
    for spec in [
        json!({ "agent_name": "dev" }),
        json!({ "agent_name": "dev", "github_token": null }),
        json!({ "agent_name": "dev", "github_token": "" }),
    ] {
        let env = env_for(&spec);
        assert_eq!(get(&env, "GITHUB_TOKEN"), None);
        assert_eq!(get(&env, "GH_TOKEN"), None);
    }
}

/// A run is handed the MCP address and its run token, both or neither.
#[test]
fn the_mcp_url_and_run_token_are_both_set_or_neither() {
    let env = env_for(&json!({
        "agent_name": "dev",
        "mcp_url": "http://127.0.0.1:4000/mcp",
        "mcp_token": "hrt_run_token",
    }));
    assert_eq!(
        get(&env, "HULAHOOP_MCP_URL"),
        Some("http://127.0.0.1:4000/mcp")
    );
    assert_eq!(get(&env, "HULAHOOP_MCP_TOKEN"), Some("hrt_run_token"));
    for spec in [
        json!({ "agent_name": "dev" }),
        json!({ "agent_name": "dev", "mcp_url": "http://127.0.0.1:4000/mcp" }),
        json!({ "agent_name": "dev", "mcp_token": "hrt_run_token" }),
        json!({ "agent_name": "dev", "mcp_url": "", "mcp_token": "hrt_run_token" }),
        json!({ "agent_name": "dev", "mcp_url": "http://127.0.0.1:4000/mcp", "mcp_token": "" }),
    ] {
        let env = env_for(&spec);
        assert_eq!(get(&env, "HULAHOOP_MCP_URL"), None, "{spec}");
        assert_eq!(get(&env, "HULAHOOP_MCP_TOKEN"), None, "{spec}");
    }
}

#[test]
fn the_app_jwt_of_a_job_payload_reaches_no_env_entry_or_scratch_file() {
    let spec = json!({
        "agent_name": "dev",
        "github_token": "ghs_scoped",
        "pull": { "app_token": JWT },
        "clone_token": "ghs_clone",
    });
    let env = env_for(&spec);
    assert!(env.iter().all(|(_, value)| !value.contains(JWT)));
    let home = temp("ghhome");
    seed_home_from(&home, None);
    fn walk(dir: &path::Path, found: &mut bool) {
        for entry in fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                walk(&path, found);
            } else if fs::read_to_string(&path).is_ok_and(|text| text.contains(JWT)) {
                *found = true;
            }
        }
    }
    let mut found = false;
    walk(&home, &mut found);
    assert!(!found);
    let _ = fs::remove_dir_all(home);
}
