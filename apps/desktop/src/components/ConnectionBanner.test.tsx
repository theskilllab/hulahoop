import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const update = vi.hoisted(() => ({ useUpdateState: vi.fn(), useUpdateAnswer: vi.fn() }));
vi.mock("../appUpdate", () => update);

import { offerRetry, publishConnection } from "../connection";
import { clearOutdated, reportOutdated } from "../serverAge";
import globalCss from "../styles.css?raw";
import css from "./ConnectionBanner.css?raw";
import { ConnectionBanner } from "./ConnectionBanner";

/** The declarations of every rule whose selector list is exactly `selector`. */
function rulesFor(sheet: string, selector: string): string[] {
  const found: string[] = [];
  const plain = sheet.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (match[1].trim() === selector) found.push(match[2]);
  }
  return found;
}

/** The one rule for `selector` in this component's stylesheet. */
function onlyRule(selector: string): string {
  const rules = rulesFor(css, selector);
  expect(rules).toHaveLength(1);
  return rules[0];
}

beforeEach(() => {
  update.useUpdateState.mockReturnValue({ kind: "none" });
  update.useUpdateAnswer.mockReturnValue("unasked");
});

afterEach(() => {
  act(() => publishConnection("ok"));
  act(() => clearOutdated());
  offerRetry(null);
  cleanup();
});

describe("ConnectionBanner", () => {
  it("shows nothing while connected", () => {
    const { container } = render(<ConnectionBanner onSignIn={() => {}} />);
    expect(container.firstChild).toBeNull();
  });

  it("says the connection is lost and offers to retry now", () => {
    const retry = vi.fn();
    offerRetry(retry);
    render(<ConnectionBanner onSignIn={() => {}} />);
    act(() => publishConnection("down"));
    expect(screen.getByRole("status").textContent).toContain(
      "Connection to the server lost. Reconnecting…",
    );
    fireEvent.click(screen.getByRole("button", { name: "Retry now" }));
    expect(retry).toHaveBeenCalledOnce();
  });

  it("offers to sign in, and not to retry, when the server refused", () => {
    const signIn = vi.fn();
    render(<ConnectionBanner onSignIn={signIn} />);
    act(() => publishConnection("refused"));
    expect(screen.getByRole("status").textContent).toContain(
      "Signed out of the server.",
    );
    expect(screen.queryByRole("button", { name: "Retry now" })).toBeNull();
    fireEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(signIn).toHaveBeenCalledOnce();
  });

  it("goes away when the connection is back", () => {
    const { container } = render(<ConnectionBanner onSignIn={() => {}} />);
    act(() => publishConnection("down"));
    expect(container.firstChild).not.toBeNull();
    act(() => publishConnection("ok"));
    expect(container.firstChild).toBeNull();
  });

  describe("when the server is older than the app", () => {
    const outdatedLine =
      "This server is older than the app needs. Update the server.";

    it("says so once, with no button, however many requests were rejected", () => {
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => {
        reportOutdated();
        reportOutdated();
        reportOutdated();
      });
      const banners = screen.getAllByRole("status");
      expect(banners).toHaveLength(1);
      expect(banners[0].textContent).toBe(outdatedLine);
      expect(screen.queryByRole("button")).toBeNull();
    });

    it("gives way to a lost connection, and comes back with it", () => {
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated());
      act(() => publishConnection("down"));
      expect(screen.getByRole("status").textContent).toContain(
        "Connection to the server lost. Reconnecting…",
      );
      expect(screen.getByRole("status").textContent).not.toContain(
        outdatedLine,
      );
      act(() => publishConnection("ok"));
      expect(screen.getByRole("status").textContent).toBe(outdatedLine);
    });

    it("names the screens affected", () => {
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated(["Tasks", "Agents", "Cost"]));
      expect(screen.getByRole("status").textContent).toBe(
        "This server is older than the app needs. Update the server. Affected: Tasks, Agents, Cost.",
      );
    });

    it("names at most three screens, then counts the rest", () => {
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated(["Tasks", "Agents", "Cost", "Inbox", "Settings"]));
      expect(screen.getByRole("status").textContent).toBe(
        "This server is older than the app needs. Update the server. Affected: Tasks, Agents, Cost and 2 more.",
      );
    });

    it("says no more than before when it knows no screen", () => {
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated([]));
      expect(screen.getByRole("status").textContent).toBe(outdatedLine);
    });

    it("keeps the server wording when the update check found no newer app", () => {
      update.useUpdateAnswer.mockReturnValue("none");
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated(["Lumi"]));
      expect(screen.getByRole("status").textContent).toBe(
        "This server is older than the app needs. Update the server. Affected: Lumi.",
      );
    });

    it.each(["pending", "failed", "offered"])(
      "blames neither side when the update check is %s",
      (answer) => {
        update.useUpdateAnswer.mockReturnValue(answer);
        render(<ConnectionBanner onSignIn={() => {}} />);
        act(() => reportOutdated(["Tasks", "Agents", "Cost", "Inbox"]));
        expect(screen.getByRole("status").textContent).toBe(
          "The app and the server are not the same version. They should match. Affected: Tasks, Agents, Cost and 1 more.",
        );
        expect(screen.queryByRole("button")).toBeNull();
      },
    );

    it("blames neither side, naming no screen when none is known", () => {
      update.useUpdateAnswer.mockReturnValue("failed");
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated([]));
      expect(screen.getByRole("status").textContent).toBe(
        "The app and the server are not the same version. They should match.",
      );
    });

    it.each([
      { kind: "available", version: "0.3.0", serverLacks: false, blocked: null },
      { kind: "checking", version: "0.3.0" },
      { kind: "installing", version: "0.3.0" },
      { kind: "failed", version: "0.3.0", reason: "download" },
    ])("leaves the row to the update banner while it shows %j", (state) => {
      update.useUpdateState.mockReturnValue(state);
      update.useUpdateAnswer.mockReturnValue("offered");
      const { container } = render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated(["Lumi"]));
      expect(container.firstChild).toBeNull();
    });

    it("still says the connection is lost while an update is on offer", () => {
      update.useUpdateState.mockReturnValue({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
      update.useUpdateAnswer.mockReturnValue("offered");
      render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated(["Lumi"]));
      act(() => publishConnection("down"));
      expect(screen.getByRole("status").textContent).toContain(
        "Connection to the server lost. Reconnecting…",
      );
    });

    it("goes away when the flag is lowered", () => {
      const { container } = render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated());
      expect(container.firstChild).not.toBeNull();
      act(() => clearOutdated());
      expect(container.firstChild).toBeNull();
    });
  });
});

