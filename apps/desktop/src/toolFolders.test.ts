import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ gql: vi.fn() }));
vi.mock("./api", () => api);

import { addToolFolder, decideToolFolder, removeToolFolder } from "./toolFolders";

const folders = [{ id: "f1", path: "/opt/tools", onPath: ["bin"], why: "", state: "approved" }];

beforeEach(() => api.gql.mockReset());

describe("the tool folder mutations", () => {
  it("adds a folder and returns the repository's folders", async () => {
    api.gql.mockResolvedValue({ addToolFolder: { toolFolders: folders } });
    await expect(addToolFolder("r1", "/opt/tools", ["bin"], "go lives there")).resolves.toEqual(folders);
    const [query, variables] = api.gql.mock.calls[0];
    expect(query).toMatch(/addToolFolder\(/);
    expect(variables).toEqual(expect.objectContaining({ repoId: "r1", path: "/opt/tools", onPath: ["bin"], why: "go lives there" }));
  });

  it("decides a folder and returns the repository's folders", async () => {
    api.gql.mockResolvedValue({ decideToolFolder: { toolFolders: folders } });
    await expect(decideToolFolder("f1", false)).resolves.toEqual(folders);
    const [query, variables] = api.gql.mock.calls[0];
    expect(query).toMatch(/decideToolFolder\(/);
    expect(variables).toEqual(expect.objectContaining({ id: "f1", approve: false }));
  });

  it("removes a folder and returns the repository's folders", async () => {
    api.gql.mockResolvedValue({ removeToolFolder: { toolFolders: [] } });
    await expect(removeToolFolder("f1")).resolves.toEqual([]);
    expect(api.gql.mock.calls[0][0]).toMatch(/removeToolFolder\(/);
  });
});
