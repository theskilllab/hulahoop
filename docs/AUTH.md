# Users and sign-in

## Who a request is

Every request resolves to a user in one place, `Authenticator::resolve`
(`crates/server/src/auth.rs`), from the `Authorization: Bearer …` header:

| Credential | Resolves to | Used by |
| --- | --- | --- |
| The server token (`connection.json`) | the oldest user, the *machine account* | runners, the local desktop |
| A session token (`hs_…`) | the person who signed in | desktop or browser over the network |
| A personal API token (`hat_…`) | its owner | scripts, [MCP](MCP.md) clients |
| A run token (`hrt_…`) | one live run and its task, only on `/mcp` | the agent in that run ([MCP](MCP.md)) |

Sessions and API tokens are stored as SHA-256 hashes; passwords as Argon2id PHC
strings (`password-auth` 1.0, hashed and verified on `spawn_blocking`). A person who is no longer in the workspace has no access,
whatever credential they still hold.

GraphQL answers only for workspaces the caller is a member of; a request with
no user is told `sign in first`. A read that names a workspace the caller is not
in is refused with `you are not a member of this workspace`. A read that names a
task, run or project of one answers like an id that does not exist
(`no such task: …`), and a read of one thing by id (`issue`, `run`, `milestone`,
`artifact`, `repo`) gives `null`. `workspaces` lists only the caller's own.
Fields nested under a row are not checked again: the row was reached through a
checked read. Writes on milestones, notes, artifacts and pull requests are not
yet covered.

`PUT /auth/device` registers a phone to hear of one workspace's Inbox through the
push relay (see [DATA-MODEL.md](DATA-MODEL.md), "Devices that hear of the Inbox").
Only a session token counts: the server token, a personal token, a run token or no
bearer is `403`, and so is a session whose person is not a member of the named
workspace. The request carries `Content-Type: application/json`; without it the
body is not read and the answer is `400`. The body is
`{"workspace", "platform", "token", "environment"?, "sound"?}`:
`platform` is 1 to 32 of `a-z`, `0-9`, `_` and `-`; `token` is 1 to 4096 characters;
`environment` is absent, `production` or `sandbox`; `sound` defaults to `true`. Any
other field, or a body that breaks these, is `400`. A stored device is `204`; the same
`(platform, token)` again moves the one row to this session and workspace.

The machine account cannot be removed or demoted: the server token acts as it, so
an owner who removed it would leave the machine with no one to act as.

## Setting up

- **First owner.** While nobody has a password, `serve` logs a single-use setup link
  (30 minutes). Opening it takes over the existing `you` user, so its issues, comments
  and runs keep their owner.
- **Headless.** `hulahoop user create --owner --name … --email …` (password from
  `HULAHOOP_PASSWORD`, or a prompt on a terminal; `--password` works but shows in `ps`) does the same without a browser, and
  `hulahoop user setup-link` prints a fresh link when the first one has expired.
- **Registration** is `closed` (default), `invite` or `open`: `--registration` on
  `serve`/`up`, `HULAHOOP_REGISTRATION`, or Settings → Members. An owner can always
  create a single-use invite (7 days).

## Decision: libraries (settled)

- **Passwords:** `password-auth` 1.0 (Argon2id, PHC strings, constant-time verify).
  Not PBKDF2 from `ring`. Unknown emails verify against a dummy hash so a failed
  sign-in costs the same as a wrong password.
- **Sessions and personal API tokens:** our own table. 32 random bytes stored as
  SHA-256, one indexed lookup, an expiry for sessions. Every client sends
  `Authorization: Bearer`; the desktop webview cannot rely on third-party cookies.
- **Not used:** `axum-login` / `tower-sessions` (browser cookies, a second credential
  path). If cookie sessions are added later, use `axum-login`, `tower-sessions` and
  `tower-sessions-sqlx-store` (sqlite) versions built on our sqlx minor version; a
  store on another sqlx minor cannot link beside ours. Also not `password-auth`
  2.0 (pulls `getrandom` 0.4 and `argon2` 0.6 for no gain) and not JWT (cannot be
  revoked without the same table).
- SSO fits behind `resolve`: an OIDC callback (`oauth2`/`openidconnect`) would end by
  creating a session exactly like `/auth/login` does. 2FA and passkeys are a step in
  the sign-in route, not a change to resolution.

## Known limits

- GraphQL is POST-only; `GET /graphql?query=…` is not served.
- The server token authorises owner actions from any peer. Behind `--listen` on a
  non-loopback address, treat it as a root password and use HTTPS.
- No password change or reset, and no per-IP rate limit on the sign-in routes yet.
