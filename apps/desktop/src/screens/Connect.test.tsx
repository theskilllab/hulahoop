import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import css from "../styles.css?raw";

const api = vi.hoisted(() => ({
  probe: vi.fn(),
  saveRemote: vi.fn(),
  savedRemote: vi.fn(),
  signIn: vi.fn(),
  signUp: vi.fn(),
  forgetRemoteServer: vi.fn(),
}));

vi.mock("../api", () => api);

import Connect from "./Connect";

const ADDRESS = "https://hula.example";

beforeEach(() => {
  vi.resetAllMocks();
  api.savedRemote.mockReturnValue(null);
});

const address = () => screen.getByLabelText(/^Server address/);
const email = () => screen.getByLabelText(/^Email/);
const password = () => screen.getByLabelText(/^Password/);
const link = (name: string) => screen.getByRole("button", { name });

/** Renders the screen and picks the "A server" tile, landing on sign in. */
async function openServer(props: { onCancel?: () => void } = {}) {
  const onConnected = vi.fn();
  render(<Connect onConnected={onConnected} {...props} />);
  await userEvent.click(screen.getByRole("radio", { name: /A server/ }));
  return onConnected;
}

describe("Connect: the first choice", () => {
  it("welcomes with two tiles, This Mac chosen, and no tabs", () => {
    render(<Connect onConnected={vi.fn()} />);
    expect(screen.getByRole("heading", { name: "Welcome to Hulahoop" })).toBeTruthy();
    expect(screen.getByText("Choose where your workspace lives.")).toBeTruthy();
    expect(screen.getByRole("radiogroup", { name: "Where should Hulahoop connect?" })).toBeTruthy();
    const local = screen.getByRole("radio", { name: /This Mac/ }) as HTMLInputElement;
    const server = screen.getByRole("radio", { name: /A server/ }) as HTMLInputElement;
    expect(local.checked).toBe(true);
    expect(server.checked).toBe(false);
    expect(screen.getByText("Everything stays on this computer.")).toBeTruthy();
    expect(screen.getByText("Sign in to one your team runs.")).toBeTruthy();
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    expect(screen.queryAllByRole("tablist")).toHaveLength(0);
  });

  it("This Mac's Continue forgets the saved server and connects", async () => {
    const onConnected = vi.fn();
    render(<Connect onConnected={onConnected} />);
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(api.forgetRemoteServer).toHaveBeenCalled();
    expect(onConnected).toHaveBeenCalled();
  });

  it("opens on A server with the address filled in when a server was saved", () => {
    api.savedRemote.mockReturnValue({ url: ADDRESS, token: "tok" });
    render(<Connect onConnected={vi.fn()} />);
    expect((screen.getByRole("radio", { name: /A server/ }) as HTMLInputElement).checked).toBe(true);
    expect((address() as HTMLInputElement).value).toBe(ADDRESS);
  });
});

describe("Connect: signing in to a server", () => {
  it("shows address, email and password, and signs in with them", async () => {
    api.signIn.mockResolvedValue(undefined);
    const onConnected = await openServer();
    expect(screen.queryAllByRole("tab")).toHaveLength(0);
    expect(screen.queryByLabelText(/^Access token/)).toBeNull();
    expect(screen.queryByLabelText(/^Name/)).toBeNull();
    await userEvent.type(address(), ADDRESS);
    await userEvent.type(email(), "ada@example.com");
    await userEvent.type(password(), "correct horse");
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(api.signIn).toHaveBeenCalledWith(ADDRESS, "ada@example.com", "correct horse");
    expect(onConnected).toHaveBeenCalled();
  });

  it("shows a refused sign-in as an alert and stays on the form", async () => {
    api.signIn.mockRejectedValue(new Error("wrong email or password"));
    const onConnected = await openServer();
    await userEvent.type(address(), ADDRESS);
    await userEvent.type(email(), "ada@example.com");
    await userEvent.type(password(), "nope{Enter}");
    expect((await screen.findByRole("alert")).textContent).toContain("wrong email or password");
    expect(onConnected).not.toHaveBeenCalled();
  });
});