// jsdom does no layout, so the centring both banners share is read from the
// stylesheet: every state of both banners is laid out by `.conn-banner`.
describe("ConnectionBanner.css", () => {
  it("centres the text and its buttons as one group, wrapped lines too", () => {
    const rule = onlyRule(".conn-banner");
    expect(rule).toMatch(/justify-content:\s*center\s*;/);
    expect(rule).toMatch(/text-align:\s*center\s*;/);
  });

  it("is one compact line tall, and grows rather than cut off wrapped text", () => {
    const rule = onlyRule(".conn-banner");
    expect(rule).toMatch(/min-height:\s*var\(--h-compact\)\s*;/);
    expect(rule).not.toMatch(/(^|[\s;])height:/);
  });

  it("keeps the Lumi pill's room free on both sides, so the group stays centred", () => {
    expect(onlyRule(".conn-banner")).toMatch(
      /padding:\s*var\(--s0\)\s+var\(--lumi-clear\)\s*;/,
    );
  });

  it("keeps the bar's colours and border", () => {
    const rule = onlyRule(".conn-banner");
    expect(rule).toMatch(/background:\s*var\(--warn-soft\)\s*;/);
    expect(rule).toMatch(/(^|[^-])color:\s*var\(--warn\)\s*;/);
    expect(rule).toMatch(/border-top:\s*1px solid var\(--line\)\s*;/);
    expect(rule).toMatch(/grid-column:\s*1 \/ -1\s*;/);
  });

  it("lets the text wrap and shrink, never the buttons", () => {
    const button = onlyRule(".conn-banner .linkbtn");
    expect(button).toMatch(/white-space:\s*nowrap\s*;/);
    expect(button).toMatch(/flex:\s*none\s*;/);
    expect(onlyRule(".conn-banner > span")).toMatch(/min-width:\s*0\s*;/);
  });

  it("has the Lumi pill's footprint as a token in styles.css", () => {
    const root = rulesFor(globalCss, ":root").join("\n");
    expect(root).toMatch(/--lumi-clear:\s*\d+px\s*;/);
  });
});
