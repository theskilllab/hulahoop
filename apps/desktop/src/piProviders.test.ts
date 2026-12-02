import { describe, expect, it } from "vitest";
import * as piProviders from "./piProviders";
import { servesPiModel } from "./piProviders";

describe("servesPiModel", () => {
  it("serves a model only from the entry for its provider", () => {
    expect(servesPiModel("claude-api", "anthropic/claude-sonnet-4")).toBe(true);
    expect(servesPiModel("opencode-go", "opencode-go/glm-5")).toBe(true);
    expect(servesPiModel("opencode-go", "anthropic/claude-sonnet-4")).toBe(false);
    expect(servesPiModel("claude-api", "no-provider")).toBe(false);
  });

  it("knows no Pi login that serves every model", () => {
    expect(servesPiModel("pi", "anthropic/claude-sonnet-4")).toBe(false);
    expect(servesPiModel("pi", "kimi-coding/k2")).toBe(false);
    expect("PI_LOGIN" in piProviders).toBe(false);
  });
});
