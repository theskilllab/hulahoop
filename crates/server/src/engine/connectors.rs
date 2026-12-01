//! Connectors and credentials: what is stored, which login a run is given, the
//! GitHub tokens and commit identity that come from them, and a repository's
//! description as its host gives it.

use super::*;

impl Engine {
    /// Every provider the screen offers, stored or not. "Available" and
    /// "connected" are two different answers, and only a complete list shows both.
    pub const ENTRIES: [crate::connectors::Entry; 7] = crate::connectors::ENTRIES;

    pub(crate) fn vault(&self) -> Result<crate::vault::Vault> {
        crate::vault::Vault::open(&self.db.data_dir)
    }

    async fn connector_row(&self, provider: &str, kind: &str) -> Result<Option<ConnectorRow>> {
        Ok(sqlx::query_as::<_, ConnectorRow>(
            "select * from connectors where provider = ? and kind = ?",
        )
        .bind(provider)
        .bind(kind)
        .fetch_optional(&self.db.pool)
        .await?)
    }

    /// One field out of the stored payload. Each field is sealed on its own, so
    /// reading the app id never requires opening the private key.
    pub(crate) fn open_field(
        vault: &crate::vault::Vault,
        payload: &str,
        field: &str,
    ) -> Option<String> {
        let sealed = Self::payload_field(payload, field)?;
        vault.open_string(&sealed).ok()
    }

    /// One sealed field out of a stored payload. Payloads written before the envelope
    /// was JSON look like `{"app_id":v1:…,"private_key":v1:…}`, with the ciphertexts
    /// unquoted; a GitHub app stored then is still worth reading, and asking the user
    /// to paste a working key again because of a formatting change is a bad trade.
    fn payload_field(payload: &str, field: &str) -> Option<String> {
        if let Ok(map) = serde_json::from_str::<serde_json::Value>(payload) {
            return map.get(field)?.as_str().map(str::to_string);
        }
        let head = format!("\"{field}\":");
        let start = payload.find(&head)? + head.len();
        let rest = &payload[start..];
        let end = rest.find([',', '}']).unwrap_or(rest.len());
        let value = rest[..end].trim().trim_matches('"');
        if value.is_empty() {
            return None;
        }
        Some(value.to_string())
    }

    pub(super) fn sealed_payload(fields: &[(&str, String)]) -> String {
        let mut map = serde_json::Map::new();
        for (name, value) in fields {
            map.insert(
                (*name).to_string(),
                serde_json::Value::String(value.clone()),
            );
        }
        serde_json::Value::Object(map).to_string()
    }

    /// The stored app's credentials, or `None` when nothing is stored or the
    /// vault cannot open what is stored. An unreadable credential is a reason to
    /// refuse work, not a reason to guess.
    pub(crate) async fn stored_app(&self, provider: &str, kind: &str) -> Result<Option<StoredApp>> {
        let Some(row) = self.connector_row(provider, kind).await? else {
            return Ok(None);
        };
        let vault = self.vault()?;
        let (Some(app_id), Some(private_key)) = (
            Self::open_field(&vault, &row.secret_ciphertext, "app_id"),
            Self::open_field(&vault, &row.secret_ciphertext, "private_key"),
        ) else {
            return Ok(None);
        };
        Ok(Some(StoredApp {
            app_id,
            private_key,
            slug: row.label,
            updated_at: row.updated_at,
        }))
    }

    /// Every secret field of one entry's row, opened. `None` when the entry has
    /// no row.
    pub(crate) async fn secrets(
        &self,
        entry: &crate::connectors::Entry,
    ) -> Result<Option<Secrets>> {
        let Some(row) = self.connector_row(entry.provider, entry.kind).await? else {
            return Ok(None);
        };
        let vault = self.vault()?;
        let open = |field| Self::open_field(&vault, &row.secret_ciphertext, field);
        Ok(Some(Secrets {
            row: row.id,
            secret: open("secret"),
            token: open("token"),
            contents: open("contents"),
            oauth: open("oauth"),
        }))
    }

