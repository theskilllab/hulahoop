import { gql } from "./core";
import type { IssueStatus } from "./tasks";

export type WorkflowSection = {
  status: IssueStatus;
  title: string;
  owner: string;
  agent: string | null;
  /// The `Users:` line as written: `human`, `@Implementer`, `any`.
  users: string[];
  agents: string[];
  anyAgent: boolean;
  next: IssueStatus | null;
  nexts: IssueStatus[];
  /// Each move with its own reason: what the arrows and the table print.
  transitions: { to: IssueStatus; title: string; when: string | null }[];
  /// The sentence the arrow shows and the transitions table prints.
  when: string | null;
  body: string;
};

export type WorkflowDoc = {
  source: string;
  updatedAt: string | null;
  sections: WorkflowSection[];
  errors: string[];
};

const WORKFLOW_FIELDS = `source updatedAt errors
      sections { status title owner agent users agents anyAgent next nexts when body
        transitions { to title when } }`;

export async function loadWorkflow(workspaceId: string): Promise<WorkflowDoc> {
  const data = await gql<{ workflow: WorkflowDoc }>(
    `query ($w: UUID!) { workflow(workspaceId: $w) { ${WORKFLOW_FIELDS} } }`,
    { w: workspaceId },
  );
  return data.workflow;
}

export async function saveWorkflow(workspaceId: string, source: string): Promise<WorkflowDoc> {
  const data = await gql<{ setWorkflow: WorkflowDoc }>(
    `mutation ($w: UUID!, $s: String!) { setWorkflow(workspaceId: $w, source: $s) { ${WORKFLOW_FIELDS} } }`,
    { w: workspaceId, s: source },
  );
  return data.setWorkflow;
}
