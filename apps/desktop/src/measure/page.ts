/**
 * The measuring check's setup: a Vite dev server for the app, a browser on it,
 * and the app at a device's size inside it (an iPhone unless told otherwise).
 */
import { expect } from "vitest";
import { createServer, type ViteDevServer } from "vite";
import { freePort, startBrowser, type Browser, type Session } from "./driver";
import type { Box } from "./inPage";

/** The app laid out in a browser, and how to stop both. */
export interface MeasuredApp {
  page: Session;
  close: () => Promise<void>;
}

async function startVite(): Promise<{ server: ViteDevServer; url: string }> {
  const port = await freePort();
  const server = await createServer({
    configFile: new URL("../../vite.config.ts", import.meta.url).pathname,
    root: new URL("../..", import.meta.url).pathname,
    server: { port, strictPort: true, host: "127.0.0.1", hmr: false },
    logLevel: "error",
  });
  await server.listen();
  return { server, url: `http://127.0.0.1:${port}` };
}

/** The app's shell in the frame: a plain browser, or the iPhone and iPad app's. */
export type MeasureShell = "none" | "mobile";

/** Starts Vite and the browser and opens the app `width` by `height` under `shell`; the first screen is up when it resolves. */
export async function openApp(width = W, height = H, shell: MeasureShell = "none"): Promise<MeasuredApp> {
  const vite = await startVite();
  let browser: Browser | undefined;
  try {
    browser = await startBrowser();
    const page = browser.session;
    const shellParam = shell === "mobile" ? "&shell=mobile" : "";
    await page.navigate(`${vite.url}/measure.html?w=${width}&h=${height}${shellParam}`);
    await page.enterFrame();
    await waitFor(
      page,
      "return !!document.querySelector('.tab-bar, .tablet-rail') || (window.__measure?.missing.length ?? 0) > 0",
    );
    const started = browser;
    return {
      page,
      close: async () => {
        await started.stop();
        await vite.server.close();
      },
    };
  } catch (error) {
    await browser?.stop();
    await vite.server.close();
    throw error;
  }
}

/** Polls `condition` (a function body returning a boolean) until it holds. */
export async function waitFor(page: Session, condition: string, timeoutMs = 20_000): Promise<void> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (await page.run<boolean>(condition)) return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`timed out waiting for: ${condition}`);
}

/** The iPhone the check lays the app out on. */
export const W = 390;
export const H = 844;
export const SAFE_TOP = 47;
export const SAFE_BOTTOM = 34;

/** One of the readings in inPage.ts, run in the app's frame; the name and every value go in as arguments. */
export function read<T>(page: Session, name: string, ...args: unknown[]): Promise<T> {
  return page.run<T>("return window.__measure.read[arguments[0]].apply(null, Array.prototype.slice.call(arguments, 1))", name, ...args);
}

/** Puts the app in a state through one of its own stores (`__measure.stage` in boot.ts). */
export async function stage(page: Session, name: string, ...args: unknown[]): Promise<void> {
  await page.run("window.__measure.stage[arguments[0]].apply(null, Array.prototype.slice.call(arguments, 1))", name, ...args);
}

/** Polls a reading until it answers true. */
async function waitForReading(page: Session, name: string, ...args: unknown[]): Promise<void> {
  const deadline = Date.now() + 20_000;
  while (Date.now() < deadline) {
    if (await read<boolean>(page, name, ...args)) return;
    await new Promise((resolve) => setTimeout(resolve, 100));
  }
  throw new Error(`timed out waiting for the reading ${name}`);
}

/** The GraphQL fields the app asked that no fixture answers; the check fails on any. */
export function missingFixtures(page: Session): Promise<string[]> {
  return page.run<string[]>("return window.__measure.missing");
}

const settle = () => new Promise((resolve) => setTimeout(resolve, 700));

/** Picks a tab by the start of its label and waits for its title to be drawn. */
export async function showTab(page: Session, label: string, title: string): Promise<void> {
  const clicked = await read<boolean>(page, "click", ".tab-bar-tab", label);
  if (!clicked) throw new Error(`no tab labelled "${label}"`);
  await waitForReading(page, "titled", title);
  await settle();
}

/** Picks an iPad sidebar row by the start of its label and waits for it to be the current one. */
export async function showRail(page: Session, label: string): Promise<void> {
  await press(page, ".tablet-rail-row", label);
  await waitForReading(page, "box", '.tablet-rail-row[aria-current="page"]', label);
  await settle();
}

/** Clicks the first visible `selector` whose text or label starts with `text`, then lets the screen settle. */
export async function press(page: Session, selector: string, text = ""): Promise<void> {
  if (!(await read<boolean>(page, "click", selector, text))) throw new Error(`nothing to press: ${selector} "${text}"`);
  await settle();
}

/** Opens Lumi from the tab bar's Lumi button. */
export async function openLumi(page: Session): Promise<void> {
  await press(page, ".as-pill");
  await waitFor(page, "return !!document.querySelector('.as-panel .as-in textarea')");
}

/** Boxes land on half pixels in WebKitGTK; a pixel either way is the same place on the device. */
export function expectNear(actual: number | undefined, expected: number, what: string): void {
  expect(actual, `${what} was not found`).not.toBeUndefined();
  expect(Math.abs(actual! - expected), `${what}: ${actual}, wanted ${expected}`).toBeLessThanOrEqual(1);
}

/** The drawn box of `selector` is `height`; points `reach` beyond it, above and below, still press it. */
export async function expectTapArea(page: Session, selector: string, height: number, reach: number, text = ""): Promise<void> {
  const found = await read<Box | null>(page, "box", selector, text);
  expect(found, `${selector} "${text}"`).not.toBeNull();
  expectNear(found!.height, height, `${selector} height`);
  const x = (found!.left + found!.right) / 2;
  expect(await read<boolean>(page, "hits", selector, x, found!.top - reach, text), `${reach}px above ${selector}`).toBe(true);
  expect(await read<boolean>(page, "hits", selector, x, found!.bottom + reach, text), `${reach}px below ${selector}`).toBe(true);
}
