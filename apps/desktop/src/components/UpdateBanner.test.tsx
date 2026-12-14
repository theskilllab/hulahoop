/**
 * The update banner's words and buttons for each state of the update store,
 * its giving way to a lost connection, and its taking the row while the server
 * lacks something the app needs. The store is mocked: its own
 * flow is tested in `appUpdate.test.ts`.
 */
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { publishConnection } from "../connection";
import { clearOutdated, reportOutdated } from "../serverAge";

const store = vi.hoisted(() => ({
  useUpdateState: vi.fn(),
  useOfferedNotes: vi.fn(),
  installUpdate: vi.fn(),
  dismissUpdate: vi.fn(),
  startUpdateChecks: vi.fn(),
  checkForUpdate: vi.fn(),
}));
vi.mock("../appUpdate", () => store);

import css from "./UpdateBanner.css?raw";
import { UpdateBanner } from "./UpdateBanner";

const stop = vi.fn();

beforeEach(() => {
  store.startUpdateChecks.mockReturnValue(stop);
  store.installUpdate.mockResolvedValue(undefined);
  store.useOfferedNotes.mockReturnValue(null);
});

afterEach(() => {
  act(() => publishConnection("ok"));
  act(() => clearOutdated());
});

function shows(state: unknown) {
  store.useUpdateState.mockReturnValue(state);
  return render(<UpdateBanner />);
}

function buttons(): string[] {
  return screen.queryAllByRole("button").map((button) => button.textContent ?? "");
}

const LOCAL_RUN = " A local run is active; it installs when the run has finished.";
const UNREACHABLE = " This Mac's own server did not answer, so the app could not check for an active run.";

describe("UpdateBanner", () => {
  it("shows nothing when there is no update", () => {
    const { container } = shows({ kind: "none" });
    expect(container.firstChild).toBeNull();
  });

  it("starts the checks when it mounts and stops them when it goes", () => {
    const { unmount } = shows({ kind: "none" });
    expect(store.startUpdateChecks).toHaveBeenCalledOnce();
    unmount();
    expect(stop).toHaveBeenCalledOnce();
  });

  it.each([
    [
      { kind: "available", version: "0.3.0", serverLacks: false, blocked: null },
      "Version 0.3.0 is available.",
      ["Restart to update", "Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: true, blocked: null },
      "Version 0.3.0 needs a newer server. Update the server first.",
      ["Update anyway", "Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: false, blocked: "run" },
      `Version 0.3.0 is available.${LOCAL_RUN}`,
      ["Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: true, blocked: "run" },
      `Version 0.3.0 needs a newer server. Update the server first.${LOCAL_RUN}`,
      ["Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: false, blocked: "unreachable" },
      `Version 0.3.0 is available.${UNREACHABLE}`,
      ["Install anyway", "Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: true, blocked: "unreachable" },
      `Version 0.3.0 needs a newer server. Update the server first.${UNREACHABLE}`,
      ["Update anyway", "Dismiss"],
    ],
    [{ kind: "checking", version: "0.3.0" }, "Checking whether version 0.3.0 can be installed…", []],
    [{ kind: "installing", version: "0.3.0" }, "Downloading version 0.3.0…", []],
    [
      { kind: "failed", version: "0.3.0", reason: "signature" },
      "Version 0.3.0 was not installed: its signature does not match.",
      ["Dismiss"],
    ],
    [
      { kind: "failed", version: "0.3.0", reason: "download" },
      "Version 0.3.0 could not be downloaded.",
      ["Try again", "Dismiss"],
    ],
    [
      { kind: "failed", version: "0.3.0", reason: "install" },
      "Version 0.3.0 could not be installed.",
      ["Try again", "Dismiss"],
    ],
  ])("for %j says %j", (state, text, actions) => {
    shows(state);
    const banner = screen.getByRole("status");
    expect(banner.classList.contains("conn-banner")).toBe(true);
    expect(banner.classList.contains("update-banner")).toBe(true);
    const words = [...banner.querySelectorAll("button")].reduce(
      (rest, button) => rest.replace(button.textContent ?? "", ""),
      banner.textContent ?? "",
    );
    expect(words.trim()).toBe(text);
    expect(buttons()).toEqual(actions);
  });

  it.each(["Restart to update", "Update anyway"])("%s installs the update", (label) => {
    shows({ kind: "available", version: "0.3.0", serverLacks: label === "Update anyway", blocked: null });
    fireEvent.click(screen.getByRole("button", { name: label }));
    expect(store.installUpdate).toHaveBeenCalledOnce();
    expect(store.dismissUpdate).not.toHaveBeenCalled();
  });

  it("Install anyway installs the update when the local server could not be asked", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: "unreachable" });
    fireEvent.click(screen.getByRole("button", { name: "Install anyway" }));
    expect(store.installUpdate).toHaveBeenCalledOnce();
  });

  it("offers no install while a local run is active", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: "run" });
    expect(screen.queryByRole("button", { name: /update|install/i })).toBeNull();
  });

  it("never says a run is active when the local server could not be asked", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: "unreachable" });
    expect(screen.getByRole("status").textContent).not.toMatch(/run is active/);
  });

  it("Try again installs the update again", () => {
    shows({ kind: "failed", version: "0.3.0", reason: "download" });
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(store.installUpdate).toHaveBeenCalledOnce();
  });

  it("Dismiss dismisses and installs nothing", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(store.dismissUpdate).toHaveBeenCalledOnce();
    expect(store.installUpdate).not.toHaveBeenCalled();
  });

  it.each(["down", "refused"] as const)("gives way while the connection is %s", (connection) => {
    act(() => publishConnection(connection));
    const { container } = shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    expect(container.firstChild).toBeNull();
  });

});

