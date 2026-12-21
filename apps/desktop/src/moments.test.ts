import { afterEach, describe, expect, it, vi } from "vitest";
import { localTimes } from "./moments";

/** `2026-12-15T02:32:00Z`: 09:32 in Jakarta, 21:32 the evening before in New York. */
const TOKEN = "{at:2026-12-15T02:32:00Z}";
/** A moment on the same local day as `TOKEN` in both zones. */
const NOW = Date.parse("2026-12-15T02:30:00Z");

/** The four sentences exactly as the server writes them. */
const SENTENCES = [
  `Ran again by itself: the provider asked to slow down; it starts at ${TOKEN} (Hulahoop's own reading). Cancel the run to stop it.`,
  `Ran again by itself: a passing fault outside the task; it starts at ${TOKEN} (Jev, 95%). Cancel the run to stop it.`,
  `Tries again at ${TOKEN}`,
  `GitHub's rate limit was reached; syncing again after ${TOKEN}`,
];

function inZone(zone: string) {
  vi.stubEnv("TZ", zone);
}

afterEach(() => {
  vi.unstubAllEnvs();
});

function wordedOnly(text: string) {
  expect(text).not.toContain("UTC");
  expect(text).not.toContain("{at:");
  expect(text).not.toContain("02:32");
}

describe("localTimes words a moment in the device's clock", () => {
  it.each(SENTENCES)("in Jakarta: %s", (sentence) => {
    inZone("Asia/Jakarta");
    const said = localTimes(sentence, NOW);
    expect(said).toContain("09:32");
    expect(said).not.toContain(" on ");
    wordedOnly(said);
  });

  it.each(SENTENCES)("in New York: %s", (sentence) => {
    inZone("America/New_York");
    const said = localTimes(sentence, NOW);
    expect(said).toMatch(/(09|9):32\s?PM|21:32/);
    expect(said).not.toContain(" on ");
    wordedOnly(said);
  });

  it("keeps the rest of the sentence as the server wrote it", () => {
    inZone("Asia/Jakarta");
    const said = localTimes(`Tries again at ${TOKEN}`, NOW);
    expect(said).toMatch(/^Tries again at 09:32/);
    expect(said).toBe(`Tries again at ${new Date("2026-12-15T02:32:00Z").toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" })}`);
  });

  it("words every token in a text", () => {
    inZone("Asia/Jakarta");
    const said = localTimes(`from ${TOKEN} to {at:2026-12-15T03:45:00Z}`, NOW);
    expect(said).toContain("09:32");
    expect(said).toContain("10:45");
    expect(said).not.toContain("{at:");
  });
});

describe("localTimes on a stored text after a zone change", () => {
  it("words the same stored string in each zone it is read in", () => {
    const stored = `Ran again by itself: the provider asked to slow down; it starts at ${TOKEN} (Jev, 95%). Cancel the run to stop it.`;

    inZone("Asia/Jakarta");
    const inJakarta = localTimes(stored, NOW);
    inZone("America/New_York");
    const inNewYork = localTimes(stored, NOW);

    expect(inJakarta).toContain("09:32");
    expect(inJakarta).not.toMatch(/21:32|9:32\s?PM/);
    expect(inNewYork).toMatch(/(09|9):32\s?PM|21:32/);
    expect(inNewYork).not.toMatch(/09:32(?!\s?PM)/);
    expect(stored).toContain(TOKEN);
  });
});

describe("localTimes on another day", () => {
  const evening = "Tries again at {at:2026-12-15T18:30:00Z}";
  const noon = Date.parse("2026-12-15T12:00:00Z");

  it("names the day when the moment falls on another local day", () => {
    inZone("Asia/Jakarta");
    const said = localTimes(evening, noon);
    expect(said).toMatch(/01:30(\s?AM)? on /);
    expect(said).toContain("16");
    expect(said).not.toContain("2026");
  });

  it("gives the time alone when the moment is on the same local day", () => {
    inZone("America/New_York");
    const said = localTimes(evening, noon);
    expect(said).toMatch(/13:30|0?1:30\s?PM/);
    expect(said).not.toContain(" on ");
  });

  it("names the year when the moment is in another year", () => {
    inZone("Asia/Jakarta");
    const said = localTimes("Tries again at {at:2027-01-02T12:00:00Z}", noon);
    expect(said).toContain(" on ");
    expect(said).toContain("2027");
  });
});

describe("localTimes leaves alone what is not a moment", () => {
  it.each(["Tries again at {at:nonsense}", "Tries again at {at:2026-13-45T99:99:99Z}"])("%s", (text) => {
    inZone("Asia/Jakarta");
    expect(localTimes(text, NOW)).toBe(text);
  });

  it("returns text with no token as it was", () => {
    const text = "Needs 3.1 GB more memory to start; {at} 14:32 UTC";
    expect(localTimes(text, NOW)).toBe(text);
  });
});
