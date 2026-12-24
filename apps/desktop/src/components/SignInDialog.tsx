import { useEffect, useRef, useState, type FormEvent } from "react";
import {
  cancelSignIn,
  loadSignIn,
  startSignIn,
  submitSignInCode,
  type ConnectorRow,
  type SignIn,
} from "../api";
import { SIGN_IN, message } from "../connectorBits";
import { closeModal } from "../useModal";

const POLL_MS = 1500;

/** How long a Copy button says "Copied" before it reads "Copy" again. */
const COPIED_MS = 2000;

const LIVE = new Set(["starting", "waiting"]);

/**
 * Sign-in on the provider's own page. The server runs the harness's login and
 * reports what it printed: a page to open, sometimes a device code to type there,
 * sometimes a code to paste back here. This polls until the login ends.
 */
export function SignInDialog({
  row,
  onClose,
  onDone,
  pollMs = POLL_MS,
}: {
  row: Pick<ConnectorRow, "id" | "name">;
  onClose: () => void;
  onDone: () => void;
  pollMs?: number;
}) {
  const dialog = useRef<HTMLDialogElement>(null);
  const [signIn, setSignIn] = useState<SignIn | null>(null);
  // A request that failed, as opposed to a login that failed.
  const [problem, setProblem] = useState<string | null>(null);
  const [attempt, setAttempt] = useState(0);
  const [code, setCode] = useState("");
  const [sending, setSending] = useState(false);
  const [copied, setCopied] = useState<"link" | "code" | null>(null);
  const copiedTimer = useRef<number | undefined>(undefined);
  const latest = useRef<SignIn | null>(null);
  const settled = useRef(false);
  const label = SIGN_IN[row.id] ?? row.name;

  latest.current = signIn;
  const live = signIn !== null && LIVE.has(signIn.state);

  useEffect(() => {
    const node = dialog.current;
    node?.showModal();
    return () => {
      window.clearTimeout(copiedTimer.current);
      closeModal(node);
      // Leaving the screen mid-login stops the login instead of letting it wait out its timeout.
      const open = latest.current;
      if (!settled.current && open && LIVE.has(open.state)) void cancelSignIn(open.id).catch(() => undefined);
    };
  }, []);

  useEffect(() => {
    let alive = true;
    setSignIn(null);
    setProblem(null);
    setCode("");
    startSignIn(row.id)
      .then((started) => {
        if (alive) setSignIn(started);
        else void cancelSignIn(started.id).catch(() => undefined);
      })
      .catch((failure) => alive && setProblem(message(failure)));
    return () => {
      alive = false;
    };
  }, [row.id, attempt]);

  useEffect(() => {
    if (!signIn || !LIVE.has(signIn.state)) return;
    let alive = true;
    const timer = window.setTimeout(() => {
      loadSignIn(signIn.id)
        .then((next) => {
          if (!alive) return;
          setProblem(null);
          setSignIn(next ?? { ...signIn, state: "failed", error: "The sign-in expired. Try again." });
        })
        .catch((failure) => {
          if (!alive) return;
          // Keep asking: a missed poll is not a failed login.
          setProblem(message(failure));
          setSignIn({ ...signIn });
        });
    }, pollMs);
    return () => {
      alive = false;
      window.clearTimeout(timer);
    };
  }, [signIn, pollMs]);

  useEffect(() => {
    if (signIn?.state !== "done") return;
    settled.current = true;
    onDone();
    // Told once, when the login finishes. A parent that passes a new function on
    // each render must not be told again.
    // eslint-disable-next-line react-hooks/exhaustive-deps -- fires on the state alone
  }, [signIn?.state]);

  const cancel = () => {
    const open = latest.current;
    if (open && LIVE.has(open.state)) {
      settled.current = true;
      void cancelSignIn(open.id).catch(() => undefined);
    }
    onClose();
  };

  const retry = () => {
    const open = latest.current;
    if (open && LIVE.has(open.state)) void cancelSignIn(open.id).catch(() => undefined);
    setAttempt((count) => count + 1);
  };

  const copy = (text: string, which: "link" | "code") => {
    void navigator.clipboard?.writeText(text).then(
      () => {
        setCopied(which);
        window.clearTimeout(copiedTimer.current);
        copiedTimer.current = window.setTimeout(() => setCopied(null), COPIED_MS);
      },
      () => setProblem("Could not copy. Select the text and copy it yourself."),
    );
  };

  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (!signIn || !code.trim() || sending) return;
    setSending(true);
    setProblem(null);
    submitSignInCode(signIn.id, code.trim())
      .then(setSignIn)
      .catch((failure) => setProblem(message(failure)))
      .finally(() => setSending(false));
  };

  const failed = signIn?.state === "failed" || signIn?.state === "cancelled" || (!signIn && problem !== null);

  return (
    <dialog
      aria-labelledby="signin-title"
      className="settings-dialog signin-dialog"
      ref={dialog}
      onCancel={(event) => {
        event.preventDefault();
        cancel();
      }}
    >
      <div className="settings-form">
        <div className="settings-head">
          <h2 id="signin-title">Sign in to {label}</h2>
        </div>
        <div className="settings-content">
          <span className="sr-only" aria-live="polite">
            {copied === "link" ? "Link copied" : copied === "code" ? "Code copied" : ""}
          </span>
          {!signIn && !problem ? (
            <p className="dim small" role="status">
              <span className="pulse" aria-hidden="true" /> Starting the {label} login…
            </p>
          ) : null}

          {signIn && live && !signIn.url && !signIn.userCode ? (
            <p className="dim small" role="status">
              <span className="pulse" aria-hidden="true" /> Waiting for the sign-in page…
            </p>
          ) : null}

          {signIn?.url && live ? (
            <div className="signin-step">
              <span className="field-label">Open the sign-in page</span>
              <div className="signin-line">
                <a className="signin-url mono" href={signIn.url} target="_blank" rel="noreferrer">
                  {signIn.url}
                </a>
                <button type="button" className="btn" onClick={() => copy(signIn.url as string, "link")}>
                  {copied === "link" ? "Copied" : "Copy link"}
                </button>
              </div>
            </div>
          ) : null}

          {signIn?.userCode && live ? (
            <div className="signin-step">
              <span className="field-label" id="signin-code-label">
                Enter this code on that page
              </span>
              <div className="signin-line">
                <output className="signin-code mono" aria-labelledby="signin-code-label">
                  {signIn.userCode}
                </output>
                <button type="button" className="btn" onClick={() => copy(signIn.userCode as string, "code")}>
                  {copied === "code" ? "Copied" : "Copy code"}
                </button>
              </div>
            </div>
          ) : null}

          {signIn?.needsCode && live ? (
            <form className="signin-step" onSubmit={submit}>
              <label className="field">
                <span className="field-label">Paste the code</span>
                <input
                  type="text"
                  className="input mono"
                  value={code}
                  placeholder="code#state"
                  autoComplete="off"
                  spellCheck={false}
                  onChange={(event) => setCode(event.target.value)}
                />
              </label>
              <span className="dim small">
                After you sign in, {label} shows a code. Paste it here to finish.
              </span>
              <div className="row">
                <button type="submit" className="primary" disabled={sending || !code.trim()}>
                  Submit
                </button>
              </div>
            </form>
          ) : null}

          {signIn && live && (signIn.url || signIn.userCode) && !signIn.needsCode ? (
            <p className="dim small" role="status">
              <span className="pulse" aria-hidden="true" /> Waiting for you to finish in the browser…
            </p>
          ) : null}

          {signIn?.state === "failed" ? (
            <p className="error" role="alert">
              {signIn.error ?? "The sign-in failed."}
            </p>
          ) : null}
          {signIn?.state === "cancelled" ? <p className="dim small">The sign-in was cancelled.</p> : null}
          {problem ? (
            <p className="error" role="alert">
              {problem}
            </p>
          ) : null}
        </div>
        <div className="settings-actions">
          <span />
          <div className="row">
            <button type="button" onClick={cancel}>
              {failed ? "Close" : "Cancel"}
            </button>
            {failed ? (
              <button type="button" className="primary" onClick={retry}>
                Retry
              </button>
            ) : null}
          </div>
        </div>
      </div>
    </dialog>
  );
}
