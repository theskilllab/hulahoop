import { useState } from "react";
import { gql, type ConnectorRow } from "../api";
import { DECISION } from "../connectorBits";

/** The form each entry needs, which is the only thing that differs between them. */
export default function ConnectDialog({
  row,
  onClose,
  onDone,
  onError,
  onOpenSettings,
}: {
  row: ConnectorRow;
  onClose: () => void;
  onDone: () => void;
  onError: (message: string | null) => void;
  /** Where a person adds their own GitHub token. */
  onOpenSettings?: () => void;
}) {
  const [busy, setBusy] = useState(false);
  const [appId, setAppId] = useState("");
  const [pem, setPem] = useState("");
  const [key, setKey] = useState("");
  const [token, setToken] = useState("");
  const [contents, setContents] = useState("");

  const run = (document: string, variables: Record<string, unknown>) => {
    setBusy(true);
    onError(null);
    void gql(document, variables)
      .then(onDone)
      .catch((problem) => onError(String(problem instanceof Error ? problem.message : problem)))
      .finally(() => setBusy(false));
  };

  const body = () => {
    if (row.id === "github") {
      return (
        <>
          <p className="dim small">
            The workspace connects through a GitHub App, which pushes branches and opens pull requests.
            To review and merge as yourself, add your own token in{" "}
            {onOpenSettings ? (
              <button type="button" className="link" onClick={onOpenSettings}>
                Settings → Personal
              </button>
            ) : (
              "Settings → Personal"
            )}
            .
          </p>
          <label className="field">
            <span className="field-label">App ID</span>
            <input
              type="text"
              className="input mono"
              value={appId}
              placeholder="1042517"
              onChange={(event) => setAppId(event.target.value)}
            />
          </label>
          <label className="field">
            <span className="field-label">Private key</span>
            <textarea
              className="textarea mono"
              rows={5}
              value={pem}
              placeholder={"-----BEGIN RSA PRIVATE KEY-----\n…\n-----END RSA PRIVATE KEY-----"}
              onChange={(event) => setPem(event.target.value)}
            />
            <span className="dim small">
              Paste the .pem from the app's settings. It is sealed before it is stored.
            </span>
          </label>
          <button
            className="primary"
            disabled={busy || !appId.trim() || !pem.trim()}
            onClick={() =>
              run(`mutation ($appId: String!, $key: String!) { createGithubApp(appId: $appId, privateKey: $key) { id connected } }`, {
                appId: appId.trim(),
                key: pem,
              })
            }
          >
            Connect
          </button>
        </>
      );
    }

    if (row.id === "claude-sub") {
      return (
        <>
          <p className="dim small">
            On the host, run <code>claude setup-token</code> and follow the browser login.
            It prints one token; paste it here. The token lasts about a year and replaces
            the session file the CLI would otherwise rotate on you.
          </p>
          <label className="field">
            <span className="field-label">Token</span>
            <input
              className="input mono"
              type="password"
              value={token}
              placeholder="sk-ant-oat01-…"
              onChange={(event) => setToken(event.target.value)}
            />
          </label>
          <details className="cn-advanced">
            <summary className="dim small">Or paste a credentials file</summary>
            <label className="field">
              <span className="field-label">~/.claude/.credentials.json</span>
              <textarea
                className="textarea mono"
                rows={4}
                value={contents}
                onChange={(event) => setContents(event.target.value)}
              />
              <span className="dim small">
                Copied into each run's scratch home. It expires within the hour and its
                refresh rotates, so the token above is the better answer.
              </span>
            </label>
            <button
              className="btn"
              disabled={busy || !contents.trim()}
              onClick={() =>
                run(`mutation ($id: String!, $contents: String!) { setAgentSubscription(id: $id, contents: $contents) { id connected } }`, {
                  id: row.id,
                  contents,
                })
              }
            >
              Save the file
            </button>
          </details>
          <button
            className="primary"
            disabled={busy || !token.trim()}
            onClick={() =>
              run(`mutation ($id: String!, $token: String!) { setAgentToken(id: $id, token: $token) { id connected } }`, {
                id: row.id,
                token: token.trim(),
              })
            }
          >
            Save the token
          </button>
        </>
      );
    }

    if (row.id === DECISION) {
      return (
        <>
          <label className="field">
            <span className="field-label">OpenRouter API key</span>
            <input
              className="input mono"
              type="password"
              value={key}
              placeholder="sk-or-v1-…"
              onChange={(event) => setKey(event.target.value)}
            />
            <span className="dim small">
              Checked with one small question before it is stored, then kept sealed on the host. After each turn
              that ends without a verdict or question line, and after each failed run, Hulahoop asks the model
              what happened and acts only when it is sure. Usage is billed to your OpenRouter account. You can
              choose Jev or Clef once it is connected.
            </span>
          </label>
          <button
            className="primary"
            disabled={busy || !key.trim()}
            onClick={() =>
              run(`mutation ($id: String!, $key: String!) { setAgentKey(id: $id, key: $key) { id connected } }`, {
                id: row.id,
                key: key.trim(),
              })
            }
          >
            Check and connect
          </button>
        </>
      );
    }

    if (row.id === "claude-api" || row.id === "opencode-go") {
      const opencode = row.id === "opencode-go";
      return (
        <>
          <label className="field">
            <span className="field-label">API key</span>
            <input
              className="input mono"
              type="password"
              value={key}
              placeholder={opencode ? "Your OpenCode Go key" : "sk-ant-api03-…"}
              onChange={(event) => setKey(event.target.value)}
            />
            <span className="dim small">
              {opencode
                ? "Stored sealed on the host and handed to Pi for OpenCode Go models. Usage counts against your OpenCode Go plan."
                : "Stored sealed on the host and passed to Claude Code as ANTHROPIC_API_KEY, and to Pi for Claude models. Usage is billed to your Anthropic account."}
            </span>
          </label>
          <button
            className="primary"
            disabled={busy || !key.trim()}
            onClick={() =>
              run(`mutation ($id: String!, $key: String!) { setAgentKey(id: $id, key: $key) { id connected } }`, {
                id: row.id,
                key: key.trim(),
              })
            }
          >
            Connect
          </button>
        </>
      );
    }

    return null;
  };

  return (
    <div className="dialog" role="dialog" aria-modal="true" aria-label={`Connect ${row.name}`}>
      <div className="dialog-body">
        <h2>Connect {row.name}</h2>
        <p className="dim small">{row.desc}</p>
        {body()}
        <div className="dialog-foot">
          <button className="btn" onClick={onClose}>
            Close
          </button>
        </div>
      </div>
    </div>
  );
}
