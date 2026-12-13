/**
 * Unread reports in Lumi's pill: only a routine's report counts, only when it
 * is newer than what this device last saw in this workspace, and a first run
 * marks everything already there as seen.
 */
import { beforeEach, describe, expect, it } from "vitest";
import type { LumiMessage } from "./api";
import { NOTHING_SEEN, newestAt, readSeen, seenAfter, unreadReports, writeSeen } from "./lumiUnread";

function message(id: string, createdAt: string, over: Partial<LumiMessage> = {}): LumiMessage {
  return {
    id,
    role: "lumi",
    body: "",
    context: null,
    createdAt,
    askedBy: null,
    reading: null,
    sources: [],
    artifactSources: [],
    actions: [],
    chips: [],
    skipped: [],
    routineId: null,
    title: null,
    createdRoutines: [],
    ...over,
  };
}

const report = (id: string, createdAt: string) =>
  message(id, createdAt, { routineId: "r1", title: `Garden recap ${id}` });

beforeEach(() => {
  localStorage.clear();
});

describe("unreadReports", () => {
  it("counts only reports newer than the stored value", () => {
    const messages = [
      report("old", "2026-12-10T08:00:00Z"),
      report("seen", "2026-12-11T08:00:00Z"),
      report("new1", "2026-12-12T08:00:00Z"),
      report("new2", "2026-12-12T09:00:00Z"),
    ];
    expect(unreadReports(messages, "2026-12-11T08:00:00Z").map((m) => m.id)).toEqual(["new1", "new2"]);
  });

  it("does not count a reply or a question newer than the stored value", () => {
    const messages = [
      message("q", "2026-12-12T08:00:00Z", { role: "user" }),
      message("a", "2026-12-12T08:00:05Z"),
      report("r", "2026-12-12T09:00:00Z"),
    ];
    expect(unreadReports(messages, "2026-12-11T00:00:00Z").map((m) => m.id)).toEqual(["r"]);
  });

  it("compares times, not strings: a fraction of a second later is newer", () => {
    // As strings "…00.5Z" sorts before "…00Z"; as times it is half a second later.
    const messages = [report("later", "2026-12-12T10:00:00.5Z")];
    expect(unreadReports(messages, "2026-12-12T10:00:00Z").map((m) => m.id)).toEqual(["later"]);
    expect(unreadReports(messages, "2026-12-12T10:00:00.5Z")).toEqual([]);
  });
});

describe("newestAt", () => {
  it("is the newest createdAt by time, whatever the order and the fraction digits", () => {
    const messages = [
      message("a", "2026-12-12T10:00:00.123456Z"),
      message("b", "2026-12-12T10:00:01Z"),
      message("c", "2026-12-12T09:59:59.999Z"),
    ];
    expect(newestAt(messages)).toBe("2026-12-12T10:00:01Z");
  });

  it("is null for no messages", () => {
    expect(newestAt([])).toBeNull();
  });
});

describe("seenAfter", () => {
  const messages = [message("a", "2026-12-12T08:00:00Z"), report("r", "2026-12-12T09:00:00Z")];

  it("with nothing stored and the panel closed, stores the newest createdAt: nothing is unread", () => {
    const seen = seenAfter(null, messages, false);
    expect(seen).toBe("2026-12-12T09:00:00Z");
    expect(unreadReports(messages, seen)).toEqual([]);
  });

  it("with nothing stored and no messages, stores NOTHING_SEEN, so the first report later is unread", () => {
    const seen = seenAfter(null, [], false);
    expect(seen).toBe(NOTHING_SEEN);
    expect(NOTHING_SEEN).toBe("1970-01-01T00:00:00Z");
    const later = [report("first", "2026-12-13T07:00:00Z")];
    expect(seenAfter(seen, later, false)).toBe(seen);
    expect(unreadReports(later, seen).map((m) => m.id)).toEqual(["first"]);
  });

  it("with a stored value and the panel closed, keeps it", () => {
    expect(seenAfter("2026-12-12T08:30:00Z", messages, false)).toBe("2026-12-12T08:30:00Z");
  });

  it("with the panel open, advances to the newest message", () => {
    expect(seenAfter("2026-12-12T08:30:00Z", messages, true)).toBe("2026-12-12T09:00:00Z");
    expect(seenAfter(null, messages, true)).toBe("2026-12-12T09:00:00Z");
    expect(seenAfter(null, [], true)).toBe(NOTHING_SEEN);
  });

  it("with the panel open, never moves the stored value back", () => {
    expect(seenAfter("2026-12-13T00:00:00Z", messages, true)).toBe("2026-12-13T00:00:00Z");
  });
});

describe("the stored value", () => {
  it("is nothing until written", () => {
    expect(readSeen("w1")).toBeNull();
  });

  it("lives under hulahoop.lumi.seen.<workspaceId>", () => {
    writeSeen("w1", "2026-12-12T09:00:00Z");
    expect(localStorage.getItem("hulahoop.lumi.seen.w1")).toBe("2026-12-12T09:00:00Z");
    expect(readSeen("w1")).toBe("2026-12-12T09:00:00Z");
  });

  it("is kept per workspace", () => {
    writeSeen("w1", "2026-12-12T09:00:00Z");
    writeSeen("w2", "2026-12-01T00:00:00Z");
    expect(readSeen("w1")).toBe("2026-12-12T09:00:00Z");
    expect(readSeen("w2")).toBe("2026-12-01T00:00:00Z");
    expect(readSeen("w3")).toBeNull();
  });
});