    /// What a run of this adapter authenticates with: a key in the environment, or
    /// a login file. `connector` is the entry the agent chose, which matters where
    /// a harness offers more than one; an empty one takes whatever is connected,
    /// subscription first. A Pi run also needs its `model`, because the model's
    /// provider decides which entry can serve it.
    pub async fn agent_credential(
        &self,
        adapter: hulahoop_core::Adapter,
        connector: Option<&str>,
        model: Option<&str>,
    ) -> Result<Credential> {
        let chosen = connector
            .filter(|id| !id.is_empty())
            .and_then(crate::connectors::entry)
            .filter(|entry| {
                crate::connectors::for_adapter(adapter)
                    .iter()
                    .any(|offered| offered.id == entry.id)
            });
        match adapter {
            hulahoop_core::Adapter::Pi => self.pi_credential(chosen, model).await,
            _ => self.claude_code_credential(adapter, chosen).await,
        }
    }

    /// Claude Code takes the chosen entry or, with none, the first connected one.
    async fn claude_code_credential(
        &self,
        adapter: hulahoop_core::Adapter,
        chosen: Option<&'static crate::connectors::Entry>,
    ) -> Result<Credential> {
        let candidates = match chosen {
            Some(entry) => vec![entry],
            None => crate::connectors::for_adapter(adapter),
        };
        for entry in candidates {
            let Some(secrets) = self.fresh_secrets(entry).await? else {
                continue;
            };
            let credential = crate::connectors::claude_code_credential(entry, &secrets);
            if !credential.is_empty() {
                return Ok(credential);
            }
        }
        Ok(Credential::default())
    }

    /// Pi's precedence while both paths exist: the agent's choice when it serves
    /// the model's provider, then that provider's own entries, then the stored Pi
    /// login, then nothing — which leaves the run on the host login. A choice
    /// that cannot serve the model (a Claude key for an OpenCode model) is
    /// ignored rather than failing the run, and so is a chosen entry that is not
    /// connected: the provider's other entries are the next best answer.
    async fn pi_credential(
        &self,
        chosen: Option<&'static crate::connectors::Entry>,
        model: Option<&str>,
    ) -> Result<Credential> {
        let pi_login = crate::connectors::entry(crate::connectors::PI);
        if let Some(entry) = chosen.filter(|entry| entry.provider == crate::connectors::PI) {
            return self.pi_login_credential(entry).await;
        }
        let provider = model.and_then(crate::connectors::pi_provider_of);
        let mut candidates: Vec<&'static crate::connectors::Entry> = chosen
            .filter(|entry| entry.pi_provider.is_some() && entry.pi_provider == provider)
            .into_iter()
            .collect();
        if let Some(provider) = provider {
            candidates.extend(crate::connectors::for_pi_provider(provider));
        }
        for entry in candidates {
            let Some(secrets) = self.fresh_secrets(entry).await? else {
                continue;
            };
            let credential = crate::connectors::pi_credential(entry, &secrets);
            if !credential.is_empty() {
                return Ok(credential);
            }
        }
        match pi_login {
            Some(entry) => self.pi_login_credential(entry).await,
            None => Ok(Credential::default()),
        }
    }

    /// A row's secrets, with its OAuth login refreshed first when it is about
    /// to expire. Pi and Claude Code refresh an expired token themselves, and
    /// providers rotate the refresh token on every use, so two runs (or the Lumi
    /// lane beside a run) refreshing the same login would spend one refresh
    /// token twice and lose the login. Refreshing here, one claim at a time per
    /// row, hands every run a token with at least half an hour left. A refresh
    /// that fails leaves the run on the stored login, as before.
    async fn fresh_secrets(
        &self,
        entry: &'static crate::connectors::Entry,
    ) -> Result<Option<Secrets>> {
        let Some(secrets) = self.secrets(entry).await? else {
            return Ok(None);
        };
        let Some(key) = entry.pi_provider else {
            return Ok(Some(secrets));
        };
        if secrets.refreshing_entry().is_none() {
            return Ok(Some(secrets));
        }
        let lock = {
            let mut locks = self
                .refresh_locks
                .lock()
                .map_err(|_| anyhow!("refresh locks poisoned"))?;
            locks.entry(secrets.row).or_default().clone()
        };
        let _turn = lock.lock().await;
        // Another claim may have refreshed this login while this one waited.
        let Some(secrets) = self.secrets(entry).await? else {
            return Ok(None);
        };
        let Some(login) = secrets.refreshing_entry() else {
            return Ok(Some(secrets));
        };
        let expires = hulahoop_core::credential::oauth_expires(&login);
        if expires.is_some_and(|expires| expires > now_ms() + REFRESH_AHEAD_MS) {
            return Ok(Some(secrets));
        }
        match self.refresh_centrally(entry, key, &secrets, &login).await {
            Ok(true) => self.secrets(entry).await,
            Ok(false) => Ok(Some(secrets)),
            Err(error) => {
                // The error names a step, never the login: nothing from Pi's
                // output or the file is put in it.
                tracing::warn!(connector = entry.id, %error, "could not refresh a login before a run; the run gets the stored one");
                Ok(Some(secrets))
            }
        }
    }

