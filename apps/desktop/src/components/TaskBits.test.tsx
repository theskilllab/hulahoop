import { render } from "@testing-library/react";
import { describe, expect, it } from "vitest";
import { ISSUE_SUMMARY_FIELDS } from "../api";
import { isWaiting, ordinal, RunDot, shownStatus, turnLine, TurnLine, waitDetail, waitingFor } from "./TaskBits";

describe("ordinal", () => {
  it.each([
    [1, "1st"],
    [2, "2nd"],
    [3, "3rd"],
    [4, "4th"],
    [11, "11th"],
    [12, "12th"],
    [13, "13th"],
    [21, "21st"],
    [22, "22nd"],
    [23, "23rd"],
    [111, "111th"],
  ])("%i is %s", (n, word) => {
    expect(ordinal(n)).toBe(word);
  });
});

// Done when 1-3: the line says which turn it is, and the limit only when near.
describe("turnLine", () => {
  it.each([
    [1, 6, "1st turn"],
    [2, 6, "2nd turn"],
    [4, 6, "4th turn"],
    [5, 6, "5th turn of 6"],
    [6, 6, "6th turn of 6"],
    [2, 3, "2nd turn of 3"],
    [1, 3, "1st turn"],
  ])("turn %i of a limit of %i reads %s", (n, limit, text) => {
    expect(turnLine(n, limit)).toBe(text);
  });

  it("leaves the limit out when it is not known", () => {
    expect(turnLine(1, undefined)).toBe("1st turn");
    expect(turnLine(5, null)).toBe("5th turn");
  });
});

describe("TurnLine", () => {
  it("renders nothing without a turn number", () => {
    const { container } = render(
      <TurnLine issue={{ turnNumber: null, turnLimit: 6 }} />,
    );
    expect(container.textContent).toBe("");
  });

  it("renders the turn, and names no agent", () => {
    const { container } = render(
      <TurnLine issue={{ turnNumber: 5, turnLimit: 6 }} />,
    );
    expect(container.textContent).toBe("5th turn of 6");
    expect(container.querySelector(".turn-line")).not.toBeNull();
  });
});

// Done when 1: a running run that waits for build room is drawn as waiting.
describe("a running run waiting for build room", () => {
  const reason = "Needs 3.1 GB more memory to build";
  const detail = "Needs about 4.5 GB. 1.4 GB is left after the 2.5 GB reserve and running builds.";
  const waiting = { status: "running", waitingForRoom: true, waitReason: reason, waitDetail: detail, waitUntil: null };

  it("is waiting, as a queued run is", () => {
    expect(isWaiting(waiting)).toBe(true);
    expect(isWaiting({ status: "queued" })).toBe(true);
    expect(isWaiting({ status: "running" })).toBe(false);
    expect(isWaiting({ status: "running", waitingForRoom: false })).toBe(false);
    expect(isWaiting(null)).toBe(false);
  });

  it("gives its reason from waitingFor and its figures from waitDetail", () => {
    expect(waitingFor(waiting, true)).toBe(reason);
    expect(waitDetail(waiting, true)).toBe(detail);
  });

  it("gives neither while no runner reports", () => {
    expect(waitingFor(waiting, false)).toBeNull();
    expect(waitDetail(waiting, false)).toBeNull();
  });

  it("draws the amber dot with the reason as its tooltip", () => {
    const { container } = render(<RunDot run={waiting} runnerOnline />);
    const dot = container.querySelector(".queued-dot");
    expect(dot).not.toBeNull();
    expect(container.querySelector(".running-dot")).toBeNull();
    expect(dot!.getAttribute("title")).toBe(reason);
    expect(dot!.getAttribute("aria-label")).toBe("Agent waiting for build room");
  });

  it("says it waits for build room on the dot when no runner reports", () => {
    const { container } = render(<RunDot run={waiting} runnerOnline={false} />);
    expect(container.querySelector(".queued-dot")?.getAttribute("title")).toBe("Waiting for build room");
  });

  it("is shown as waiting, not as working", () => {
    expect(shownStatus(waiting)).toBe("waiting");
  });

  it("is asked for in the list selection that feeds the dot", () => {
    const currentRun = /currentRun \{([^}]*)\}/.exec(ISSUE_SUMMARY_FIELDS)?.[1] ?? "";
    expect(currentRun.split(/\s+/)).toContain("waitingForRoom");
  });
});

describe("a running run not waiting for room is unchanged", () => {
  const running = { status: "running", waitReason: "Needs 3.1 GB more memory to build", waitDetail: "figures" };

  it("gives no reason, even with a stale one stored", () => {
    expect(waitingFor(running, true)).toBeNull();
    expect(waitDetail(running, true)).toBeNull();
    expect(waitingFor({ ...running, waitingForRoom: false }, true)).toBeNull();
  });

  it("draws the blue working dot", () => {
    const { container } = render(<RunDot run={running} runnerOnline />);
    expect(container.querySelector(".running-dot")).not.toBeNull();
    expect(container.querySelector(".queued-dot")).toBeNull();
    expect(container.querySelector(".running-dot")!.getAttribute("aria-label")).toBe("Agent working");
  });

  it("is shown as running", () => {
    expect(shownStatus(running)).toBe("running");
    expect(shownStatus({ status: "queued" })).toBe("queued");
  });
});

describe("a queued run is unchanged", () => {
  it("draws the amber dot with its reason, or Queued", () => {
    const withReason = render(<RunDot run={{ status: "queued", waitReason: "All 8 run slots are in use" }} runnerOnline />);
    const dot = withReason.container.querySelector(".queued-dot");
    expect(dot?.getAttribute("title")).toBe("All 8 run slots are in use");
    expect(dot?.getAttribute("aria-label")).toBe("Agent queued");
    withReason.unmount();
    const bare = render(<RunDot run={{ status: "queued" }} runnerOnline={false} />);
    expect(bare.container.querySelector(".queued-dot")?.getAttribute("title")).toBe("Queued");
  });
});
