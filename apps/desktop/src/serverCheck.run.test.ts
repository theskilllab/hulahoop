/**
 * The check as the app runs it on connect: one request through `gql`, the
 * bundled list compared with the answer, and the banner's flag raised only
 * when something is missing. A check that cannot be made changes nothing.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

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

import { checkServer, INTROSPECTION, whenServerLacks } from "./serverCheck";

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

describe("whenServerLacks", () => {
  /** A listener subscribed for one test; stopped after it so the next test starts with none. */
  function listen() {
    const listener = vi.fn();
    stops.push(whenServerLacks(listener));
    return listener;
  }

  const stops: (() => void)[] = [];

  afterEach(() => {
    for (const stop of stops.splice(0)) stop();
  });

  it("hands the schema the check loaded to a listener when the server lacks something", async () => {
    const listener = listen();
    const reply = answer(false);
    api.gql.mockResolvedValue(reply);
    await checkServer();
    expect(listener).toHaveBeenCalledTimes(1);
    expect(listener).toHaveBeenCalledWith(reply.__schema);
    expect(api.gql).toHaveBeenCalledTimes(1);
  });

  it("calls every listener", async () => {
    const first = listen();
    const second = listen();
    api.gql.mockResolvedValue(answer(false));
    await checkServer();
    expect(first).toHaveBeenCalledTimes(1);
    expect(second).toHaveBeenCalledTimes(1);
  });

  it("calls no listener when the server offers everything", async () => {
    const listener = listen();
    api.gql.mockResolvedValue(answer(true));
    await checkServer();
    expect(listener).not.toHaveBeenCalled();
  });

  it("calls no listener when the server cannot be asked", async () => {
    const listener = listen();
    api.gql.mockRejectedValue(new Error("introspection is disabled"));
    await checkServer();
    expect(listener).not.toHaveBeenCalled();
  });

  it("calls no listener for a check that a newer one overtook", async () => {
    const listener = listen();
    const slow = deferred<unknown>();
    api.gql.mockReturnValueOnce(slow.promise).mockResolvedValueOnce(answer(true));
    const first = checkServer();
    await checkServer();
    slow.resolve(answer(false));
    await first;
    expect(listener).not.toHaveBeenCalled();
  });

  it("calls a listener no more once it is stopped", async () => {
    const listener = vi.fn();
    const stop = whenServerLacks(listener);
    stop();
    api.gql.mockResolvedValue(answer(false));
    await checkServer();
    expect(listener).not.toHaveBeenCalled();
  });
});
