/**
 * Drives WebKitGTK's MiniBrowser through WebKitWebDriver under `xvfb-run`, so a
 * test can lay the app out and read real boxes. jsdom lays nothing out, and
 * GTK's Broadway backend starts but does not either; Xvfb is the only display
 * the agent machines have.
 *
 * Every process is started in a group of its own and stopped by the PID that
 * started it: the machine is shared, so nothing here is stopped by name.
 */
import { spawn, type ChildProcess } from "node:child_process";
import fs from "node:fs";
import net from "node:net";
import path from "node:path";

/** What is missing from the machine; the dev shell provides both. */
export class MissingTool extends Error {}

/** A process started in its own group, and how to stop the whole group. */
export interface Started {
  child: ChildProcess;
  stop: () => void;
}

/** Starts `command` in a new process group; `stop` signals that group only. */
export function startGroup(command: string, args: string[], env: NodeJS.ProcessEnv = process.env): Started {
  const child = spawn(command, args, { detached: true, stdio: "ignore", env });
  const stop = () => {
    if (child.pid === undefined || child.exitCode !== null) return;
    try {
      process.kill(-child.pid, "SIGTERM");
    } catch {
      // Already gone.
    }
  };
  return { child, stop };
}

/** The absolute path of `name` on PATH, or a failure naming the dev shell. */
export function onPath(name: string): string {
  for (const dir of (process.env.PATH ?? "").split(path.delimiter)) {
    const candidate = path.join(dir, name);
    if (fs.existsSync(candidate)) return candidate;
  }
  throw new MissingTool(
    `${name} is not on PATH. The measuring check needs WebKitWebDriver and xvfb-run from the dev shell: run it under \`direnv exec .\` or \`nix develop\`.`,
  );
}

/** MiniBrowser ships beside WebKitWebDriver, in the same webkitgtk package. */
export function miniBrowserFor(driver: string): string {
  const binary = path.join(path.dirname(fs.realpathSync(driver)), "..", "libexec", "webkit2gtk-4.1", "MiniBrowser");
  if (!fs.existsSync(binary)) throw new MissingTool(`MiniBrowser was not found at ${binary}`);
  return binary;
}

/** A free TCP port on the loopback interface. */
export function freePort(): Promise<number> {
  return new Promise((resolve, reject) => {
    const server = net.createServer();
    server.once("error", reject);
    server.listen(0, "127.0.0.1", () => {
      const address = server.address();
      const port = typeof address === "object" && address ? address.port : 0;
      server.close(() => resolve(port));
    });
  });
}

/** A WebDriver error, with the command that met it. */
export class DriverError extends Error {}

/** One WebDriver session: the few commands the check needs. */
export class Session {
  constructor(
    private readonly base: string,
    readonly id: string,
  ) {}

  private async call<T>(method: string, route: string, body?: unknown): Promise<T> {
    const response = await fetch(`${this.base}/session/${this.id}${route}`, {
      method,
      headers: { "content-type": "application/json" },
      body: body === undefined ? undefined : JSON.stringify(body),
    });
    const payload = (await response.json()) as { value: T & { error?: string; message?: string } };
    if (!response.ok) throw new DriverError(`${method} ${route}: ${payload.value?.message ?? response.status}`);
    return payload.value;
  }

  navigate(url: string): Promise<void> {
    return this.call("POST", "/url", { url });
  }

  /** Switches into the first iframe of the top page, where the app runs. */
  async enterFrame(): Promise<void> {
    await this.call("POST", "/frame", { id: null });
    const frame = await this.call<Record<string, string>>("POST", "/element", {
      using: "css selector",
      value: "iframe",
    });
    await this.call("POST", "/frame", { id: frame });
  }

  /** Runs `body` in the page as a function body; `args` are its `arguments`. */
  run<T>(body: string, ...args: unknown[]): Promise<T> {
    return this.call<T>("POST", "/execute/sync", { script: body, args });
  }

  /** Runs an async `body`; it calls `arguments[arguments.length - 1]` with its result. */
  runAsync<T>(body: string, ...args: unknown[]): Promise<T> {
    return this.call<T>("POST", "/execute/async", { script: body, args });
  }

  async close(): Promise<void> {
    await fetch(`${this.base}/session/${this.id}`, { method: "DELETE" }).catch(() => undefined);
  }
}

async function waitForDriver(base: string, deadline: number): Promise<void> {
  while (Date.now() < deadline) {
    const ready = await fetch(`${base}/status`)
      .then((response) => response.ok)
      .catch(() => false);
    if (ready) return;
    await new Promise((resolve) => setTimeout(resolve, 200));
  }
  throw new DriverError(`WebKitWebDriver did not answer at ${base}`);
}

/** A browser under its own X server, and how to stop all of it. */
export interface Browser {
  session: Session;
  stop: () => Promise<void>;
}

/** Starts Xvfb, WebKitWebDriver and MiniBrowser, and opens a session. */
export async function startBrowser(): Promise<Browser> {
  const driver = onPath("WebKitWebDriver");
  const xvfbRun = onPath("xvfb-run");
  const binary = miniBrowserFor(driver);
  const port = await freePort();
  // Several checks start at once; each looks for a free display from its own number, not all from 99.
  const display = String(100 + (port % 800));
  const started = startGroup(xvfbRun, ["-a", "-n", display, "-s", "-screen 0 1280x1024x24", driver, `--port=${port}`]);
  const base = `http://127.0.0.1:${port}`;
  try {
    await waitForDriver(base, Date.now() + 30_000);
    const response = await fetch(`${base}/session`, {
      method: "POST",
      headers: { "content-type": "application/json" },
      body: JSON.stringify({
        capabilities: { alwaysMatch: { "webkitgtk:browserOptions": { binary, args: ["--automation"] } } },
      }),
    });
    const payload = (await response.json()) as { value: { sessionId?: string; message?: string } };
    if (!payload.value.sessionId) throw new DriverError(`no session: ${payload.value.message ?? response.status}`);
    const session = new Session(base, payload.value.sessionId);
    return {
      session,
      stop: async () => {
        await session.close();
        started.stop();
      },
    };
  } catch (error) {
    started.stop();
    throw error;
  }
}

/** True where WebKitGTK exists; macOS has no WebKitGTK, so the check is skipped there. */
export const canMeasure = process.platform === "linux";

