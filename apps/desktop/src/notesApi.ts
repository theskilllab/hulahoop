import { gql } from "./api";

/** A private note Lumi holds about the signed-in person. */
export interface LumiNote {
  id: string;
  /** decision, convention, preference, fact or gotcha. */
  kind: string;
  title: string;
  body: string;
  /** `lumi` when Lumi saved it. */
  author: string;
  updatedAt: string;
}

/** The signed-in person's private notes in the workspace, in the server's order. */
export async function loadMyNotes(workspaceId: string): Promise<LumiNote[]> {
  // `scope: "person"` also returns the shared person notes agents save; only the private ones are the person's own.
  const data = await gql<{ memories: (LumiNote & { privateTo: string | null })[] }>(
    `query ($workspaceId: UUID!) { memories(workspaceId: $workspaceId, scope: "person") { id kind title body author updatedAt privateTo } }`,
    { workspaceId },
  );
  return data.memories.filter((note) => note.privateTo !== null);
}

/** Deletes a note for good. Throws the server's refusal. */
export async function forgetNote(id: string): Promise<boolean> {
  const data = await gql<{ forgetMemory: boolean }>(`mutation ($id: UUID!) { forgetMemory(id: $id) }`, { id });
  return data.forgetMemory;
}