    /// Refresh one login with `pi auth print-bearer-token`, in a private home
    /// holding only that login, and store what Pi wrote back. The token Pi
    /// prints is discarded unread. Whether a newer login was stored.
    async fn refresh_centrally(
        &self,
        entry: &'static crate::connectors::Entry,
        key: &str,
        secrets: &Secrets,
        login: &serde_json::Value,
    ) -> Result<bool> {
        let home = crate::signin::private_home(&self.db.data_dir, "refresh")?;
        let refreshed = self.run_refresh(&home, key, login).await;
        let _ = std::fs::remove_dir_all(&home);
        let refreshed = refreshed?;
        if refreshed == *login {
            return Ok(false);
        }
        self.store_refreshed_oauth(entry.id, secrets.row, &refreshed)
            .await
    }

    async fn run_refresh(
        &self,
        home: &std::path::Path,
        key: &str,
        login: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        use std::io::Write;
        use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
        let auth = home.join(hulahoop_core::credential::PI_AUTH_FILE);
        let directory = auth.parent().ok_or_else(|| anyhow!("no login directory"))?;
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(directory)?;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&auth)?
            .write_all(serde_json::json!({ key: login }).to_string().as_bytes())?;
        let mut command = tokio::process::Command::new(&self.pi_bin);
        command
            .args([
                "auth",
                "print-bearer-token",
                "--provider",
                key,
                "--min-expiry",
                "30m",
            ])
            .env_clear()
            .env("HOME", home)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("NO_COLOR", "1")
            .envs(crate::signin::pass_through_env())
            .current_dir(home)
            .stdin(std::process::Stdio::null())
            // The bearer token itself: never read, never logged.
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true);
        let status = tokio::time::timeout(REFRESH_TIMEOUT, command.status())
            .await
            .map_err(|_| anyhow!("pi did not refresh within {REFRESH_TIMEOUT:?}"))?
            .map_err(|error| anyhow!("could not start pi: {}", error.kind()))?;
        if !status.success() {
            bail!("pi exited with {status}");
        }
        let written = std::fs::read(&auth)?;
        if written.len() > 64 * 1024 {
            bail!("pi wrote an oversized login file");
        }
        let written: serde_json::Value = serde_json::from_slice(&written)
            .map_err(|_| anyhow!("pi wrote an unreadable login file"))?;
        written
            .get(key)
            .cloned()
            .ok_or_else(|| anyhow!("pi's login file lost the provider"))
    }

    async fn pi_login_credential(
        &self,
        entry: &'static crate::connectors::Entry,
    ) -> Result<Credential> {
        let Some(secrets) = self.secrets(entry).await? else {
            return Ok(Credential::default());
        };
        let credential = crate::connectors::pi_login_credential(entry, &secrets);
        Ok(if credential.is_empty() {
            Credential::default()
        } else {
            credential
        })
    }

    /// Whether a stored secret can still act is the only honest definition of
    /// "connected": an app whose key cannot sign is not the app it claims to be,
    /// and a key the CLI would reject is not a login.
    pub async fn connections(&self) -> Result<Vec<Connection>> {
        let mut connections = Vec::with_capacity(Self::ENTRIES.len());
        let vault = self.vault()?;
        for entry in &crate::connectors::ENTRIES {
            let row = self.connector_row(entry.provider, entry.kind).await?;
            connections.push(Self::connection_of(entry, row.as_ref(), &vault));
        }
        Ok(connections)
    }

    fn connection_of(
        entry: &crate::connectors::Entry,
        row: Option<&ConnectorRow>,
        vault: &crate::vault::Vault,
    ) -> Connection {
        let (connected, app_id) = match row {
            None => (false, None),
            Some(row) => {
                let open = |field| Self::open_field(vault, &row.secret_ciphertext, field);
                let app_id = open("app_id");
                let private_key = open("private_key");
                // Sealed and openable is what every entry can prove locally;
                // a github app has one more answer, whether the key parses.
                let openable = app_id.is_some()
                    || private_key.is_some()
                    || ["secret", "token", "contents", "oauth"]
                        .into_iter()
                        .any(|field| open(field).is_some());
                let signs = private_key.as_deref().is_none_or(crate::github::can_sign);
                (openable && signs, if openable { app_id } else { None })
            }
        };
        Connection {
            id: entry.id.to_string(),
            provider: entry.provider.to_string(),
            kind: entry.kind.to_string(),
            group: entry.group.to_string(),
            name: entry.name.to_string(),
            icon: entry.icon.to_string(),
            desc: entry.desc.to_string(),
            enables: entry.enables.to_string(),
            connected,
            app_id,
            label: row.and_then(|row| row.label.clone()),
            connected_at: row.map(|row| row.updated_at),
            plans: crate::connectors::plans(entry.id)
                .iter()
                .map(|plan| ConnectorPlan {
                    id: plan.id.to_string(),
                    name: plan.name.to_string(),
                })
                .collect(),
            plan: row.and_then(|row| row.plan.clone()),
            harnesses: crate::connectors::harnesses(entry.id)
                .into_iter()
                .map(str::to_string)
                .collect(),
        }
    }

    /// The Pi providers a connected entry serves, for the model list. A row
    /// holding a secret field counts; nothing is opened, so the model list
    /// costs one query rather than a decryption per field.
    pub async fn connected_pi_providers(&self) -> Result<Vec<&'static str>> {
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("select provider, kind, secret_ciphertext from connectors")
                .fetch_all(&self.db.pool)
                .await?;
        let mut providers = Vec::new();
        for (provider, kind, payload) in rows {
            let Some(pi_provider) =
                crate::connectors::find(&provider, &kind).and_then(|entry| entry.pi_provider)
            else {
                continue;
            };
            let holds_secret = ["secret", "token", "contents", "oauth"]
                .into_iter()
                .any(|field| Self::payload_field(&payload, field).is_some());
            if holds_secret && !providers.contains(&pi_provider) {
                providers.push(pi_provider);
            }
        }
        // The entries' order, so the list does not depend on row order.
        providers.sort_by_key(|provider| {
            crate::connectors::ENTRIES
                .iter()
                .position(|entry| entry.pi_provider == Some(*provider))
        });
        Ok(providers)
    }

    /// Forget a stored credential. The loop stops acting as that provider, so the
    /// next attempt goes back to what the machine has until one is stored again.
    /// The plan goes with the row.
    pub async fn clear_connection(&self, id: &str) -> Result<Connection> {
        let entry =
            crate::connectors::entry(id).ok_or_else(|| anyhow!("unknown connector `{id}`"))?;
        sqlx::query("delete from connectors where provider = ? and kind = ?")
            .bind(entry.provider)
            .bind(entry.kind)
            .execute(&self.db.pool)
            .await?;
        Ok(Self::connection_of(entry, None, &self.vault()?))
    }

    /// Store a row's secret, replacing whatever it held. A replaced secret gets a
    /// new row id, so a run still holding the old login cannot hand a refreshed
    /// copy of it back over the new one.
    pub(super) async fn write_connector(
        &self,
        provider: &str,
        kind: &str,
        payload: &str,
        label: Option<&str>,
    ) -> Result<()> {
        let now = crate::db::now_rfc3339();
        sqlx::query(
            "insert into connectors (id, provider, kind, secret_ciphertext, label, created_at, updated_at)
             values (?, ?, ?, ?, ?, ?, ?)
             on conflict(provider, kind) do update set
                 id = excluded.id,
                 secret_ciphertext = excluded.secret_ciphertext,
                 label = excluded.label,
                 updated_at = excluded.updated_at",
        )
        .bind(Uuid::now_v7())
        .bind(provider)
        .bind(kind)
        .bind(payload)
        .bind(label)
        .bind(&now)
        .bind(&now)
        .execute(&self.db.pool)
        .await?;
        Ok(())
    }

    /// Store (or replace) a GitHub app. The key is sealed before it reaches the
    /// database, and the app id with it: both identify the account the loop can
    /// act as, so neither belongs in a page a backup would copy in the clear.
    pub async fn set_github_app(&self, app_id: &str, private_key: &str) -> Result<Connection> {
        let app_id = app_id.trim();
        let private_key = private_key.trim();
        if app_id.is_empty() {
            bail!("a github app needs an app id; GitHub shows it next to the app name");
        }
        if private_key.is_empty() {
            bail!("a github app needs its private key; GitHub generates the .pem once");
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[
            ("app_id", vault.seal_string(app_id)?),
            ("private_key", vault.seal_string(private_key)?),
        ]);
        self.write_connector(
            crate::github::PROVIDER,
            crate::connectors::KIND_GITHUB_APP,
            &payload,
            None,
        )
        .await?;
        self.refresh_slug(app_id, private_key).await;
        self.connection("github").await
    }

    /// Store an API key for an agent CLI. The key is sealed like every other
    /// secret, and the adapter it belongs to decides where it goes.
    pub async fn set_agent_key(&self, id: &str, key: &str) -> Result<Connection> {
        let entry = crate::connectors::entry(id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))?
            .to_owned();
        let key = key.trim();
        if key.is_empty() {
            bail!(
                "a key is required; the CLI uses it as {} credentials",
                entry.provider
            );
        }
        if entry.kind != crate::connectors::KIND_API_KEY {
            bail!("`{}` takes a login, not an API key", entry.name);
        }
        if entry.id == crate::decision::ENTRY {
            // One small question before anything is stored: a key that does
            // not work must not look connected. The model already chosen is
            // kept, so pasting a new key does not reset it.
            let chosen: Option<String> =
                sqlx::query_scalar("select plan from connectors where provider = ? and kind = ?")
                    .bind(entry.provider)
                    .bind(entry.kind)
                    .fetch_optional(&self.db.pool)
                    .await?
                    .flatten();
            crate::decision::Model {
                source: crate::decision::Source::OpenRouter,
                base: self.decision_api.clone(),
                key: key.to_string(),
                model: chosen.unwrap_or_else(|| crate::decision::DEFAULT_MODEL.to_string()),
                timeout: self.decision_timeout,
                input_price: None,
            }
            .check()
            .await?;
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("secret", vault.seal_string(key)?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some("api key"))
            .await?;
        self.connection(entry.id).await
    }

    /// Store the credentials file a CLI wrote when it logged in. The contents are
    /// copied into every run's scratch home, so a subscription is used by a run and
    /// never by the host.
    pub async fn set_agent_subscription(&self, id: &str, contents: &str) -> Result<Connection> {
        let entry = crate::connectors::entry(id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))?
            .to_owned();
        let contents = contents.trim();
        if !contents.starts_with('{') {
            bail!("paste the contents of the credentials file, which is JSON starting with `{{`");
        }
        if entry.kind != crate::connectors::KIND_SUBSCRIPTION {
            bail!("`{}` takes an API key, not a login", entry.name);
        }
        let Some(path) = crate::connectors::credentials_file(entry.provider) else {
            bail!("`{}` does not take a credentials file", entry.name);
        };
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("contents", vault.seal_string(contents)?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some(path))
            .await?;
        self.connection(entry.id).await
    }

    /// Store a token a login minted, for the CLIs that accept one in the
    /// environment. `claude setup-token` is the case this exists for: a token that
    /// lasts a year and rotates nothing, unlike the session file it replaces.
    pub async fn set_agent_token(&self, id: &str, token: &str) -> Result<Connection> {
        let entry = crate::connectors::entry(id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))?
            .to_owned();
        let token = token.trim();
        if token.len() < 20 {
            bail!("that does not look like a token; `claude setup-token` prints one line");
        }
        if entry.id != "claude-sub" {
            bail!("`{}` does not take a token", entry.name);
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("token", vault.seal_string(token)?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some("oauth token"))
            .await?;
        self.connection(entry.id).await
    }

    /// Seal the OAuth entry a sign-in produced. A new sign-in replaces the row's
    /// whole secret, a setup token or a pasted file included, so the newest login
    /// is the one runs use.
    pub(crate) async fn set_agent_oauth(
        &self,
        id: &str,
        oauth: &serde_json::Value,
        label: &str,
    ) -> Result<Connection> {
        let entry =
            crate::connectors::entry(id).ok_or_else(|| anyhow!("unknown connector `{id}`"))?;
        if !hulahoop_core::credential::is_oauth(oauth) {
            bail!("the sign-in did not produce an OAuth login");
        }
        let vault = self.vault()?;
        let payload = Self::sealed_payload(&[("oauth", vault.seal_string(&oauth.to_string())?)]);
        self.write_connector(entry.provider, entry.kind, &payload, Some(label))
            .await?;
        self.connection(entry.id).await
    }

    /// Keep the token a harness refreshed during a run (or a central refresh
    /// produced). Only the row the run was given, only a login shaped like one
    /// (`{type: "oauth", access, refresh, expires, accountId?, email?,
    /// scopes?}`, other fields dropped) that expires in the future but within
    /// 30 days, and only one that expires later than the stored login: two runs
    /// that refreshed the same subscription race, and the newest token wins. The
    /// refreshed fields are laid over the stored entry, so an account id or an
    /// email the refresh did not repeat survives. `updated_at` stays: it is when
    /// the person connected, not when a token rotated. Returns whether the entry
    /// was stored.
    pub async fn store_refreshed_oauth(
        &self,
        connector: &str,
        row_id: Uuid,
        oauth: &serde_json::Value,
    ) -> Result<bool> {
        let entry = crate::connectors::entry(connector)
            .ok_or_else(|| anyhow!("unknown connector `{connector}`"))?;
        let Some(refreshed) = crate::connectors::checked_oauth(oauth, now_ms()) else {
            return Ok(false);
        };
        let Some(row) = self.connector_row(entry.provider, entry.kind).await? else {
            return Ok(false);
        };
        if row.id != row_id {
            return Ok(false);
        }
        let vault = self.vault()?;
        let stored = Self::open_field(&vault, &row.secret_ciphertext, "oauth")
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok());
        let newer = match (
            stored
                .as_ref()
                .and_then(hulahoop_core::credential::oauth_expires),
            refreshed
                .get("expires")
                .and_then(|expires| expires.as_f64()),
        ) {
            (Some(stored), Some(new)) => new > stored as f64,
            (Some(_), None) => false,
            (None, _) => true,
        };
        if !newer {
            return Ok(false);
        }
        let merged = crate::connectors::merge_oauth(stored.as_ref(), refreshed);
        let mut payload: serde_json::Map<String, serde_json::Value> =
            serde_json::from_str(&row.secret_ciphertext).unwrap_or_default();
        payload.insert(
            "oauth".into(),
            serde_json::Value::String(vault.seal_string(&merged.to_string())?),
        );
        // Compare-and-swap on the old payload, so a sign-in or another hand-back
        // that landed in between is never overwritten by this one.
        let stored = sqlx::query(
            "update connectors set secret_ciphertext = ?
              where id = ? and secret_ciphertext = ?",
        )
        .bind(serde_json::Value::Object(payload).to_string())
        .bind(row.id)
        .bind(&row.secret_ciphertext)
        .execute(&self.db.pool)
        .await?
        .rows_affected();
        Ok(stored == 1)
    }

    /// Say which plan a connected entry is on. A plan with a published fee fills
    /// in Cost control's plan for every workspace, keeping any allowance already
    /// set there; a plan without one, or clearing the plan, leaves Cost control
    /// alone.
    pub async fn set_connector_plan(&self, id: &str, plan: Option<&str>) -> Result<Connection> {
        let entry =
            crate::connectors::entry(id).ok_or_else(|| anyhow!("unknown connector `{id}`"))?;
        let plan = match plan.map(str::trim).filter(|plan| !plan.is_empty()) {
            Some(plan) => Some(
                crate::connectors::plans(entry.id)
                    .iter()
                    .find(|known| known.id == plan)
                    .ok_or_else(|| anyhow!("`{}` has no plan `{plan}`", entry.name))?,
            ),
            None => None,
        };
        // The plan and Cost control's copy of it change together or not at all.
        let mut transaction = self.db.pool.begin().await?;
        let updated = sqlx::query("update connectors set plan = ? where provider = ? and kind = ?")
            .bind(plan.map(|plan| plan.id))
            .bind(entry.provider)
            .bind(entry.kind)
            .execute(&mut *transaction)
            .await?
            .rows_affected();
        if updated == 0 {
            bail!("connect {} before choosing its plan", entry.name);
        }
        if let Some((plan, fee)) = plan.and_then(|plan| plan.fee.map(|fee| (plan, fee))) {
            let label = format!("{} · {}", entry.name, plan.name);
            let workspaces: Vec<(Uuid,)> = sqlx::query_as("select id from workspaces")
                .fetch_all(&mut *transaction)
                .await?;
            for (workspace,) in workspaces {
                sqlx::query(
                    "insert into cost_plans (workspace_id, connector_id, label, monthly_fee_usd, allowance_tokens)
                     values (?, ?, ?, ?, null)
                     on conflict(workspace_id, connector_id) do update set
                         label = excluded.label, monthly_fee_usd = excluded.monthly_fee_usd",
                )
                .bind(workspace)
                .bind(entry.id)
                .bind(&label)
                .bind(fee)
                .execute(&mut *transaction)
                .await?;
            }
        }
        transaction.commit().await?;
        self.connection(entry.id).await
    }

    /// One entry as the screen sees it.
    pub async fn connection(&self, id: &str) -> Result<Connection> {
        let all = self.connections().await?;
        all.into_iter()
            .find(|connection| connection.id == id)
            .ok_or_else(|| anyhow!("unknown connector `{id}`"))
    }

    /// Ask GitHub which app this key belongs to and remember the slug. Best
    /// effort: no network keeps the app, and the slug is learned on a later call.
    async fn refresh_slug(&self, app_id: &str, private_key: &str) {
        if !crate::github::can_sign(private_key) {
            return;
        }
        let Ok(jwt) = crate::github::mint_token(app_id, private_key) else {
            return;
        };
        let Ok(http) = reqwest::Client::builder()
            .timeout(std::time::Duration::from_secs(15))
            .build()
        else {
            return;
        };
        match crate::github::fetch_slug(&http, &jwt).await {
            Ok(slug) => {
                if let Err(error) =
                    sqlx::query("update connectors set label = ? where provider = ? and kind = ?")
                        .bind(&slug)
                        .bind(crate::github::PROVIDER)
                        .bind(crate::connectors::KIND_GITHUB_APP)
                        .execute(&self.db.pool)
                        .await
                {
                    tracing::warn!(%error, "could not remember the app slug");
                }
            }
            Err(error) => {
                tracing::warn!(%error, "github did not name the app; the slug stays unknown");
            }
        }
    }

    pub async fn commit_identity(&self) -> Result<(Option<String>, Option<String>)> {
        let Some(app) = self
            .stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
            .await?
        else {
            return Ok((None, None));
        };
        if !crate::github::can_sign(&app.private_key) {
            return Ok((None, None));
        }
        let slug = match app.slug.clone() {
            Some(slug) => Some(slug),
            // A stored app can predate the slug, and the slug is what makes the
            // commit address a GitHub bot instead of an unlinked string.
            None => {
                self.refresh_slug(&app.app_id, &app.private_key).await;
                self.stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
                    .await?
                    .and_then(|app| app.slug)
            }
        };
        Ok((Some(app.app_id.clone()), slug))
    }

    /// An installation token limited to `repo` and to `scope`'s permissions, or
    /// `None` when the repository is not on GitHub, no usable app is stored, or
    /// GitHub would not mint it. Never the app's JWT, which reaches every
    /// installation.
    pub async fn repo_token(
        &self,
        repo: &Repo,
        scope: &crate::github::TokenScope,
    ) -> Option<String> {
        let (owner, name) = crate::github::split_remote(repo.remote_url.as_deref()?)?;
        let jwt = self.github_token().await.ok().flatten()?;
        crate::github::installation_token_at(
            &crate::github::http_client(),
            &self.github_api,
            &jwt,
            &owner,
            &name,
            scope,
        )
        .await
        .map_err(|error| tracing::warn!(%error, "no repository token for this run"))
        .ok()
    }

    /// The app's JWT, for job payloads and minting installation tokens. `None` when no app is stored or the
    /// stored key cannot sign, because handing out a token nobody can verify is
    /// worse than handing out nothing.
    pub async fn github_token(&self) -> Result<Option<String>> {
        let Some(app) = self
            .stored_app(crate::github::PROVIDER, crate::connectors::KIND_GITHUB_APP)
            .await?
        else {
            return Ok(None);
        };
        if !crate::github::can_sign(&app.private_key) {
            return Ok(None);
        }
        crate::github::mint_token(&app.app_id, &app.private_key).map(Some)
    }

    /// The token an agent's `gh` uses: an installation token for the run's
    /// repository, read-only. Never the app's JWT. `None` when the run has no
    /// repository, no GitHub remote, no usable app, or GitHub refuses the mint;
    /// the agent then has no token and the run goes on.
    pub async fn agent_github_token(&self, repo: Option<&Repo>) -> Option<String> {
        let (owner, name) = crate::github::split_remote(repo?.remote_url.as_deref()?)?;
        let jwt = self.github_token().await.ok().flatten()?;
        match crate::github::agent_token_at(
            &crate::github::http_client(),
            &self.github_api,
            &jwt,
            &owner,
            &name,
        )
        .await
        {
            Ok(token) => Some(token),
            Err(error) => {
                tracing::warn!("no GitHub token for the agent on {owner}/{name}: {error:#}");
                None
            }
        }
    }

    /// Give a never-described repository its first description: GitHub's, else
    /// its README's first line. A description already set, even an empty one a
    /// person chose, is kept. When GitHub could not be asked and the README has
    /// nothing, the column stays unset so a later fetch tries again.
    pub(super) async fn seed_description(&self, repo_id: Uuid, readme: Option<&str>) -> Result<()> {
        let repo: Option<Repo> =
            sqlx::query_as("select * from repos where id = ? and description is null")
                .bind(repo_id)
                .fetch_optional(&self.db.pool)
                .await?;
        let Some(repo) = repo else {
            return Ok(());
        };
        let host = self.host_description(&repo).await;
        let seed = description_seed(host.as_ref().ok().and_then(Option::as_deref), readme);
        if seed.is_empty() && host.is_err() {
            return Ok(());
        }
        sqlx::query("update repos set description = ? where id = ? and description is null")
            .bind(seed)
            .bind(repo_id)
            .execute(&self.db.pool)
            .await?;
        Ok(())
    }

    /// The repository's description on GitHub: `Ok(None)` when it is not on
    /// GitHub or no token can be had, an error when GitHub could not be read.
    async fn host_description(&self, repo: &Repo) -> Result<Option<String>> {
        let Some((owner, name)) = repo
            .remote_url
            .as_deref()
            .and_then(crate::github::split_remote)
        else {
            return Ok(None);
        };
        let Some(token) = self.agent_github_token(Some(repo)).await else {
            return Ok(None);
        };
        let body = crate::github::Github::new(&self.github_api, &token)
            .repo(&owner, &name)
            .await?;
        Ok(body["description"].as_str().map(str::to_string))
    }
}
