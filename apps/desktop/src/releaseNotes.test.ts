/**
 * Where the notes of the installed version come from after an update: the
 * page saves them once the download succeeded and reads them back only for
 * the version that is running. `localStorage` is jsdom's own.
 */
import { beforeEach, describe, expect, it } from "vitest";
import { announceOnce, asNotes, installedNotes, releaseUrl, saveNotes } from "./releaseNotes";

const NOTES = "Faster boards.\n\n- Cards run edge to edge\n- A quieter inbox";

beforeEach(() => localStorage.clear());

describe("releaseUrl", () => {
  it("is the release's page on GitHub, tagged with a v", () => {
    expect(releaseUrl("0.1.5")).toBe("https://github.com/theskilllab/hulahoop/releases/tag/v0.1.5");
  });
});

describe("asNotes", () => {
  it("keeps a string, trimmed", () => {
    expect(asNotes(`  ${NOTES}\n`)).toBe(NOTES);
  });

  it.each([["blank", "  \n "], ["empty", ""], ["null", null], ["undefined", undefined], ["a number", 3], ["an object", { notes: NOTES }]])(
    "reads %s as no notes",
    (_name, value) => {
      expect(asNotes(value)).toBeNull();
    },
  );
});

describe("saveNotes and installedNotes", () => {
  it("reads back the notes saved for the running version", () => {
    saveNotes("0.1.5", NOTES);
    expect(installedNotes("0.1.5")).toBe(NOTES);
  });

  it("reads nothing for another version, as a download that never installed", () => {
    saveNotes("0.1.6", NOTES);
    expect(installedNotes("0.1.5")).toBeNull();
  });

  it("keeps only the newest download's notes", () => {
    saveNotes("0.1.5", "Old.");
    saveNotes("0.1.6", NOTES);
    expect(installedNotes("0.1.5")).toBeNull();
    expect(installedNotes("0.1.6")).toBe(NOTES);
  });

  it("removes the entry when the offer had no notes", () => {
    saveNotes("0.1.5", NOTES);
    saveNotes("0.1.6", null);
    expect(localStorage.getItem("hulahoop.releaseNotes")).toBeNull();
    expect(installedNotes("0.1.5")).toBeNull();
    expect(installedNotes("0.1.6")).toBeNull();
  });

  it("saves under hulahoop.releaseNotes as version and notes", () => {
    saveNotes("0.1.5", NOTES);
    expect(JSON.parse(localStorage.getItem("hulahoop.releaseNotes") ?? "null")).toEqual({ version: "0.1.5", notes: NOTES });
  });

  it.each([["broken JSON", "{not json"], ["a string", '"0.1.5"'], ["notes that are not text", '{"version":"0.1.5","notes":7}']])(
    "reads %s as nothing, without throwing",
    (_name, raw) => {
      localStorage.setItem("hulahoop.releaseNotes", raw);
      expect(installedNotes("0.1.5")).toBeNull();
    },
  );

  it("never throws when storage refuses the write", () => {
    const setItem = Storage.prototype.setItem;
    Storage.prototype.setItem = () => {
      throw new Error("quota");
    };
    try {
      expect(() => saveNotes("0.1.5", NOTES)).not.toThrow();
    } finally {
      Storage.prototype.setItem = setItem;
    }
  });
});

describe("announceOnce", () => {
  it("is true the first time for the installed version's notes, then false", () => {
    saveNotes("0.1.5", NOTES);
    expect(announceOnce("0.1.5")).toBe(true);
    expect(announceOnce("0.1.5")).toBe(false);
    expect(localStorage.getItem("hulahoop.releaseNotes.announced")).toBe("0.1.5");
  });

  it("is false with nothing saved", () => {
    expect(announceOnce("0.1.5")).toBe(false);
  });

  it("is false when the saved notes are for another version", () => {
    saveNotes("0.1.6", NOTES);
    expect(announceOnce("0.1.5")).toBe(false);
  });

  it("is true again for the next version", () => {
    saveNotes("0.1.5", NOTES);
    announceOnce("0.1.5");
    saveNotes("0.1.6", NOTES);
    expect(announceOnce("0.1.6")).toBe(true);
  });
});
