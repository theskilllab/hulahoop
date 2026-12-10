//! Lumi's tools (P9): a `lumi` job whose spec carries `mcp_url` and
//! `mcp_token` gets the endpoint in its environment and the settings in its
//! home, checked for `read_task` first; the token is never written to a file.

use crate::exec::lumi_tools;
use crate::tools_tests::{endpoint, files_under, listed, temp_home};
use hulahoop_core::Adapter;
use serde_json::json;
use std::fs;

const TOKEN: &str = "hlt_0123456789abcdef0123456789abcdef_lumi_signature";

fn base_env() -> Vec<(String, String)> {
    vec![("PATH".to_string(), "/usr/bin".to_string())]
}

/// An old server hands no token: the job runs as it always has.
#[tokio::test]
async fn without_a_token_lumi_gets_no_tools_and_an_untouched_environment() {
    let http = reqwest::Client::new();
    let home = temp_home("none");
    for spec in [
        json!({ "kind": "lumi" }),
        json!({ "kind": "lumi", "mcp_url": "http://127.0.0.1:9/mcp" }),
        json!({ "kind": "lumi", "mcp_url": "http://127.0.0.1:9/mcp", "mcp_token": null }),
    ] {
        let mut env = base_env();
        let tools = lumi_tools::prepare(&http, &spec, Adapter::Pi, &home, &mut env)
            .await
            .unwrap();
        assert!(tools.is_none(), "{spec}");
        assert_eq!(env, base_env(), "{spec}");
    }
    assert!(files_under(&home).is_empty(), "nothing is written");
    let _ = fs::remove_dir_all(home);
}

#[tokio::test]
async fn with_a_token_lumi_gets_the_endpoint_and_no_file_holds_the_token() {
    let http = reqwest::Client::new();
    let (url, seen) = endpoint(200, listed(&["list_tasks", "read_task"])).await;
    for adapter in [Adapter::Pi, Adapter::ClaudeCode] {
        let home = temp_home("token");
        let spec = json!({ "kind": "lumi", "mcp_url": url, "mcp_token": TOKEN });
        let mut env = base_env();
        let tools = lumi_tools::prepare(&http, &spec, adapter, &home, &mut env)
            .await
            .unwrap()
            .expect("tools for a job with a token");
        assert!(tools.skill.is_none(), "Lumi is handed no skill");
        assert!(tools.mcp_config.is_file(), "{}", tools.mcp_config.display());
        assert!(
            env.contains(&("HULAHOOP_MCP_URL".to_string(), url.clone())),
            "{env:?}"
        );
        assert!(
            env.contains(&("HULAHOOP_MCP_TOKEN".to_string(), TOKEN.to_string())),
            "{env:?}"
        );
        assert_eq!(
            home.join(".pi/agent/mcp.json").is_file(),
            adapter == Adapter::Pi
        );
        for file in files_under(&home) {
            let text = fs::read_to_string(&file).unwrap_or_default();
            assert!(!text.contains(TOKEN), "{} holds the token", file.display());
            assert_ne!(file.file_name().unwrap(), "SKILL.md", "{}", file.display());
        }
        let _ = fs::remove_dir_all(home);
    }
    let seen = seen.lock().unwrap();
    assert_eq!(seen.len(), 2, "one check per job");
    assert_eq!(seen[0].1["method"], "tools/list");
}

/// A token the endpoint does not take, or an endpoint without `read_task`,
/// fails the job with a sentence the person can read, without the token.
#[tokio::test]
async fn an_endpoint_lumi_cannot_read_through_fails_the_job() {
    let http = reqwest::Client::new();
    for (status, reply, reason) in [
        (200, listed(&["record_verdict"]), "read_task"),
        (401, json!({ "error": "unauthorized" }), "401"),
    ] {
        let (url, _) = endpoint(status, reply).await;
        let home = temp_home("refused");
        let spec = json!({ "kind": "lumi", "mcp_url": url, "mcp_token": TOKEN });
        let mut env = base_env();
        let error = lumi_tools::prepare(&http, &spec, Adapter::Pi, &home, &mut env)
            .await
            .map(|_| ())
            .unwrap_err()
            .to_string();
        assert!(
            error.starts_with("Lumi could not reach Hulahoop's tools: "),
            "{error}"
        );
        assert!(error.contains(reason), "{error}");
        assert!(!error.contains(TOKEN), "{error}");
        assert!(
            !home.join(".hulahoop-tools").exists(),
            "nothing written after a failed check"
        );
        let _ = fs::remove_dir_all(home);
    }
}
