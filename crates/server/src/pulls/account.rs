//! The person's GitHub token, and which client reads a repository: theirs or the App's.

use super::reading::non_empty;
use super::{token_hint, GithubAccount, LinkedRepo, PROVIDER, TOKEN_PROBES_AT_ONCE};
use crate::connectors::KIND_GITHUB_APP;
use crate::engine::Engine;
use crate::github;
use crate::github::{Github, GithubError, TokenScope};
use crate::services::personal_tokens::{NewPersonalToken, PersonalToken};
use crate::services::{PersonalTokenService, PullRequestService};
use anyhow::{anyhow, bail, Result};
use chrono::Utc;
use futures::stream;
use std::future::Future;

impl Engine {
    /// The person's GitHub account, if they gave a token.
    pub async fn github_account(&self) -> Result<Option<GithubAccount>> {
        Ok(self.token_row().await?.map(|row| GithubAccount {
            login: row.login,
            name: row.name,
            avatar_url: row.avatar_url,
            token_hint: row.token_hint,
            validated_at: row.validated_at,
            problems: serde_json::from_str(&row.problems).unwrap_or_default(),
        }))
    }

    /// Checks a token with GitHub, then keeps it sealed. GitHub has to say who
    /// it belongs to, or nothing is stored; what it cannot do in the linked
    /// repositories is stored beside it as plain sentences.
    pub async fn set_github_token(&self, token: &str) -> Result<GithubAccount> {
        let token = token.trim();
        if token.is_empty() {
            bail!("the token is empty");
        }
        let github = Github::new(&self.github_api, token);
        let user = github
            .user()
            .await
            .map_err(|error| anyhow!("GitHub did not accept this token. {error}"))?;
        let login = user["login"]
            .as_str()
            .filter(|login| !login.is_empty())
            .ok_or_else(|| anyhow!("GitHub accepted the token but named no account"))?
            .to_string();

        // A few repositories at a time: one slow repository should not hold the
        // Save button for the length of every other one's probes.
        use futures::StreamExt;
        let probes = stream::iter(self.linked_repos().await?)
            .map(|repo| {
                let github = github.clone();
                async move {
                    let full = repo.full_name();
                    let mut problems = Vec::new();
                    match github.repo(&repo.owner, &repo.name).await {
                        Err(_) => {
                            problems.push(format!("cannot see {full}"));
                            return problems;
                        }
                        Ok(seen) => {
                            let permissions = &seen["permissions"];
                            if permissions.is_object()
                                && permissions["push"].as_bool() != Some(true)
                            {
                                problems.push(format!("cannot merge pull requests in {full}"));
                            }
                        }
                    }
                    if github
                        .can_list_pulls(&repo.owner, &repo.name)
                        .await
                        .is_err()
                    {
                        problems.push(format!("cannot read pull requests in {full}"));
                    }
                    problems
                }
            })
            .buffered(TOKEN_PROBES_AT_ONCE)
            .collect::<Vec<_>>()
            .await;
        let problems: Vec<String> = probes.into_iter().flatten().collect();

        let account = GithubAccount {
            login,
            name: non_empty(&user["name"]),
            avatar_url: non_empty(&user["avatar_url"]),
            token_hint: token_hint(token),
            validated_at: Utc::now(),
            problems,
        };
        let sealed = self.vault()?.seal_string(token)?;
        let user_id = self.db.local_user_id().await?;
        let problems = serde_json::to_string(&account.problems)?;
        PersonalTokenService::new(&self.db)
            .store(
                user_id,
                PROVIDER,
                NewPersonalToken {
                    secret_ciphertext: &sealed,
                    login: &account.login,
                    name: account.name.as_deref(),
                    avatar_url: account.avatar_url.as_deref(),
                    token_hint: &account.token_hint,
                    problems: &problems,
                    validated_at: &account.validated_at.to_rfc3339(),
                },
            )
            .await?;
        // Pending comments keep the name they were written under; with a token
        // they are the person's, not an anonymous "you".
        PullRequestService::new(&self.db)
            .name_comments(&account.login)
            .await?;
        tracing::info!(login = %account.login, "github token stored");
        Ok(account)
    }

    /// Forgets the person's token. Returns whether there was one.
    pub async fn clear_github_token(&self) -> Result<bool> {
        let user_id = self.db.local_user_id().await?;
        PersonalTokenService::new(&self.db)
            .delete(user_id, PROVIDER)
            .await
    }

    pub(super) async fn token_row(&self) -> Result<Option<PersonalToken>> {
        let user_id = self.db.local_user_id().await?;
        PersonalTokenService::new(&self.db)
            .find(user_id, PROVIDER)
            .await
    }

    /// The person's token and login, opened from the vault.
    pub(super) async fn personal_github(&self) -> Result<Option<(Github, String)>> {
        let Some(row) = self.token_row().await? else {
            return Ok(None);
        };
        let token = self.vault()?.open_string(&row.secret_ciphertext)?;
        Ok(Some((Github::new(&self.github_api, &token), row.login)))
    }

    /// A client for reading one repository as the App, with its installation
    /// token for that repository, or none when no App is stored. Tokens are
    /// kept for most of their hour.
    pub(super) async fn app_github(&self, owner: &str, name: &str) -> Result<Option<Github>> {
        if let Some(token) = self.github_cache.app_token(owner, name) {
            return Ok(Some(Github::new(&self.github_api, &token)));
        }
        let Some(jwt) = self.github_token().await? else {
            return Ok(None);
        };
        let token = github::installation_token_at(
            &github::http_client(),
            &self.github_api,
            &jwt,
            owner,
            name,
            &TokenScope::repository(),
        )
        .await?;
        self.github_cache.keep_app_token(owner, name, &token);
        Ok(Some(Github::new(&self.github_api, &token)))
    }

    /// The login the App's own pull requests are authored by, when it is known.
    pub(super) async fn app_bot_login(&self) -> Option<String> {
        self.stored_app(github::PROVIDER, KIND_GITHUB_APP)
            .await
            .ok()
            .flatten()
            .and_then(|app| app.slug)
            .map(|slug| format!("{slug}[bot]"))
    }

    /// Runs `read` with the person's token, falling back to the App when there
    /// is no token or GitHub would not show the repository to it.
    pub(crate) async fn read_github<T, F, Fut>(&self, repo: &LinkedRepo, read: F) -> Result<T>
    where
        F: Fn(Github) -> Fut,
        Fut: Future<Output = Result<T>>,
    {
        let full = repo.full_name();
        if let Some((github, _)) = self.personal_github().await? {
            match read(github).await {
                Ok(value) => return Ok(value),
                Err(error) if GithubError::is_denied(&error) => {
                    tracing::debug!(repo = %full, "the token cannot read this repository: {error:#}");
                    match self.app_github(&repo.owner, &repo.name).await {
                        Ok(Some(app)) => return read(app).await,
                        _ => return Err(error),
                    }
                }
                Err(error) => return Err(error),
            }
        }
        match self.app_github(&repo.owner, &repo.name).await {
            Ok(Some(app)) => read(app).await,
            Ok(None) => bail!("no GitHub access for {full}"),
            Err(error) => bail!("no GitHub access for {full}: {error:#}"),
        }
    }
}
