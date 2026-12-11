import { useEffect, useState } from "react";
import { gql } from "./api";

/** A turn the decision model's reading stopped, which the task waits on. */
export interface StoppedTurn {
  runId: string;
  /** The agent whose turn was stopped, by name. */
  agent: string;
  /** The agent a continue hands the task to, by name; null when the workflow names nobody or a person is next. */
  nextAgent: string | null;
  /** The decision model's short name: "Jev", "Clef". */
  reader: string;
  probability: number;
  /** The reading in words: "asking you something". */
  read: string;
}

/** The stopped turn the task waits on; null when it waits on none. */
export async function loadStoppedTurn(issueId: string): Promise<StoppedTurn | null> {
  const data = await gql<{ issue: { stoppedTurn: StoppedTurn | null } | null }>(
    `query ($id: UUID!) { issue(id: $id) { id stoppedTurn { runId agent nextAgent reader probability read } } }`,
    { id: issueId },
  );
  return data.issue?.stoppedTurn ?? null;
}

/** Continues past the stopped turn: the task goes on to the next agent. */
export async function passTurn(issueId: string): Promise<void> {
  await gql(`mutation ($issueId: UUID!) { passTurn(issueId: $issueId) { id status } }`, { issueId });
}

/** Sends the stopped agent an answer, which gives it another turn with it. */
export async function answerStoppedTurn(issueId: string, answer: string): Promise<void> {
  await gql(`mutation ($id: UUID!, $answer: String!) { resumeIssue(issueId: $id, answer: $answer) { id } }`, {
    id: issueId,
    answer,
  });
}

/**
 * The stopped turn a blocked task's server note is about, loaded when
 * `noteId` is set and again when it changes. Null while loading, when there
 * is none, and on any error: the plain reason and Resume are drawn then.
 */
export function useStoppedTurn(issueId: string, noteId: string | null): StoppedTurn | null {
  const [loaded, setLoaded] = useState<{ for: string; turn: StoppedTurn | null } | null>(null);
  const key = noteId ? `${issueId}/${noteId}` : null;
  useEffect(() => {
    if (!key) return;
    let live = true;
    const settle = (turn: StoppedTurn | null) => {
      if (live) setLoaded({ for: key, turn });
    };
    loadStoppedTurn(issueId).then(settle, () => settle(null));
    return () => {
      live = false;
    };
  }, [issueId, key]);
  return key && loaded?.for === key ? loaded.turn : null;
}
