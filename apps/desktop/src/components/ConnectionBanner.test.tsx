import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { offerRetry, publishConnection } from "../connection";
import { clearOutdated, reportOutdated } from "../serverAge";
import { ConnectionBanner } from "./ConnectionBanner";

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

    it("goes away when the flag is lowered", () => {
      const { container } = render(<ConnectionBanner onSignIn={() => {}} />);
      act(() => reportOutdated());
      expect(container.firstChild).not.toBeNull();
      act(() => clearOutdated());
      expect(container.firstChild).toBeNull();
    });
  });
});
