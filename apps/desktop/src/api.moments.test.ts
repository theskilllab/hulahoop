import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { GqlError, gql } from "./api";

function serverAnswers(body: unknown) {
  vi.stubGlobal(
    "fetch",
    vi.fn(async () => new Response(JSON.stringify(body), { status: 200 })),
  );
}

beforeEach(() => {
  localStorage.setItem("hulahoop.url", "http://127.0.0.1:7777");
  localStorage.setItem("hulahoop.token", "secret");
  vi.stubEnv("TZ", "Asia/Jakarta");
});

afterEach(() => {
  vi.unstubAllGlobals();
  vi.unstubAllEnvs();
});

describe("gql errors that name a moment", () => {
  it("words the moment in the device's clock", async () => {
    const at = new Date();
    at.setMilliseconds(0);
    const token = `{at:${at.toISOString().replace(".000Z", "Z")}}`;
    const local = at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
    serverAnswers({ errors: [{ message: `GitHub's rate limit was reached; syncing again after ${token}` }] });

    const thrown = await gql("mutation { syncPullRequests }").catch((error: unknown) => error);

    expect(thrown).toBeInstanceOf(GqlError);
    expect((thrown as Error).message).toBe(`GitHub's rate limit was reached; syncing again after ${local}`);
  });
});
