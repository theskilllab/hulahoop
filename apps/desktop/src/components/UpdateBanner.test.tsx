/**
 * The update banner's words and buttons for each state of the update store,
 * and its giving way to the connection banner. The store is mocked: its own
 * flow is tested in `appUpdate.test.ts`.
 */
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { publishConnection } from "../connection";
import { clearOutdated, reportOutdated } from "../serverAge";

const store = vi.hoisted(() => ({
  useUpdateState: vi.fn(),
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
      { kind: "available", version: "0.3.0", serverLacks: false, localRun: false },
      "Version 0.3.0 is available.",
      ["Restart to update", "Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: true, localRun: false },
      "Version 0.3.0 needs a newer server. Update the server first.",
      ["Update anyway", "Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: false, localRun: true },
      `Version 0.3.0 is available.${LOCAL_RUN}`,
      ["Restart to update", "Dismiss"],
    ],
    [
      { kind: "available", version: "0.3.0", serverLacks: true, localRun: true },
      `Version 0.3.0 needs a newer server. Update the server first.${LOCAL_RUN}`,
      ["Update anyway", "Dismiss"],
    ],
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
    shows({ kind: "available", version: "0.3.0", serverLacks: label === "Update anyway", localRun: false });
    fireEvent.click(screen.getByRole("button", { name: label }));
    expect(store.installUpdate).toHaveBeenCalledOnce();
    expect(store.dismissUpdate).not.toHaveBeenCalled();
  });

  it("Try again installs the update again", () => {
    shows({ kind: "failed", version: "0.3.0", reason: "download" });
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(store.installUpdate).toHaveBeenCalledOnce();
  });

  it("Dismiss dismisses and installs nothing", () => {
    shows({ kind: "available", version: "0.3.0", serverLacks: false, localRun: false });
    fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
    expect(store.dismissUpdate).toHaveBeenCalledOnce();
    expect(store.installUpdate).not.toHaveBeenCalled();
  });

  it.each(["down", "refused"] as const)("gives way while the connection is %s", (connection) => {
    act(() => publishConnection(connection));
    const { container } = shows({ kind: "available", version: "0.3.0", serverLacks: false, localRun: false });
    expect(container.firstChild).toBeNull();
  });

  it("gives way while the server is older than the app", () => {
    act(() => reportOutdated());
    const { container } = shows({ kind: "available", version: "0.3.0", serverLacks: false, localRun: false });
    expect(container.firstChild).toBeNull();
  });
});

describe("UpdateBanner.css", () => {
  it("colours the banner with the accent pair, with two classes so bundle order cannot undo it", () => {
    const rule = /\.conn-banner\.update-banner\s*\{([^}]*)\}/.exec(css);
    expect(rule).not.toBeNull();
    expect(rule![1]).toMatch(/background:\s*var\(--accent-soft\)/);
    expect(rule![1]).toMatch(/(^|[^-])color:\s*var\(--accent-text\)/);
  });
});
