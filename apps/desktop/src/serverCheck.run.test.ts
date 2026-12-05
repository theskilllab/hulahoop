/**
 * The check as the app runs it on connect: one request through `gql`, the
 * bundled list compared with the answer, and the banner's flag raised only
 * when something is missing. A check that cannot be made changes nothing.
 */
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ gql: vi.fn() }));
const age = vi.hoisted(() => ({ reportOutdated: vi.fn() }));

vi.mock("./api", () => api);
vi.mock("./serverAge", () => age);
vi.mock("./serverNeeds.json", () => ({
  default: {
    query: { issues: { fields: { id: {}, title: {} }, screens: ["Inbox", "Tasks"], types: [] } },
    mutation: {},
    subscription: {},
  },
}));

import { checkServer, INTROSPECTION } from "./serverCheck";

const ref = (name: string, kind = "OBJECT") => ({ kind, name, ofType: null });
const list = (of: unknown) => ({ kind: "NON_NULL", name: null, ofType: { kind: "LIST", name: null, ofType: of } });

/** What a server answers about itself; `title` is left out when `complete` is false. */
function answer(complete: boolean) {
  const issueFields = [{ name: "id", args: [], type: ref("UUID", "SCALAR") }];
  if (complete) issueFields.push({ name: "title", args: [], type: ref("String", "SCALAR") });
  return {
    __schema: {
      queryType: { name: "QueryRoot" },
      mutationType: { name: "MutationRoot" },
      subscriptionType: null,
      types: [
        { name: "QueryRoot", fields: [{ name: "issues", args: [], type: list(ref("Issue")) }], inputFields: null },
        { name: "MutationRoot", fields: [], inputFields: null },
        { name: "Issue", fields: issueFields, inputFields: null },
        { name: "UUID", fields: null, inputFields: null },
        { name: "String", fields: null, inputFields: null },
      ],
    },
  };
}

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((done) => {
    resolve = done;
  });
  return { promise, resolve };
}

beforeEach(() => {
  api.gql.mockReset();
  age.reportOutdated.mockReset();
});

describe("checkServer", () => {
  it("asks the server once, with the introspection request", async () => {
    api.gql.mockResolvedValue(answer(true));
    await checkServer();
    expect(api.gql).toHaveBeenCalledTimes(1);
    expect(api.gql.mock.calls[0][0]).toBe(INTROSPECTION);
  });

  it("raises the flag with the affected screens when the server lacks a field", async () => {
    api.gql.mockResolvedValue(answer(false));
    await checkServer();
    expect(age.reportOutdated).toHaveBeenCalledTimes(1);
    expect(age.reportOutdated).toHaveBeenCalledWith(["Inbox", "Tasks"]);
  });

  it("raises nothing when the server offers everything", async () => {
    api.gql.mockResolvedValue(answer(true));
    await checkServer();
    expect(age.reportOutdated).not.toHaveBeenCalled();
  });

  it("goes on quietly when the server cannot be asked", async () => {
    api.gql.mockRejectedValue(new Error("introspection is disabled"));
    await expect(checkServer()).resolves.toBeUndefined();
    expect(age.reportOutdated).not.toHaveBeenCalled();
  });

  it.each([
    ["an empty answer", {}],
    ["no answer at all", null],
    ["a schema with no types", { __schema: { queryType: { name: "QueryRoot" } } }],
    ["types that are not a list", { __schema: { queryType: { name: "QueryRoot" }, types: "nope" } }],
  ])("goes on quietly on %s", async (_name, reply) => {
    api.gql.mockResolvedValue(reply);
    await expect(checkServer()).resolves.toBeUndefined();
    expect(age.reportOutdated).not.toHaveBeenCalled();
  });

  it("drops the result of a check that a newer one overtook", async () => {
    const slow = deferred<unknown>();
    api.gql.mockReturnValueOnce(slow.promise).mockResolvedValueOnce(answer(true));
    const first = checkServer();
    await checkServer();
    slow.resolve(answer(false));
    await first;
    expect(age.reportOutdated).not.toHaveBeenCalled();
  });
});
