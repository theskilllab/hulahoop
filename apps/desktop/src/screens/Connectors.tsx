import { useEffect, useState } from "react";
import {
  gql,
  loadConnections,
  loadDecisionSetup,
  setConnectorPlan,
  setDecisionSource,
  type ConnectorRow,
  type DecisionSetup,
} from "../api";
import ConnectDialog from "../components/ConnectDialog";
import GithubPermissions from "../components/GithubPermissions";
import { SignInDialog } from "../components/SignInDialog";
import { useToast } from "../components/Toast";
import { DECISION, SIGN_IN, message } from "../connectorBits";
import Icon from "../Icon";
import PageHeader from "../PageHeader";
import { PI_PROVIDERS } from "../piProviders";

export { SignInDialog } from "../components/SignInDialog";

/** Which harness each entry powers, for the summary at the top. */
const HARNESSES: { adapter: string; name: string }[] = [
  { adapter: "pi", name: "Pi" },
  { adapter: "claude_code", name: "Claude Code" },
];

const GROUPS = ["Source control", "Agent access", "Decision model"] as const;
/** The decision model's source that needs no key of its own. */
const GO = "opencode-go";
const OPENROUTER = "openrouter";

/** "A", "A and B", "A, B and C". */
const listed = (names: string[]) =>
  names.length < 2 ? names.join("") : `${names.slice(0, -1).join(", ")} and ${names.at(-1)}`;

/** The Pi providers' model names that `rows` sign in, in entry order, each once. */
const piModels = (rows: ConnectorRow[]) => [
  ...new Set(rows.flatMap((row) => (PI_PROVIDERS[row.id] ? [PI_PROVIDERS[row.id].models] : []))),
];

/**
 * What the loop signs in with. One column, never wider than 760px: the rows are
 * a list of decisions, and a wide table would make them look like data.
 */
