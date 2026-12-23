import type { LumiAction, LumiSkipped } from "../lumiApi";
import type { CreatedRoutine } from "../routineApi";
import { gql } from "./core";
import { LUMI_ACTION_FIELDS } from "./tasks";
import type { Workspace } from "./workspace";

/** A task Lumi read while answering. */
export interface LumiSource {
  issueId: string;
  key: string;
  title: string;
}

/** An artifact Lumi read while answering. */
export interface LumiArtifactSource {
  artifactId: string;
  title: string;
  attachedTo: string;
}

/** One turn of the Lumi conversation. A `lumi` row lists what Lumi did while answering. */
export interface LumiMessage {
  id: string;
  role: "user" | "lumi";
  body: string;
  context: string | null;
  createdAt: string;
  /** Who asked; null on Lumi's rows and on questions older than the field. */
  askedBy: string | null;
  /** On a question Lumi is still answering: the task it last read. Null otherwise. */
  reading: LumiSource | null;
  /** On an answer: the tasks Lumi read for it, first read first, at most 8. */
  sources: LumiSource[];
  /** On an answer: the artifacts Lumi read for it, first read first, at most 8. */
  artifactSources: LumiArtifactSource[];
  /** On an answer: the changes Lumi made or tried, in order. */
  actions: LumiAction[];
  /** On an answer: quick replies the person can pick as the next question. */
  chips: string[];
  /** On an answer: what Lumi chose not to do, and why. */
  skipped: LumiSkipped[];
  /** On a routine's report: the routine. Null on every other message. */
  routineId: string | null;
  /** On a routine's report: its title, "Daily recap · 11 Dec". */
  title: string | null;
  /** On a reply: the routines its job created, deleted ones too. */
  createdRoutines: CreatedRoutine[];
}

const LUMI_FIELDS = `id role body context createdAt askedBy reading { issueId key title } sources { issueId key title } artifactSources { artifactId title attachedTo } actions { ${LUMI_ACTION_FIELDS} } chips skipped { task { issueId key title } reason } routineId title createdRoutines { id name schedule at deleted }`;

export async function loadLumiMessages(workspaceId: string): Promise<LumiMessage[]> {
  const data = await gql<{ lumiMessages: LumiMessage[] }>(
    `query ($id: UUID!) { lumiMessages(workspaceId: $id) { ${LUMI_FIELDS} } }`,
    { id: workspaceId },
  );
  return data.lumiMessages;
}

/** The question lands at once; the answer arrives as its own message later. */
export async function askLumi(
  workspaceId: string,
  text: string,
  context?: string,
): Promise<LumiMessage> {
  const data = await gql<{ askLumi: LumiMessage }>(
    `mutation ($id: UUID!, $text: String!, $context: String) {
       askLumi(workspaceId: $id, text: $text, context: $context) { ${LUMI_FIELDS} }
     }`,
    { id: workspaceId, text, context: context ?? null },
  );
  return data.askLumi;
}

export async function setWorkspaceLumi(
  workspaceId: string,
  harness: string,
  model: string,
): Promise<Workspace> {
  const data = await gql<{ setWorkspaceLumi: Workspace }>(
    `mutation ($id: UUID!, $harness: String!, $model: String!) {
       setWorkspaceLumi(workspaceId: $id, harness: $harness, model: $model) {
         id name slug defaultPrefix lumiHarness lumiModel timeZone
       }
     }`,
    { id: workspaceId, harness, model },
  );
  return data.setWorkspaceLumi;
}
