/**
 * Starts the app for the measuring check: an iPhone's safe areas, and a server
 * that is the fixtures. Loaded by `measure-frame.html` only.
 */
import { publishConnection } from "../connection";
import { clearOutdated, reportOutdated } from "../serverAge";
import { answer, MEASURE_SAFE_AREA } from "./fixtures";
import { read } from "./inPage";
import { FakeSocket } from "./socket";

// WebKitGTK's `env(safe-area-inset-*)` is 0. `html:root` outranks styles.css's
// `:root`, and still loses to a phone rule that sets these on purpose (the
// keyboard's `--safe-bottom: 0px`).
const style = document.createElement("style");
style.textContent = `html:root { --safe-top: ${MEASURE_SAFE_AREA.top}px; --safe-bottom: ${MEASURE_SAFE_AREA.bottom}px; }`;
document.head.append(style);

/** States the check raises through the app's own stores, as the server's answers would. */
const stage = { connection: publishConnection, outdated: reportOutdated, clear: clearOutdated };

/** What the check reads back: the fields asked, those no fixture answers, the readings, and the states it can raise. */
const record = { asked: [] as string[], missing: [] as string[], read, stage };
(window as unknown as { __measure: typeof record }).__measure = record;

window.fetch = async (input: RequestInfo | URL, init?: RequestInit) => {
  const url = typeof input === "string" ? input : input instanceof URL ? input.href : input.url;
  if (!url.endsWith("/graphql")) {
    record.missing.push(`GET ${new URL(url, location.href).pathname}`);
    return new Response("not in the fixtures", { status: 404 });
  }
  const { query, variables } = JSON.parse(String(init?.body ?? "{}")) as {
    query: string;
    variables?: Record<string, unknown>;
  };
  const result = answer(query, variables ?? {});
  record.asked.push(...result.fields);
  if (result.missing.length) {
    record.missing.push(...result.missing);
    return Response.json({ errors: result.missing.map((name) => ({ message: `no fixture for ${name}` })) });
  }
  return Response.json({ data: result.data });
};
window.WebSocket = FakeSocket as unknown as typeof WebSocket;

void import("../main");
