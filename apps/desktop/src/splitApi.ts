import { useEffect, useState } from "react";
import { gql } from "./api";

/** One sub-task of a proposed split. */
export interface ProposedSubTask {
  /** From 1. */
  position: number;
  title: string;
  plan: string;
  /** Named only when the project has several repositories. */
  repository: string | null;
  /** Earlier positions and keys of started sub-tasks it starts after. */
  after: string[];
}

/** A split an agent proposed, which the task waits on. */
export interface SplitProposal {
  id: string;
  reason: string;
  proposedBy: string | null;
  createdAt: string;
  subTasks: ProposedSubTask[];
  /** Keys of the sub-tasks the split keeps. */
  keeps: string[];
  /** Keys of the unstarted sub-tasks accepting it replaces. */
  replaces: string[];
  /** A typed answer decided nothing and the person was asked again. */
  askedAgain: boolean;
  /** A decision model reads typed answers. */
  readsAnswers: boolean;
}

/** The split the task waits on; null when it waits on none. */
export async function loadSplitProposal(issueId: string): Promise<SplitProposal | null> {
  const data = await gql<{ issue: { splitProposal: SplitProposal | null } | null }>(
    `query ($id: UUID!) { issue(id: $id) { id splitProposal {
       id reason proposedBy createdAt keeps replaces askedAgain readsAnswers
       subTasks { position title plan repository after }
     } } }`,
    { id: issueId },
  );
  return data.issue?.splitProposal ?? null;
}

/** Accepts the split: its sub-tasks are filed in order. */
export async function acceptSplit(issueId: string): Promise<void> {
  await gql(`mutation ($issueId: UUID!) { acceptSplit(issueId: $issueId) { id status } }`, { issueId });
}

/** Rejects the split; `reason` (null for none) is what the next planning turn reads. */
export async function rejectSplit(issueId: string, reason: string | null): Promise<void> {
  await gql(`mutation ($issueId: UUID!, $reason: String) { rejectSplit(issueId: $issueId, reason: $reason) { id status } }`, {
    issueId,
    reason,
  });
}

/** Answers the split's question in words the server reads. Returns the task's status after. */
export async function answerSplit(issueId: string, answer: string): Promise<string | null> {
  const data = await gql<{ resumeIssue?: { status: string } }>(
    `mutation ($id: UUID!, $answer: String!) { resumeIssue(issueId: $id, answer: $answer) { id status } }`,
    { id: issueId, answer },
  );
  return data.resumeIssue?.status ?? null;
}

/**
 * The split a blocked task's question proposes, loaded when `questionId` is
 * set and again when it changes. Null while loading, when there is none, and
 * on any error: the plain question box is drawn then.
 */
export function useSplitProposal(issueId: string, questionId: string | null): SplitProposal | null {
  const [loaded, setLoaded] = useState<{ for: string; proposal: SplitProposal | null } | null>(null);
  const key = questionId ? `${issueId}/${questionId}` : null;
  useEffect(() => {
    if (!key) return;
    let live = true;
    const settle = (proposal: SplitProposal | null) => {
      if (live) setLoaded({ for: key, proposal });
    };
    loadSplitProposal(issueId).then(settle, () => settle(null));
    return () => {
      live = false;
    };
  }, [issueId, key]);
  return key && loaded?.for === key ? loaded.proposal : null;
}
