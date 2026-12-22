/**
 * A link that leaves the app is handed to the shell's `open_url` under either
 * shell, since neither webview follows `target="_blank"`. In a browser tab the
 * click is left alone, and an address that is not a web address never goes out.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

type Bridge = { invoke: ReturnType<typeof vi.fn> };
type Kind = "desktop" | "mobile";
const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

let calls: { command: string; args: unknown }[] = [];
/** Listeners each test installs; an earlier test's would otherwise answer for the next shell. */
let installed: [string, EventListenerOrEventListenerObject][] = [];

function bridgeFor(kind: Kind): Bridge {
  return {
    invoke: vi.fn((command: string, args?: unknown) => {
      if (command === "shell_info") return Promise.resolve({ kind });
      calls.push({ command, args });
      return Promise.resolve(null);
    }),
  };
}

async function install(kind: Kind | "none") {
  if (kind === "none") delete shellWindow.__TAURI_INTERNALS__;
  else shellWindow.__TAURI_INTERNALS__ = bridgeFor(kind);
  vi.resetModules();
  const { loadShell } = await import("./shell");
  await loadShell();
  const { installExternalLinks } = await import("./links");
  const add = vi.spyOn(document, "addEventListener");
  installExternalLinks();
  installed = add.mock.calls.map(([type, listener]) => [type, listener] as [string, EventListenerOrEventListenerObject]);
  add.mockRestore();
}

function linkTo(href: string): HTMLAnchorElement {
  const link = document.createElement("a");
  link.href = href;
  link.target = "_blank";
  link.textContent = "elsewhere";
  document.body.appendChild(link);
  return link;
}

/** Clicks `target` and says whether the page's own handler prevented the default. */
function click(target: Element): boolean {
  let prevented = false;
  // jsdom cannot navigate; read the verdict, then stop it ourselves.
  const watch = (event: Event) => {
    prevented = event.defaultPrevented;
    event.preventDefault();
  };
  window.addEventListener("click", watch);
  target.dispatchEvent(new MouseEvent("click", { bubbles: true, cancelable: true, button: 0 }));
  window.removeEventListener("click", watch);
  return prevented;
}

const tick = () => new Promise((resolve) => setTimeout(resolve, 0));
const opened = () => calls.filter((call) => call.command === "open_url");

beforeEach(() => {
  calls = [];
  document.body.innerHTML = "";
});
afterEach(() => {
  for (const [type, listener] of installed) document.removeEventListener(type, listener);
  installed = [];
  delete shellWindow.__TAURI_INTERNALS__;
});

describe("a link to another site", () => {
  it("is handed to open_url under the mobile shell", async () => {
    await install("mobile");
    const link = linkTo("https://github.com/acme/hulahoop/pull/1");
    expect(click(link)).toBe(true);
    await tick();
    expect(opened()).toEqual([{ command: "open_url", args: { url: link.href } }]);
  });

  it("is handed to open_url under the desktop shell", async () => {
    await install("desktop");
    const link = linkTo("https://github.com/acme/hulahoop/pull/2");
    expect(click(link)).toBe(true);
    await tick();
    expect(opened()).toEqual([{ command: "open_url", args: { url: link.href } }]);
  });

  it("opens as usual in a browser tab", async () => {
    await install("none");
    const link = linkTo("https://github.com/acme/hulahoop/pull/3");
    expect(click(link)).toBe(false);
    await tick();
    expect(calls).toEqual([]);
  });

  it("is found from a click on something inside it, under the mobile shell", async () => {
    await install("mobile");
    const link = linkTo("https://github.com/acme/hulahoop/pull/4");
    const inner = document.createElement("span");
    link.appendChild(inner);
    expect(click(inner)).toBe(true);
    await tick();
    expect(opened()).toEqual([{ command: "open_url", args: { url: link.href } }]);
  });
});

describe("a link that is not a web address", () => {
  for (const kind of ["mobile", "desktop", "none"] as const) {
    it(`is left alone with ${kind === "none" ? "no shell" : `the ${kind} shell`}`, async () => {
      await install(kind);
      const link = linkTo("mailto:someone@example.com");
      expect(click(link)).toBe(false);
      await tick();
      expect(opened()).toEqual([]);
    });
  }
});
