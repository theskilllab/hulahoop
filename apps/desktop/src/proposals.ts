import { gql } from "./api";

/** A task a proposal names: the one it came from or the one it became. */
export interface ProposalTask {
  id: string;
  key: string;
  title: string;
}

/** A task an agent proposed for work nobody planned; a person accepts or dismisses it. */
export interface TaskProposal {
  id: string;
  title: string;
  /** What to do, in full. */
  body: string;
  reason: string;
  state: string;
  createdAt: string;
  projectId: string | null;
  /** The agent's name; null when the agent is gone. */
  proposedBy: string | null;
  /** The task the agent was working on; null when it was deleted. */
  fromTask: ProposalTask | null;
  /** The task it became, once accepted. */
  task: ProposalTask | null;
}

/** What one accept or dismiss did to one proposal. */
export interface ProposalOutcome {
  id: string;
  /** Its state after the call; null when there is no such proposal for this person. */
  state: string | null;
  /** The task this call filed. */
  task: ProposalTask | null;
  /** Why nothing happened to this one. */
  error: string | null;
}

const TASK = "{ id key title }";
const OUTCOME = `id state error task ${TASK}`;

/** A workspace's open proposals, newest first. */
export async function loadProposals(workspaceId: string): Promise<TaskProposal[]> {
  const data = await gql<{ taskProposals: TaskProposal[] }>(
    `query ($workspaceId: UUID!) { taskProposals(workspaceId: $workspaceId) { id title body reason state createdAt projectId proposedBy fromTask ${TASK} task ${TASK} } }`,
    { workspaceId },
  );
  // A server too old to know proposals answers with nothing; say so rather than hand on undefined.
  if (!Array.isArray(data?.taskProposals)) throw new Error("the server sent no proposals");
  return data.taskProposals;
}

/** Files each proposal in Backlog at `priority`; one outcome per id, in order. */
export async function acceptProposals(ids: string[], priority: string): Promise<ProposalOutcome[]> {
  const data = await gql<{ acceptProposals: ProposalOutcome[] }>(
    `mutation ($ids: [UUID!]!, $priority: String) { acceptProposals(ids: $ids, priority: $priority) { ${OUTCOME} } }`,
    { ids, priority },
  );
  return data.acceptProposals;
}

/** Turns each proposal down; one outcome per id, in order. */
export async function dismissProposals(ids: string[]): Promise<ProposalOutcome[]> {
  const data = await gql<{ dismissProposals: ProposalOutcome[] }>(
    `mutation ($ids: [UUID!]!) { dismissProposals(ids: $ids) { ${OUTCOME} } }`,
    { ids },
  );
  return data.dismissProposals;
}

export { useProposals } from "./useProposals";