describe("UpdateBanner while the server lacks something the app needs", () => {
  const OUT_OF_DATE = "This app is out of date. Update the app.";
  const NEEDS_SERVER = "Version 0.3.0 needs a newer server. Update the server first.";
  const AFFECTED = " Affected: Tasks, Agents, Cost and 2 more.";

  beforeEach(() => {
    act(() => reportOutdated(["Tasks", "Agents", "Cost", "Inbox", "Settings"]));
  });

  function words(): string {
    const banner = screen.getByRole("status");
    return [...banner.querySelectorAll("button")]
      .reduce((rest, button) => rest.replace(button.textContent ?? "", ""), banner.textContent ?? "")
      .trim();
  }

  it.each([
    [{ kind: "available", version: "0.3.0", serverLacks: false, blocked: null }, OUT_OF_DATE + AFFECTED, ["Restart to update"]],
    [{ kind: "available", version: "0.3.0", serverLacks: false, blocked: "run" }, OUT_OF_DATE + AFFECTED + LOCAL_RUN, []],
    [
      { kind: "available", version: "0.3.0", serverLacks: false, blocked: "unreachable" },
      OUT_OF_DATE + AFFECTED + UNREACHABLE,
      ["Install anyway"],
    ],
    [{ kind: "available", version: "0.3.0", serverLacks: true, blocked: null }, NEEDS_SERVER + AFFECTED, ["Update anyway"]],
    [{ kind: "available", version: "0.3.0", serverLacks: true, blocked: "run" }, NEEDS_SERVER + AFFECTED + LOCAL_RUN, []],
    [
      { kind: "available", version: "0.3.0", serverLacks: true, blocked: "unreachable" },
      NEEDS_SERVER + AFFECTED + UNREACHABLE,
      ["Update anyway"],
    ],
    [{ kind: "checking", version: "0.3.0" }, "Checking whether version 0.3.0 can be installed…", []],
    [{ kind: "installing", version: "0.3.0" }, "Downloading version 0.3.0…", []],
    [{ kind: "failed", version: "0.3.0", reason: "signature" }, "Version 0.3.0 was not installed: its signature does not match.", []],
    [{ kind: "failed", version: "0.3.0", reason: "download" }, "Version 0.3.0 could not be downloaded.", ["Try again"]],
    [{ kind: "failed", version: "0.3.0", reason: "install" }, "Version 0.3.0 could not be installed.", ["Try again"]],
  ])("takes the row for %j, says %j and offers no Dismiss", (state, text, actions) => {
    shows(state);
    const banner = screen.getByRole("status");
    expect(banner.classList.contains("update-banner")).toBe(true);
    expect(words()).toBe(text);
    expect(buttons()).toEqual(actions);
  });

  it("names no screen when none is known", () => {
    act(() => clearOutdated());
    act(() => reportOutdated([]));
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    expect(words()).toBe(OUT_OF_DATE);
  });

  it("names the screens as the connection banner does", () => {
    act(() => clearOutdated());
    act(() => reportOutdated(["Lumi"]));
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    expect(words()).toBe(`${OUT_OF_DATE} Affected: Lumi.`);
  });

  it("Restart to update installs the update", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    fireEvent.click(screen.getByRole("button", { name: "Restart to update" }));
    expect(store.installUpdate).toHaveBeenCalledOnce();
  });

  it("shows nothing when there is no update, leaving the row to the connection banner", () => {
    const { container } = shows({ kind: "none" });
    expect(container.firstChild).toBeNull();
  });

  it.each(["down", "refused"] as const)("still gives way while the connection is %s", (connection) => {
    act(() => publishConnection(connection));
    const { container } = shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    expect(container.firstChild).toBeNull();
  });

  it("keeps Dismiss and its own wording once the server lacks nothing again", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, blocked: null });
    act(() => clearOutdated());
    expect(words()).toBe("Version 0.3.0 is available.");
    expect(buttons()).toEqual(["Restart to update", "Dismiss"]);
  });
});

describe("UpdateBanner.css", () => {
  it("colours the banner with the accent pair, with two classes so bundle order cannot undo it", () => {
    const rule = /\.conn-banner\.update-banner\s*\{([^}]*)\}/.exec(css);
    expect(rule).not.toBeNull();
    expect(rule![1]).toMatch(/background:\s*var\(--accent-soft\)/);
    expect(rule![1]).toMatch(/(^|[^-])color:\s*var\(--accent-text\)/);
  });

  it("changes only the colours, so it keeps the connection banner's centred layout", () => {
    const rule = /\.conn-banner\.update-banner\s*\{([^}]*)\}/.exec(css);
    const properties = rule![1]
      .replace(/\/\*[\s\S]*?\*\//g, "")
      .split(";")
      .map((declaration) => declaration.split(":")[0].trim())
      .filter((property) => property !== "");
    expect(properties.sort()).toEqual(["background", "color"]);
  });
});