describe("Connect: the access token view", () => {
  it("swaps email and password for a masked token, connects with it, and goes back", async () => {
    api.probe.mockResolvedValue(undefined);
    const onConnected = await openServer();
    await userEvent.type(address(), ADDRESS);
    await userEvent.click(link("Use an access token instead"));

    expect(screen.queryByLabelText(/^Email/)).toBeNull();
    expect(screen.queryByLabelText(/^Password/)).toBeNull();
    const token = screen.getByLabelText(/^Access token/) as HTMLInputElement;
    expect(token.type).toBe("password");
    expect(screen.getByText(/The token in/)).toBeTruthy();
    await userEvent.type(token, "tok");
    await userEvent.click(screen.getByRole("button", { name: "Connect" }));
    expect(api.probe).toHaveBeenCalledWith(ADDRESS, "tok");
    expect(api.saveRemote).toHaveBeenCalledWith(ADDRESS, "tok");
    expect(onConnected).toHaveBeenCalled();

    await userEvent.click(link("Use email and password instead"));
    expect(screen.queryByLabelText(/^Access token/)).toBeNull();
    expect(email()).toBeTruthy();
    expect(password()).toBeTruthy();
    expect(screen.getByRole("button", { name: "Sign in" })).toBeTruthy();
  });
});

describe("Connect: the register view", () => {
  it("shows the sign-up fields, creates an account with an invite code, and goes back", async () => {
    api.signUp.mockResolvedValue(undefined);
    const onConnected = await openServer();
    await userEvent.type(address(), ADDRESS);
    await userEvent.click(link("Register for an account"));

    await userEvent.type(screen.getByLabelText(/^Name/), "Grace");
    await userEvent.type(email(), "grace@example.com");
    await userEvent.type(password(), "another long password");
    const invite = screen.getByLabelText(/^Invite code/);
    expect(invite.getAttribute("placeholder")).toBe("Only if the server asks for one");
    await userEvent.type(invite, " hinv_abc ");
    await userEvent.click(screen.getByRole("button", { name: "Create account" }));
    expect(api.signUp).toHaveBeenCalledWith(ADDRESS, {
      name: "Grace",
      email: "grace@example.com",
      password: "another long password",
      invite: "hinv_abc",
    });
    expect(onConnected).toHaveBeenCalled();

    await userEvent.click(link("Back to sign in"));
    expect(screen.queryByLabelText(/^Name/)).toBeNull();
    expect(screen.queryByLabelText(/^Invite code/)).toBeNull();
    expect(screen.getByRole("button", { name: "Sign in" })).toBeTruthy();
  });

  it("always offers the register link on sign in", async () => {
    await openServer();
    expect(link("Register for an account")).toBeTruthy();
    expect(link("Use an access token instead")).toBeTruthy();
  });
});

describe("Connect: moving between views", () => {
  it("clears a shown error and keeps the typed address", async () => {
    api.signIn.mockRejectedValue(new Error("wrong email or password"));
    await openServer();
    await userEvent.type(address(), ADDRESS);
    await userEvent.type(email(), "ada@example.com");
    await userEvent.type(password(), "nope{Enter}");
    await screen.findByRole("alert");

    await userEvent.click(link("Use an access token instead"));
    expect(screen.queryByRole("alert")).toBeNull();
    expect((address() as HTMLInputElement).value).toBe(ADDRESS);
  });

  it("gives every input an explicit themed type in every view", async () => {
    await openServer();
    const allowed = ["text", "email", "password", "radio"];
    const check = () => {
      for (const input of document.querySelectorAll("input")) {
        expect(allowed).toContain(input.getAttribute("type"));
      }
    };
    check();
    expect(address().getAttribute("type")).toBe("text");
    expect(email().getAttribute("type")).toBe("email");
    await userEvent.click(link("Use an access token instead"));
    check();
    await userEvent.click(link("Use email and password instead"));
    await userEvent.click(link("Register for an account"));
    check();
  });

  it("keeps the plain-HTTP note under each server view", async () => {
    const note = /travel over plain HTTP unless the server sits behind HTTPS/;
    await openServer();
    expect(screen.getByText(note)).toBeTruthy();
    await userEvent.click(link("Use an access token instead"));
    expect(screen.getByText(note)).toBeTruthy();
    await userEvent.click(link("Use email and password instead"));
    await userEvent.click(link("Register for an account"));
    expect(screen.getByText(note)).toBeTruthy();
  });

  it("shows Cancel only when the person can go back", async () => {
    const onCancel = vi.fn();
    await openServer({ onCancel });
    await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
    expect(onCancel).toHaveBeenCalled();
  });

  it("has no Cancel without somewhere to go back to", async () => {
    render(<Connect onConnected={vi.fn()} />);
    expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull();
    await userEvent.click(screen.getByRole("radio", { name: /A server/ }));
    expect(screen.queryByRole("button", { name: "Cancel" })).toBeNull();
  });
});

