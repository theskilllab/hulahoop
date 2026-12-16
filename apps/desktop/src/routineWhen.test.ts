/**
 * When a routine runs next, and when a firing ran, in words, in the
 * workspace's time zone and never the test machine's.
 */
import { afterEach, describe, expect, it, vi } from "vitest";
import { firingText, nextRunText, whenText } from "./routineWhen";

// Saturday 12 December 2026, 10:00 UTC (17:00 in Jakarta).
const NOW = new Date("2026-12-12T10:00:00Z");

const routine = (over: { active?: boolean; nextRunAt?: string | null; timeZone?: string }) => ({
  active: true,
  nextRunAt: "2026-12-12T18:00:00Z" as string | null,
  timeZone: "UTC",
  ...over,
});

describe("whenText", () => {
  it("says Today for a time later the same day", () => {
    expect(whenText("2026-12-12T18:00:00Z", "UTC", NOW)).toBe("Today, 18:00");
  });

  it("says Tomorrow for the next day", () => {
    expect(whenText("2026-12-13T18:00:00Z", "UTC", NOW)).toBe("Tomorrow, 18:00");
  });

  it("says Yesterday for the day before", () => {
    expect(whenText("2026-12-11T18:00:00Z", "UTC", NOW)).toBe("Yesterday, 18:00");
  });

  it("names the weekday and date for a later day", () => {
    expect(whenText("2026-12-14T09:00:00Z", "UTC", NOW)).toBe("Mon 14 Dec, 09:00");
  });

  it("adds the year for another year", () => {
    expect(whenText("2025-12-14T09:00:00Z", "UTC", NOW)).toBe("Sun 14 Dec 2025, 09:00");
  });

  it("compares calendar days in the zone: 23:30 UTC is already tomorrow in Jakarta", () => {
    expect(whenText("2026-12-12T23:30:00Z", "UTC", NOW)).toBe("Today, 23:30");
    expect(whenText("2026-12-12T23:30:00Z", "Asia/Jakarta", NOW)).toBe("Tomorrow, 06:30");
  });

  it("reads today in the zone too, when it is already the next day there", () => {
    // 20:00 UTC is 03:00 on the 13th in Jakarta; 16:00 UTC on the 12th was 23:00 the day before.
    const lateNow = new Date("2026-12-12T20:00:00Z");
    expect(whenText("2026-12-12T16:00:00Z", "Asia/Jakarta", lateNow)).toBe("Yesterday, 23:00");
    expect(whenText("2026-12-12T16:00:00Z", "UTC", lateNow)).toBe("Today, 16:00");
  });

  it("draws the time on a 24-hour clock in a zone west of UTC", () => {
    expect(whenText("2026-12-12T23:00:00Z", "America/New_York", NOW)).toBe("Today, 18:00");
  });

  it("falls back to UTC for a zone the browser does not know", () => {
    expect(whenText("2026-12-12T18:00:00Z", "Mars/Olympus_Mons", NOW)).toBe("Today, 18:00");
  });
});

describe("nextRunText", () => {
  it("is Stopped for a stopped routine, whatever its next run", () => {
    expect(nextRunText(routine({ active: false }), NOW)).toBe("Stopped");
  });

  it("is Not scheduled for an active routine with no next run", () => {
    expect(nextRunText(routine({ nextRunAt: null }), NOW)).toBe("Not scheduled");
  });

  it("reads the next run in the routine's own zone", () => {
    expect(nextRunText(routine({}), NOW)).toBe("Today, 18:00");
    expect(nextRunText(routine({ nextRunAt: "2026-12-13T02:00:00Z", timeZone: "Asia/Jakarta" }), NOW)).toBe(
      "Tomorrow, 09:00",
    );
    expect(nextRunText(routine({ nextRunAt: "2026-12-14T09:00:00Z" }), NOW)).toBe("Mon 14 Dec, 09:00");
  });
});

describe("firingText", () => {
  it("is the firing's start, in the zone given", () => {
    expect(firingText({ startedAt: "2026-12-12T08:15:00Z" }, "UTC", NOW)).toBe("Today, 08:15");
    expect(firingText({ startedAt: "2026-12-11T18:00:00Z" }, "Asia/Jakarta", NOW)).toBe("Today, 01:00");
  });
});

// The formatters are cached for the life of the module, so each test here uses
// zones no other test in the file asks for, and counts constructions from cold.
describe("the formatters", () => {
  afterEach(() => {
    vi.restoreAllMocks();
  });

  // Counts `new Intl.DateTimeFormat(...)` and hands back the real formatter.
  const original = Intl.DateTimeFormat;
  const constructions = () =>
    vi.spyOn(Intl, "DateTimeFormat").mockImplementation(function (...args: ConstructorParameters<typeof original>) {
      return Reflect.construct(original, args);
    } as typeof original);

  it("builds a known zone's two formatters once, however many times are shown", () => {
    const built = constructions();
    expect(whenText("2026-12-12T18:00:00Z", "Europe/Berlin", NOW)).toBe("Today, 19:00");
    expect(built).toHaveBeenCalledTimes(2);
    built.mockClear();
    for (let hour = 0; hour < 20; hour++) {
      whenText(new Date(Date.UTC(2026, 11, 1 + hour, hour)).toISOString(), "Europe/Berlin", NOW);
    }
    expect(built).toHaveBeenCalledTimes(0);
  });

  it("shares one entry between the zone asked for and the zone it resolves to", () => {
    const built = constructions();
    expect(whenText("2026-12-12T18:00:00Z", "europe/paris", NOW)).toBe("Today, 19:00");
    built.mockClear();
    expect(whenText("2026-12-12T18:00:00Z", "Europe/Paris", NOW)).toBe("Today, 19:00");
    expect(built).toHaveBeenCalledTimes(0);
  });

  it("tries an unknown zone once, then serves it from the UTC entry", () => {
    const built = constructions();
    expect(whenText("2026-12-12T18:00:00Z", "Mars/Phobos", NOW)).toBe("Today, 18:00");
    built.mockClear();
    for (let i = 0; i < 5; i++) {
      expect(whenText("2026-12-12T18:00:00Z", "Mars/Phobos", NOW)).toBe("Today, 18:00");
    }
    expect(built).toHaveBeenCalledTimes(0);
  });

  it("builds nothing for an unknown zone once UTC is cached, beyond its one failed attempt", () => {
    whenText("2026-12-12T18:00:00Z", "UTC", NOW);
    const built = constructions();
    expect(whenText("2026-12-12T18:00:00Z", "Mars/Deimos", NOW)).toBe("Today, 18:00");
    expect(built).toHaveBeenCalledTimes(1);
    expect(built.mock.results[0].type).toBe("throw");
  });

  it("reads a cached zone without asking any formatter for its options", () => {
    whenText("2026-12-12T18:00:00Z", "Europe/Lisbon", NOW);
    const built = constructions();
    const resolved = vi.spyOn(original.prototype, "resolvedOptions");
    expect(whenText("2026-12-14T09:00:00Z", "Europe/Lisbon", NOW)).toBe("Mon 14 Dec, 09:00");
    expect(built).toHaveBeenCalledTimes(0);
    expect(resolved).toHaveBeenCalledTimes(0);
  });
});
