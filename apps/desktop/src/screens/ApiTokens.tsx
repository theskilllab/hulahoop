import { useEffect, useState } from "react";
import { createApiToken, loadApiTokens, revokeApiToken, type ApiToken } from "../api";
import { fmtWhen } from "../components/TaskBits";
import Icon from "../Icon";

/** Personal API tokens: each one calls the API as its owner until it is revoked. */
export default function ApiTokens() {
  const [tokens, setTokens] = useState<ApiToken[]>([]);
  const [name, setName] = useState("");
  const [created, setCreated] = useState<string | null>(null);
  const [error, setError] = useState<string | null>(null);

  const reload = () => loadApiTokens().then(setTokens);
  const fail = (cause: unknown) => setError(String(cause instanceof Error ? cause.message : cause));

  useEffect(() => {
    reload().catch(fail);
  }, []);

  async function create() {
    setError(null);
    try {
      setCreated(await createApiToken(name.trim()));
      setName("");
      await reload();
    } catch (cause) {
      fail(cause);
    }
  }

  async function revoke(id: string) {
    setError(null);
    try {
      await revokeApiToken(id);
      await reload();
    } catch (cause) {
      fail(cause);
    }
  }

  return (
    <div className="settings-block">
      <span className="field-label">API tokens</span>
      {tokens.length > 0 ? (
        <ul className="mem-list" aria-label="API tokens">
          {tokens.map((token) => (
            <li className="mem" key={token.id}>
              <span className="fill mem-who">
                <span>{token.name}</span>
                <span className="dim mem-sub">created {fmtWhen(token.createdAt)}</span>
              </span>
              <button
                type="button"
                className="icon-btn"
                aria-label={`Revoke ${token.name}`}
                title="Revoke"
                onClick={() => void revoke(token.id)}
              >
                <Icon name="close" size={14} />
              </button>
            </li>
          ))}
        </ul>
      ) : (
        <p className="dim small">No tokens yet.</p>
      )}
      <form className="mem-inv" onSubmit={(event) => { event.preventDefault(); void create(); }}>
        <input
          type="text"
          className="fill"
          aria-label="Token name"
          placeholder="Token name, such as my laptop"
          value={name}
          onChange={(event) => setName(event.target.value)}
        />
        <button type="submit" className="secondary" disabled={!name.trim()}>Create token</button>
      </form>
      {created && (
        <p className="small">
          Copy it now, it is shown once: <code className="mono">{created}</code>
        </p>
      )}
      {error && <p className="error" role="alert">{error}</p>}
      <p className="dim small">
        Send it as <span className="mono">Authorization: Bearer …</span> to <span className="mono">/graphql</span>. It acts as you.
      </p>
    </div>
  );
}
