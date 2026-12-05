import { gql } from "./api";

/**
 * A folder on the runner's machine that runs in a repository may read, once a
 * person approved it, with the sub-folders of it that go on a run's PATH.
 */
export interface ToolFolder {
  id: string;
  path: string;
  /** Sub-folders put on a run's PATH, in order; `.` is the folder itself. */
  onPath: string[];
  /** Why the folder is needed; "" when a person added it without a reason. */
  why: string;
  /** `pending`, `approved` or `refused`. */
  state: string;
  /** The agent whose run asked for it; null when a person added it. */
  askedBy: string | null;
  /** The task whose run asked for it. */
  issueKey: string | null;
  decidedBy: string | null;
  createdAt: string;
  decidedAt: string | null;
}

const TOOL_FOLDER_FIELDS = `id path onPath why state askedBy issueKey decidedBy createdAt decidedAt`;

/** Adds a folder an owner enters, approved by that act; returns the repository's folders. */
export async function addToolFolder(repoId: string, path: string, onPath: string[], why: string): Promise<ToolFolder[]> {
  const data = await gql<{ addToolFolder: { toolFolders: ToolFolder[] } }>(
    `mutation ($repoId: UUID!, $path: String!, $onPath: [String!]!, $why: String) {
       addToolFolder(repoId: $repoId, path: $path, onPath: $onPath, why: $why) { toolFolders { ${TOOL_FOLDER_FIELDS} } }
     }`,
    { repoId, path, onPath, why },
  );
  return data.addToolFolder.toolFolders;
}

/** Approves or refuses a folder; returns the repository's folders. */
export async function decideToolFolder(id: string, approve: boolean): Promise<ToolFolder[]> {
  const data = await gql<{ decideToolFolder: { toolFolders: ToolFolder[] } }>(
    `mutation ($id: UUID!, $approve: Boolean!) {
       decideToolFolder(id: $id, approve: $approve) { toolFolders { ${TOOL_FOLDER_FIELDS} } }
     }`,
    { id, approve },
  );
  return data.decideToolFolder.toolFolders;
}

/** Removes a folder, whatever its state; returns the repository's folders. */
export async function removeToolFolder(id: string): Promise<ToolFolder[]> {
  const data = await gql<{ removeToolFolder: { toolFolders: ToolFolder[] } }>(
    `mutation ($id: UUID!) { removeToolFolder(id: $id) { toolFolders { ${TOOL_FOLDER_FIELDS} } } }`,
    { id },
  );
  return data.removeToolFolder.toolFolders;
}
