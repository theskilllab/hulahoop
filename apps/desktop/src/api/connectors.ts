import { gql } from "./core";


/** One thing a person connects. Two entries can share a provider: Claude Code
 *  accepts a plan login or a billed key, and they are separate purchases. */
export type ConnectorRow = {
  id: string;
  provider: string;
  kind: string;
  group: string;
  name: string;
  icon: string;
  desc: string;
  enables: string;
  connected: boolean;
  label: string | null;
  appId: string | null;
  connectedAt: string | null;
  /** The harness adapters this entry can sign in (`claude_code`, `pi`); empty outside Agent access. */
  harnesses: string[];
  /** The plans a person can say they are on. Names only: the fee lives in Cost control. */
  plans: ConnectorPlan[];
  /** The chosen plan's id, if any. */
  plan: string | null;
};

export interface ConnectorPlan {
  id: string;
  name: string;
}

export const CONNECTION_FIELDS = `
  id provider kind group name icon desc enables connected label appId connectedAt harnesses plan plans { id name }
`;

export async function loadConnections(): Promise<ConnectorRow[]> {
  const data = await gql<{ connections: ConnectorRow[] }>(
    `query { connections { ${CONNECTION_FIELDS} } }`,
  );
  return data.connections;
}

/** Says which plan a connected entry is on, or clears it with null. */
export async function setConnectorPlan(id: string, plan: string | null): Promise<ConnectorRow> {
  const data = await gql<{ setConnectorPlan: ConnectorRow }>(
    `mutation ($id: String!, $plan: String) { setConnectorPlan(id: $id, plan: $plan) { ${CONNECTION_FIELDS} } }`,
    { id, plan },
  );
  return data.setConnectorPlan;
}

/** One place the decision model can be served from. */
export interface DecisionSource {
  /** "opencode-go" or "openrouter". */
  id: string;
  name: string;
  /** Whether the key this source needs is stored. */
  connected: boolean;
  /** The model this source would ask; null when none was chosen yet. */
  model: string | null;
  models: { id: string; name: string }[];
}

/** Who serves the decision model, and what each source offers. */
export interface DecisionSetup {
  source: string;
  /** Whether a decision model is in use: the chosen source is connected. */
  active: boolean;
  sources: DecisionSource[];
}

const DECISION_SETUP_FIELDS = `source active sources { id name connected model models { id name } }`;

export async function loadDecisionSetup(): Promise<DecisionSetup> {
  const data = await gql<{ decisionSetup: DecisionSetup }>(`query { decisionSetup { ${DECISION_SETUP_FIELDS} } }`);
  return data.decisionSetup;
}

/** Chooses who serves the decision model and, optionally, which model. The server tests OpenCode Go first. */
export async function setDecisionSource(source: string, model: string | null = null): Promise<DecisionSetup> {
  const data = await gql<{ setDecisionSource: DecisionSetup }>(
    `mutation ($source: String!, $model: String) { setDecisionSource(source: $source, model: $model) { ${DECISION_SETUP_FIELDS} } }`,
    { source, model },
  );
  return data.setDecisionSource;
}

export type SignInState = "starting" | "waiting" | "done" | "failed" | "cancelled";

/** One OAuth sign-in the server drives through the harness's own login. */
export interface SignIn {
  id: string;
  connectorId: string;
  state: SignInState;
  /** The page to sign in on, once the login has printed it. */
  url: string | null;
  /** A device code to type on that page, when the provider uses one. */
  userCode: string | null;
  /** The provider shows a code after sign-in that has to be pasted back. */
  needsCode: boolean;
  error: string | null;
}

export const SIGN_IN_FIELDS = `id connectorId state url userCode needsCode error`;

export async function startSignIn(id: string): Promise<SignIn> {
  const data = await gql<{ startSignIn: SignIn }>(
    `mutation ($id: String!) { startSignIn(id: $id) { ${SIGN_IN_FIELDS} } }`,
    { id },
  );
  return data.startSignIn;
}

export async function loadSignIn(signInId: string): Promise<SignIn | null> {
  const data = await gql<{ signIn: SignIn | null }>(
    `query ($id: ID!) { signIn(signInId: $id) { ${SIGN_IN_FIELDS} } }`,
    { id: signInId },
  );
  return data.signIn;
}

export async function submitSignInCode(signInId: string, code: string): Promise<SignIn> {
  const data = await gql<{ submitSignInCode: SignIn }>(
    `mutation ($id: ID!, $code: String!) { submitSignInCode(signInId: $id, code: $code) { ${SIGN_IN_FIELDS} } }`,
    { id: signInId, code },
  );
  return data.submitSignInCode;
}

export async function cancelSignIn(signInId: string): Promise<boolean> {
  const data = await gql<{ cancelSignIn: boolean }>(
    `mutation ($id: ID!) { cancelSignIn(signInId: $id) }`,
    { id: signInId },
  );
  return data.cancelSignIn;
}