describe("Connect: the shared stylesheet", () => {
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");

  it("themes email inputs with the shared form rule", () => {
    const forms = [...plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)].find((rule) =>
      rule[1].split(",").map((selector) => selector.trim()).includes('input[type="password"]'),
    );
    expect(forms?.[1].split(",").map((selector) => selector.trim())).toContain('input[type="email"]');
  });

  it("has no .connect rules left", () => {
    expect(plain).not.toMatch(/\.connect\b/);
  });
});

describe("Connect: while the app checks the server", () => {
  it("says so as a hint", () => {
    render(<Connect onConnected={vi.fn()} status="Checking compatibility…" />);
    const hint = screen.getByText("Checking compatibility…");
    expect(hint.tagName).toBe("P");
    expect(hint.classList.contains("hint")).toBe(true);
  });

  it("says nothing of it without a status", () => {
    render(<Connect onConnected={vi.fn()} status={null} />);
    expect(screen.queryByText("Checking compatibility…")).toBeNull();
  });
});

describe("Connect: under the mobile shell", () => {
  type Bridge = { invoke: (command: string) => Promise<unknown> };
  const shellWindow = window as unknown as { __TAURI_INTERNALS__?: Bridge };

  async function under(kind: "mobile" | "desktop") {
    shellWindow.__TAURI_INTERNALS__ = {
      invoke: (command) =>
        command === "shell_info" ? Promise.resolve({ kind }) : Promise.reject(new Error(`Command ${command} not found`)),
    };
    const { loadShell } = await import("../shell");
    await loadShell();
  }

  afterEach(() => {
    delete shellWindow.__TAURI_INTERNALS__;
  });

  // The shell module keeps the first answer it got, so the desktop case runs before any mobile one.

  it("is as before on the desktop shell", async () => {
    await under("desktop");
    render(<Connect onConnected={vi.fn()} />);
    expect(screen.getByText("Choose where your workspace lives.")).toBeTruthy();
    expect(screen.getByRole("radiogroup", { name: "Where should Hulahoop connect?" })).toBeTruthy();
    expect((screen.getByRole("radio", { name: /This Mac/ }) as HTMLInputElement).checked).toBe(true);
  });

  it("offers no choice and no This Mac, only the server form", async () => {
    await under("mobile");
    render(<Connect onConnected={vi.fn()} />);
    expect(screen.queryByRole("radiogroup")).toBeNull();
    expect(screen.queryAllByRole("radio")).toHaveLength(0);
    expect(screen.queryByText(/This Mac/)).toBeNull();
    expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
    expect(address()).toBeTruthy();
    expect(email()).toBeTruthy();
    expect(password()).toBeTruthy();
  });

  it("asks to sign in to a server and leaves out the plain HTTP advice", async () => {
    await under("mobile");
    render(<Connect onConnected={vi.fn()} />);
    expect(screen.getByText("Sign in to your server.")).toBeTruthy();
    expect(screen.queryByText("Choose where your workspace lives.")).toBeNull();
    expect(screen.queryByText(/plain HTTP/)).toBeNull();
    expect(screen.queryByText(/SSH tunnel/)).toBeNull();
  });

  it("signs in with the address, email and password", async () => {
    await under("mobile");
    api.signIn.mockResolvedValue(undefined);
    const onConnected = vi.fn();
    render(<Connect onConnected={onConnected} />);
    await userEvent.type(address(), ADDRESS);
    await userEvent.type(email(), "ada@example.com");
    await userEvent.type(password(), "secret");
    await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
    expect(api.signIn).toHaveBeenCalledWith(ADDRESS, "ada@example.com", "secret");
    expect(onConnected).toHaveBeenCalled();
  });


});
