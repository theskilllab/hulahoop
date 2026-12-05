import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { gql } from "./api";
import { clearOutdated, reportOutdated, useOutdated } from "./serverAge";

/** The server answers every request with this body, as async-graphql does: HTTP 200. */
function serverAnswers(body: unknown) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(JSON.stringify(body), { status: 200 })),
  );
}

beforeEach(() => {
  localStorage.setItem("hulahoop.url", "http://127.0.0.1:7777");
  localStorage.setItem("hulahoop.token", "secret");
});

afterEach(() => {
  act(() => clearOutdated());
  vi.unstubAllGlobals();
});

describe("gql against a server older than the app", () => {
  it("throws a readable message instead of the server's text, and raises the flag", async () => {
    serverAnswers({
      errors: [{ message: 'Unknown field "x" on type "Issue".' }],
    });
    const flag = renderHook(() => useOutdated());
    let thrown: unknown;
    await act(async () => {
      thrown = await gql("{ issue { x } }").catch((error: unknown) => error);
    });
    expect(thrown).toBeInstanceOf(Error);
    expect((thrown as Error).message).toBe(
      "Could not load: this server is older than the app needs.",
    );
    expect((thrown as Error).message).not.toContain("Unknown field");
    expect(flag.result.current).toBe(true);
  });

  it("says it could not save when a mutation is rejected", async () => {
    serverAnswers({
      errors: [
        {
          message:
            'Unknown argument "issueId" on field "approve" of type "MutationRoot".',
        },
      ],
    });
    await expect(gql("mutation { approve(issueId: 1) }")).rejects.toThrow(
      "Could not save: this server is older than the app needs.",
    );
  });

  it("raises the flag again after a reconnect lowered it, when the server is still old", async () => {
    serverAnswers({
      errors: [{ message: 'Unknown field "x" on type "Issue".' }],
    });
    const flag = renderHook(() => useOutdated());
    await act(async () => void (await gql("{ issue { x } }").catch(() => {})));
    act(() => clearOutdated());
    expect(flag.result.current).toBe(false);
    await act(async () => void (await gql("{ issue { x } }").catch(() => {})));
    expect(flag.result.current).toBe(true);
  });
});

describe("gql with any other error", () => {
  it("throws the server's text as before and leaves the flag down", async () => {
    serverAnswers({ errors: [{ message: "not found" }] });
    const flag = renderHook(() => useOutdated());
    await act(async () => {
      await expect(gql("{ issue { id } }")).rejects.toThrow(/^not found$/);
    });
    expect(flag.result.current).toBe(false);
  });

  it("resolves data and leaves a raised flag as it was", async () => {
    serverAnswers({ data: { issue: { id: "i1" } } });
    act(() => reportOutdated());
    const flag = renderHook(() => useOutdated());
    await expect(gql("{ issue { id } }")).resolves.toEqual({
      issue: { id: "i1" },
    });
    expect(flag.result.current).toBe(true);
  });
});
