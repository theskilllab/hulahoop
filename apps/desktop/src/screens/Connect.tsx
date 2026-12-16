import { useState } from "react";
import { forgetRemoteServer, probe, savedRemote, saveRemote, signIn, signUp } from "../api";
import Welcome, { WelcomeChoices, WelcomeField, type Where } from "../components/Welcome";
import { isMobileShell } from "../shell";

type View = "signin" | "token" | "register";

/**
 * The first screen: work on this Mac, or on a server. Hulahoop's server owns the
 * repository, the database and the runner, so for a server the desktop only needs
 * an address and an account or token: point it at a machine with jj and the
 * agent CLIs (and nix and direnv, when a repository uses a nix flake for its
 * tools) and the loop runs there.
 */
export default function Connect({
  onConnected,
  onCancel,
  failure,
  status,
}: {
  onConnected: () => void;
  onCancel?: () => void;
  /** Why the last attempt did not get as far as the board. */
  failure?: string | null;
  /** What the app is doing on its own while this screen is up, such as checking the server. */
  status?: string | null;
}) {
  // A person who logged out of a server, or whose server failed, lands back on its form.
  const [saved] = useState(savedRemote);
  // A phone runs no server of its own, so a server is the only place work can live.
  const [mobile] = useState(isMobileShell);
  const [where, setWhere] = useState<Where>(saved || mobile ? "server" : "local");
  const [view, setView] = useState<View>("signin");
  const [url, setUrl] = useState(saved?.url ?? "");
  const [token, setToken] = useState("");
  const [name, setName] = useState("");
  const [email, setEmail] = useState("");
  const [password, setPassword] = useState("");
  const [invite, setInvite] = useState("");
  const [error, setError] = useState<string | null>(failure ?? null);
  const [busy, setBusy] = useState(false);

  function choose(next: Where) {
    setWhere(next);
    setError(null);
  }

  function show(next: View) {
    setView(next);
    setError(null);
  }

  async function submit() {
    setBusy(true);
    setError(null);
    try {
      if (view === "signin") {
        await signIn(url, email, password);
      } else if (view === "register") {
        await signUp(url, { name, email, password, invite: invite.trim() });
      } else {
        await probe(url, token);
        saveRemote(url, token);
      }
      onConnected();
    } catch (cause) {
      setError(String(cause instanceof Error ? cause.message : cause));
    } finally {
      setBusy(false);
    }
  }

  const ready =
    view === "token"
      ? token.trim() !== ""
      : email.trim() !== "" && password !== "" && (view === "signin" || name.trim() !== "");

  const failed = error && (
    <p className="err wl-fail" role="alert">
      {error}
    </p>
  );
  const cancel = onCancel && (
    <button type="button" className="linkbtn" onClick={onCancel}>
      Cancel
    </button>
  );

  return (
    <Welcome
      title="Welcome to Hulahoop"
      subtitle={mobile ? "Sign in to your server." : "Choose where your workspace lives."}
    >
      {!mobile && <WelcomeChoices value={where} onChange={choose} />}
      {status && <p className="hint">{status}</p>}
      {where === "local" ? (
        <div className="wl-panel">
          <p className="muted">Agents run on this Mac. To use a server later, choose Log out in the workspace menu.</p>
          {failed}
          <button
            type="button"
            className="primary wl-go"
            onClick={() => {
              forgetRemoteServer();
              onConnected();
            }}
          >
            Continue
          </button>
          {cancel && <div className="wl-links">{cancel}</div>}
        </div>
      ) : (
        <form
          className="wl-panel"
          onSubmit={(event) => {
            event.preventDefault();
            void submit();
          }}
        >
          <WelcomeField
            label="Server address"
            type="text"
            inputMode="url"
            autoComplete="url"
            spellCheck={false}
            placeholder="https://hulahoop.yourteam.com"
            value={url}
            onChange={(event) => setUrl(event.target.value)}
          />
          {view === "token" ? (
            <WelcomeField
              label="Access token"
              type="password"
              autoComplete="off"
              spellCheck={false}
              hint={
                <>
                  The token in <code>connection.json</code> on the server.
                </>
              }
              value={token}
              onChange={(event) => setToken(event.target.value)}
            />
          ) : (
            <>
              {view === "register" && (
                <WelcomeField
                  label="Name"
                  type="text"
                  autoComplete="name"
                  value={name}
                  onChange={(event) => setName(event.target.value)}
                />
              )}
              <WelcomeField
                label="Email"
                type="email"
                autoComplete={view === "signin" ? "username" : "email"}
                spellCheck={false}
                value={email}
                onChange={(event) => setEmail(event.target.value)}
              />
              <WelcomeField
                label="Password"
                type="password"
                autoComplete={view === "signin" ? "current-password" : "new-password"}
                value={password}
                onChange={(event) => setPassword(event.target.value)}
              />
              {view === "register" && (
                <WelcomeField
                  label="Invite code"
                  type="text"
                  spellCheck={false}
                  placeholder="Only if the server asks for one"
                  value={invite}
                  onChange={(event) => setInvite(event.target.value)}
                />
              )}
            </>
          )}
          {failed}
          <button type="submit" className="primary wl-go" disabled={busy || !ready}>
            {busy ? "Connecting…" : SUBMIT[view]}
          </button>
          <div className="wl-links">
            {LINKS[view].map((link) => (
              <button key={link.to} type="button" className="linkbtn" onClick={() => show(link.to)}>
                {link.label}
              </button>
            ))}
            {cancel}
          </div>
          {!mobile && (
            <p className="hint">
              Your password and the token travel over plain HTTP unless the server sits behind HTTPS, so keep the port on a
              private network: a Tailscale address, or an SSH tunnel like <code>ssh -L 9000:localhost:9000 host</code>.
            </p>
          )}
        </form>
      )}
    </Welcome>
  );
}

const SUBMIT: Record<View, string> = { signin: "Sign in", token: "Connect", register: "Create account" };

/** The links under each server view's button, to the other views. */
const LINKS: Record<View, { to: View; label: string }[]> = {
  signin: [
    { to: "token", label: "Use an access token instead" },
    { to: "register", label: "Register for an account" },
  ],
  token: [{ to: "signin", label: "Use email and password instead" }],
  register: [{ to: "signin", label: "Back to sign in" }],
};
