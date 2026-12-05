// @vitest-environment node
/**
 * The release's `latest.json`: its shape as Tauri's updater reads it, the
 * `needs` it carries for the app's server check, its refusal of a pre-release,
 * and the key check that stops a release whose archive was signed with a key
 * other than the one built into the app.
 */
import { describe, expect, it } from "vitest";
import { keyId, manifest, sameKey } from "../scripts/update-manifest.mjs";

const b64 = (bytes: Uint8Array | string) => Buffer.from(bytes).toString("base64");

function bytes(length: number, fill: number): Uint8Array {
  return new Uint8Array(length).fill(fill);
}

function joined(...parts: Uint8Array[]): Uint8Array {
  return Uint8Array.from(parts.flatMap((part) => [...part]));
}

/** A public key as Tauri stores it: base64 of the two-line minisign text. */
function publicKey(id: Uint8Array): string {
  const line = b64(joined(new TextEncoder().encode("Ed"), id, bytes(32, 7)));
  return b64(`untrusted comment: minisign public key: ${Buffer.from(id).toString("hex").toUpperCase()}\n${line}\n`);
}

/** A `.sig` file's content as `tauri signer sign` writes it. */
function signature(id: Uint8Array): string {
  const line = b64(joined(new TextEncoder().encode("ED"), id, bytes(64, 9)));
  return b64(
    `untrusted comment: signature from tauri secret key\n${line}\n` +
      `trusted comment: timestamp:1764950400\tfile:Hulahoop_0.3.0_aarch64.app.tar.gz\n${b64(bytes(64, 3))}\n`,
  );
}

const ONE = Uint8Array.from([1, 2, 3, 4, 5, 6, 7, 8]);
const OTHER = Uint8Array.from([8, 7, 6, 5, 4, 3, 2, 1]);

const NEEDS = { query: { issues: { fields: { id: {} } } }, mutation: {}, subscription: {} };
const URL_ = "https://github.com/theskilllab/hulahoop/releases/download/v0.3.0/Hulahoop_0.3.0_aarch64.app.tar.gz";
const DATE = new Date("2026-12-05T10:00:00Z");

describe("manifest", () => {
  it("has the static shape the updater reads, plus the version's needs", () => {
    const sig = signature(ONE);
    const made = manifest({ version: "0.3.0", url: URL_, signature: sig, needs: NEEDS, date: DATE });
    expect(Object.keys(made).sort()).toEqual(["needs", "platforms", "pub_date", "version"]);
    expect(made.version).toBe("0.3.0");
    expect(made.platforms).toEqual({ "darwin-aarch64": { signature: sig, url: URL_ } });
    expect(made.needs).toEqual(NEEDS);
    expect(made.pub_date).toMatch(/^\d{4}-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?(Z|[+-]\d\d:\d\d)$/);
    expect(new Date(made.pub_date).getTime()).toBe(DATE.getTime());
  });

  it("survives a round trip through JSON", () => {
    const made = manifest({ version: "0.3.0", url: URL_, signature: signature(ONE), needs: NEEDS, date: DATE });
    expect(JSON.parse(JSON.stringify(made))).toEqual(made);
  });

  it.each(["0.3.0-rc1", "0.3.0-beta.2", "1.0.0-alpha"])("refuses the pre-release %s", (version) => {
    expect(() => manifest({ version, url: URL_, signature: signature(ONE), needs: NEEDS, date: DATE })).toThrow();
  });

  it("refuses a version written with a v", () => {
    expect(() => manifest({ version: "v0.3.0", url: URL_, signature: signature(ONE), needs: NEEDS, date: DATE })).toThrow();
  });
});

describe("keyId", () => {
  it("reads the same id from a public key and a signature made with its secret half", () => {
    expect(keyId(publicKey(ONE))).toEqual(keyId(signature(ONE)));
  });

  it("tells two keys apart", () => {
    expect(keyId(publicKey(ONE))).not.toEqual(keyId(publicKey(OTHER)));
  });
});

describe("sameKey", () => {
  it("is true for a signature made with the public key's pair", () => {
    expect(sameKey(publicKey(ONE), signature(ONE))).toBe(true);
  });

  it("is false for a signature made with another key", () => {
    expect(sameKey(publicKey(ONE), signature(OTHER))).toBe(false);
  });
});
