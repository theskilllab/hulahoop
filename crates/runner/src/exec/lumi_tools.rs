//! Lumi's tools: a question's job reaches Hulahoop's person tools as the
//! asking person, through the endpoint and token its spec carries. It gets
//! the MCP settings and no skill: the `hulahoop` skill speaks of a run's turn,
//! which a question has not.

use crate::tools::{self, RunTools};
use anyhow::{bail, Result};
use hulahoop_core::Adapter;
use serde_json::Value;
use std::path::Path;

/// The tool Lumi cannot answer from what it reads without.
const READ_TOOL: &str = "read_task";

/// Checks the endpoint, puts the address and token in `env` and writes the
/// settings into `home`. `None` when the spec has no endpoint or token (an
/// older server): Lumi then answers without tools. A check that fails fails
/// the job with a sentence the person reads as Lumi's answer.
pub(super) async fn prepare(
    http: &reqwest::Client,
    spec: &Value,
    adapter: Adapter,
    home: &Path,
    env: &mut Vec<(String, String)>,
) -> Result<Option<RunTools>> {
    let given = |key: &str| spec[key].as_str().filter(|value| !value.is_empty());
    let (Some(url), Some(token)) = (given("mcp_url"), given("mcp_token")) else {
        return Ok(None);
    };
    if let Err(reason) = tools::check(http, url, token, READ_TOOL).await {
        bail!("Lumi could not reach Hulahoop's tools: {reason}");
    }
    env.push(("HULAHOOP_MCP_URL".into(), url.to_string()));
    env.push(("HULAHOOP_MCP_TOKEN".into(), token.to_string()));
    Ok(Some(tools::write(home, adapter, url, None)?))
}
