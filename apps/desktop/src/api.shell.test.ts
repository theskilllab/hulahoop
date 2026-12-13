/**
 * An address typed without a scheme: iOS refuses plain http and the app adds no
 * exception, so on the mobile shell it means https. On the desktop and in a
 * browser tab it stays http.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

async function under(kind: "mobile" | "desktop") {
  shellWindow.__TAURI_INTERNALS__ = {
    invoke: vi.fn((command: string) =>
      command === "shell_info" ? Promise.resolve({ kind }) : Promise.reject(new Error(`Command ${command} not found`)),
    ),
  };
  vi.resetModules();
  const { loadShell } = await import("./shell");
  await loadShell();
  return import("./api");
}

beforeEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("normalizeServer and the shell", () => {
  it("adds https on the mobile shell", async () => {
    const { normalizeServer } = await under("mobile");
    expect(normalizeServer("host.example")).toBe("https://host.example");
    expect(normalizeServer("host.example:9000/")).toBe("https://host.example:9000");
  });

  it("keeps a scheme that was typed on the mobile shell", async () => {
    const { normalizeServer } = await under("mobile");
    expect(normalizeServer("http://host.example")).toBe("http://host.example");
  });

  it("adds http on the desktop shell", async () => {
    const { normalizeServer } = await under("desktop");
    expect(normalizeServer("host.example")).toBe("http://host.example");
  });

  it("adds http in a browser tab", async () => {
    vi.resetModules();
    const { normalizeServer } = await import("./api");
    expect(normalizeServer("host.example")).toBe("http://host.example");
  });
});
