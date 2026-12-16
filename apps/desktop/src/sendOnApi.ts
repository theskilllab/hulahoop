import { gql } from "./api";

/** What answering without a turn would do on a task blocked on an agent's question. */
export interface SendOnOffer {
  /** The agent that asked, by name: it will not run. */
  asker: string;
  /** The agent that starts; null when the task goes to a person or nobody answers to the name. */
  nextAgent: string | null;
  /** The status the task will be in, as written for people ("In review"). */
  status: string;
}

/** Answers without a turn: the answer stays on the task and the task goes on without the agent that asked. */
export async function sendOnIssue(issueId: string, answer: string): Promise<void> {
  await gql(`mutation ($id: UUID!, $answer: String!) { sendOnIssue(issueId: $id, answer: $answer) { id status } }`, {
    id: issueId,
    answer,
  });
}
