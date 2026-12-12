//! The base branch of a linked repository that has no commits at all: one
//! empty first commit, pushed so tasks have something to branch from.

use super::*;
use hulahoop_core::{commit_email, commit_name};

/// Creates `base` on the repository's remote when the remote has no refs at
/// all, and says whether it did. A remote with any ref is never pushed to: the
/// decision is made from what the remote says now, so a repository that got a
/// commit from elsewhere in the meantime keeps its own history.
pub(super) fn create_base(repo_path: &Path, spec: &Value, base: &str) -> Result<bool> {
    let url = spec["clone_url"].as_str().unwrap_or_default().trim();
    if url.is_empty() {
        return Ok(false);
    }
    let token = spec["clone_token"].as_str();
    let refs = git(repo_path, token, &["ls-remote", "--", url], &[])
        .context("asking the remote which branches it has")?;
    if !refs.trim().is_empty() {
        return Ok(false);
    }
    let commit = empty_commit(repo_path, spec)?;
    let target = format!("{commit}:refs/heads/{base}");
    git(repo_path, token, &["push", "--", url, &target], &[]).map_err(|reason| {
        anyhow!("This repository is empty and `{base}` could not be created: {reason:#}")
    })?;
    Ok(true)
}

/// One commit with git's empty tree and no parent, by the GitHub app the
/// server names (or the fallback identity every Hulahoop commit has).
fn empty_commit(repo_path: &Path, spec: &Value) -> Result<String> {
    let id = spec["commit_app_id"].as_str();
    let slug = spec["commit_app_slug"].as_str();
    let name = commit_name(slug, None);
    let email = commit_email(id, slug, None);
    let identity = [
        ("GIT_AUTHOR_NAME", name.clone()),
        ("GIT_AUTHOR_EMAIL", email.clone()),
        ("GIT_COMMITTER_NAME", name),
        ("GIT_COMMITTER_EMAIL", email),
    ];
    let tree = git(repo_path, None, &["mktree"], &[])?;
    git(
        repo_path,
        None,
        &["commit-tree", tree.trim(), "-m", "Initial commit"],
        &identity,
    )
    .map(|commit| commit.trim().to_string())
}

/// Runs git in `dir` with empty stdin, the token's auth when there is one and
/// `env`, for at most [`NETWORK_TIMEOUT`]; its stdout, or its stderr as the
/// error.
fn git(dir: &Path, token: Option<&str>, args: &[&str], env: &[(&str, String)]) -> Result<String> {
    let mut command = Command::new("git");
    command
        .args(args)
        .current_dir(dir)
        .envs(env.iter().map(|(key, value)| (*key, value)));
    if let Some(token) = token {
        command.envs(git_auth(token));
    }
    let output = output_within(&mut command, NETWORK_TIMEOUT)
        .with_context(|| format!("running git {args:?}"))?;
    if !output.status.success() {
        bail!("{}", String::from_utf8_lossy(&output.stderr).trim());
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}
