/**
 * The page's own handlers under the mobile shell: links, dragging the window
 * and the local-run gate each used to look at the bridge themselves, and the
 * mobile shell has a bridge but none of their commands.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

let asked: string[] = [];

async function mobileShell() {
  shellWindow.__TAURI_INTERNALS__ = {
    invoke: vi.fn((command: string) => {
      if (command === "shell_info") return Promise.resolve({ kind: "mobile" });
      asked.push(command);
      return Promise.reject(new Error(`Command ${command} not found`));
    }),
  };
  vi.resetModules();
  const { loadShell } = await import("./shell");
  await loadShell();
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));

beforeEach(() => {
  asked = [];
  document.body.innerHTML = "";
});
afterEach(() => {
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("under the mobile shell", () => {
  it("a link to another site does not ask for open_url", async () => {
    await mobileShell();
    const { installExternalLinks } = await import("./links");
    installExternalLinks();
    const link = document.createElement("a");
    link.href = "https://elsewhere.example/page";
    link.target = "_blank";
    document.body.appendChild(link);
    // jsdom cannot navigate; stop it after the page's own handler has seen the click.
    const stop = (event: Event) => event.preventDefault();
    window.addEventListener("click", stop);
    link.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
    window.removeEventListener("click", stop);
    await tick();
    expect(asked).not.toContain("open_url");
  });

  it("a press on a drag row does not ask for start_drag", async () => {
    await mobileShell();
    const { installDrag } = await import("./drag");
    installDrag();
    const row = document.createElement("div");
    row.dataset.drag = "";
    document.body.appendChild(row);
    row.dispatchEvent(new MouseEvent("mousedown", { bubbles: true, button: 0 }));
    await tick();
    expect(asked).not.toContain("start_drag");
  });

  it("the local-run gate is idle without asking for connection", async () => {
    await mobileShell();
    const { localRuns } = await import("./localRuns");
    await expect(localRuns()).resolves.toBe("idle");
    expect(asked).not.toContain("connection");
  });
});