export function Connectors({ onOpenSettings }: { onOpenSettings?: () => void } = {}) {
  const [rows, setRows] = useState<ConnectorRow[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [open, setOpen] = useState<ConnectorRow | null>(null);
  const [signingIn, setSigningIn] = useState<ConnectorRow | null>(null);
  const [toast, showToast] = useToast();
  // Who serves the decision model. Null until read, or on a server too old to say: the card is then as it was.
  const [decision, setDecision] = useState<DecisionSetup | null>(null);
  const [choosing, setChoosing] = useState(false);

  const load = () => {
    void loadDecisionSetup()
      .then(setDecision)
      .catch(() => setDecision(null));
    return loadConnections()
      .then((connections) => {
        setRows(connections);
        setError(null);
      })
      .catch((problem) => setError(message(problem)));
  };

  // OpenCode Go is asked one question before the choice is kept, so this takes a moment.
  const chooseSource = (source: string, model: string | null = null) => {
    setChoosing(true);
    setDecisionSource(source, model)
      .then((saved) => {
        setDecision(saved);
        setError(null);
      })
      .catch((problem) => setError(message(problem)))
      .finally(() => setChoosing(false));
  };

  useEffect(() => {
    void load();
  }, []);

  /**
   * What the summary chip says after the harness name, or null when nothing
   * powers it. Pi with only some providers' entries is ready for those
   * providers' models only.
   */
  const readiness = (adapter: string): string | null => {
    const serving = rows.filter((row) => row.harnesses.includes(adapter));
    const on = serving.filter((row) => row.connected);
    if (!on.length) return null;
    if (adapter !== "pi") return "ready";
    const have = piModels(on);
    if (!have.length) return null;
    return have.length === piModels(serving).length ? "ready" : `ready for ${listed(have)} models`;
  };

  // The select moves at once; a refusal puts back what the server holds.
  const choosePlan = (row: ConnectorRow, plan: string) => {
    setRows((list) => list.map((entry) => (entry.id === row.id ? { ...entry, plan: plan || null } : entry)));
    setConnectorPlan(row.id, plan || null)
      .then((saved) => {
        setRows((list) => list.map((entry) => (entry.id === saved.id ? saved : entry)));
        setError(null);
      })
      .catch((problem) => {
        setError(message(problem));
        void loadConnections().then(setRows).catch(() => undefined);
      });
  };

  const go = decision?.sources.find((source) => source.id === GO) ?? null;
  // The decision model is served by the OpenCode Go key: no key of its own.
  const servedByGo = Boolean(decision?.active && decision.source === GO);
  const isOn = (row: ConnectorRow) => (row.id === DECISION && decision ? decision.active : row.connected);

  const connected = rows.filter(isOn).length;

  return (
    <section className="screen fill">
      <PageHeader
        title="Connectors"
        subtitle={`${connected} of ${rows.length} connected`}
      />

      {error ? <p className="error">{error}</p> : null}

      <div className="cn-wrap">
        <div className="cn-summary">
          <span className="field-label">Agent harnesses</span>
          <div className="cn-sum">
            {HARNESSES.map((harness) => {
              const state = readiness(harness.adapter);
              return state ? (
                <span key={harness.adapter} className="chip ok">
                  <Icon name="check" size={12} /> {harness.name} {state}
                </span>
              ) : (
                <span key={harness.adapter} className="chip warn">
                  {harness.name} needs a connector
                </span>
              );
            })}
          </div>
          <p className="dim small">
            A harness becomes available when at least one connector that powers it is
            connected.
          </p>
        </div>

        {GROUPS.map((group) => (
          <section key={group} className="cn-sec">
            <span className="field-label">{group}</span>
            <div className="cn-list">
              {rows
                .filter((row) => row.group === group)
                .map((row) => (
                  <div key={row.id} className={isOn(row) ? "cn-row on" : "cn-row"}>
                    <span className="cn-ic">
                      <Icon name={row.icon} size={16} />
                    </span>
                    <div className="cn-main">
                      <strong>{row.name}</strong>
                      <span className="dim small">
                        {row.id === DECISION && servedByGo
                          ? "Served by your OpenCode Go key · counts against your Go plan"
                          : row.connected
                            ? `${row.label ?? "stored"} · ${row.kind.replaceAll("_", " ")}`
                            : row.desc}
                      </span>
                      <small>{row.enables}</small>
                      {row.id === "github" && row.connected ? <GithubPermissions /> : null}
                      {/* A choice only when both keys are stored; with one, the buttons say it. */}
                      {row.id === DECISION && go?.connected && row.connected ? (
                        <label className="cn-plan">
                          <span className="dim small">Served by</span>
                          <select
                            className="input small"
                            value={decision?.source ?? OPENROUTER}
                            disabled={choosing}
                            onChange={(event) => chooseSource(event.target.value)}
                          >
                            {decision?.sources.map((source) => (
                              <option key={source.id} value={source.id}>
                                {source.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      ) : null}
                      {row.id === DECISION && servedByGo && go ? (
                        <label className="cn-plan">
                          <span className="dim small">Model</span>
                          <select
                            className="input small"
                            value={go.model ?? ""}
                            disabled={choosing}
                            onChange={(event) => chooseSource(GO, event.target.value)}
                          >
                            {go.model && !go.models.some((model) => model.id === go.model) ? (
                              <option value={go.model}>{go.model}</option>
                            ) : null}
                            {go.models.map((model) => (
                              <option key={model.id} value={model.id}>
                                {model.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      ) : row.connected && row.plans?.length ? (
                        <label className="cn-plan">
                          <span className="dim small">{row.id === DECISION ? "Model" : "Plan"}</span>
                          <select
                            className="input small"
                            value={row.plan ?? ""}
                            onChange={(event) => choosePlan(row, event.target.value)}
                          >
                            <option value="">{row.id === DECISION ? "Jev 1.14 (default)" : "Choose your plan"}</option>
                            {row.plans.map((plan) => (
                              <option key={plan.id} value={plan.id}>
                                {plan.name}
                              </option>
                            ))}
                          </select>
                        </label>
                      ) : null}
                    </div>
                    <span className={isOn(row) ? "chip ok" : "chip"}>
                      {isOn(row) ? (
                        <>
                          <Icon name="check" size={12} /> Connected
                        </>
                      ) : (
                        "Not connected"
                      )}
                    </span>
                    <div className="cn-actions">
                      {row.id === DECISION && servedByGo ? (
                        // The OpenRouter key, if there is one, is kept for switching back.
                        row.connected ? null : (
                          <button type="button" className="btn" disabled={choosing} onClick={() => chooseSource(OPENROUTER)}>
                            Stop using
                          </button>
                        )
                      ) : row.id === DECISION && !row.connected && go?.connected ? (
                        <>
                          <button type="button" className="btn" onClick={() => setOpen(row)}>
                            Use an OpenRouter key
                          </button>
                          <button type="button" className="btn primary" disabled={choosing} onClick={() => chooseSource(GO)}>
                            {choosing ? "Checking…" : "Use OpenCode Go"}
                          </button>
                        </>
                      ) : row.connected ? (
                        <button
                          type="button"
                          className="btn"
                          onClick={() => {
                            void gql(
                              `mutation ($id: String!) { disconnectConnection(id: $id) { id connected } }`,
                              { id: row.id },
                            )
                              .then(load)
                              .catch((problem) => setError(message(problem)));
                          }}
                        >
                          Disconnect
                        </button>
                      ) : SIGN_IN[row.id] ? (
                        <>
                          {row.id === "claude-sub" ? (
                            <button type="button" className="btn" onClick={() => setOpen(row)}>
                              Use a setup token
                            </button>
                          ) : null}
                          <button
                            type="button"
                            className="btn primary"
                            aria-label={`Sign in to ${SIGN_IN[row.id]}`}
                            onClick={() => setSigningIn(row)}
                          >
                            Sign in
                          </button>
                        </>
                      ) : (
                        <button type="button" className="btn primary" onClick={() => setOpen(row)}>
                          Connect
                        </button>
                      )}
                    </div>
                  </div>
                ))}
            </div>
          </section>
        ))}
      </div>

      {open ? (
        <ConnectDialog
          row={open}
          onClose={() => setOpen(null)}
          onDone={() => {
            setOpen(null);
            void load();
          }}
          onError={setError}
          onOpenSettings={
            onOpenSettings
              ? () => {
                  setOpen(null);
                  onOpenSettings();
                }
              : undefined
          }
        />
      ) : null}

      {signingIn ? (
        <SignInDialog
          row={signingIn}
          onClose={() => setSigningIn(null)}
          onDone={() => {
            showToast(`Signed in to ${SIGN_IN[signingIn.id] ?? signingIn.name}`);
            setSigningIn(null);
            void load();
          }}
        />
      ) : null}
      {toast}
    </section>
  );
}
