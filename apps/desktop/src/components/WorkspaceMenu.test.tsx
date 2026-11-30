import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";

import css from "../styles.css?raw";
import WorkspaceMenu from "./WorkspaceMenu";

// Contract (plan, Task A): `<WorkspaceMenu workspaces currentId onSwitch
// onSettings onCreate onLogOut />` renders the sidebar footer's menu with
// exactly the workspaces, Settings, Create workspace and Log out.

const workspaces = [
  { id: "w1", name: "Northwind" },
  { id: "w2", name: "Acme" },
];

function setup() {
  const props = {
    onSwitch: vi.fn(),
    onSettings: vi.fn(),
    onCreate: vi.fn(),
    onLogOut: vi.fn(),
  };
  render(<WorkspaceMenu workspaces={workspaces} currentId="w1" {...props} />);
  return props;
}

/** The declarations of every rule whose selector list is exactly `selector`. */
function rulesFor(selector: string): string[] {
  const found: string[] = [];
  const plain = css.replace(/\/\*[\s\S]*?\*\//g, "");
  for (const match of plain.matchAll(/([^{}]+)\{([^{}]*)\}/g)) {
    if (match[1].trim() === selector) found.push(match[2]);
  }
  return found;
}

describe("WorkspaceMenu", () => {
  it("is a menu labelled Workspaces with a sentence-case Workspaces head", () => {
    setup();
    const menu = screen.getByRole("menu", { name: "Workspaces" });
    const head = menu.querySelector(".ws-head");
    expect(head?.textContent).toBe("Workspaces");
  });

  it("holds exactly the workspaces, Settings, Create workspace and Log out, in that order", () => {
    setup();
    const menu = screen.getByRole("menu", { name: "Workspaces" });
    const items = Array.from(menu.querySelectorAll('[role^="menuitem"]')).map((item) =>
      (item.textContent ?? "").replace("⌘,", "").trim(),
    );
    expect(items).toEqual(["Northwind", "Acme", "Settings", "Create workspace", "Log out"]);
  });

  it("drops the connection area, the server switch and Switch appearance", () => {
    setup();
    expect(screen.queryByText(/Switch appearance/)).toBeNull();
    expect(screen.queryByText(/Use this Mac/)).toBeNull();
    expect(screen.queryByText(/Connect to a server/)).toBeNull();
    expect(screen.queryByText(/this Mac/)).toBeNull();
    expect(document.querySelector(".ws-conn")).toBeNull();
  });

  it("checks the current workspace only", () => {
    setup();
    expect(screen.getByRole("menuitemradio", { name: /Northwind/ }).getAttribute("aria-checked")).toBe("true");
    expect(screen.getByRole("menuitemradio", { name: /Acme/ }).getAttribute("aria-checked")).toBe("false");
  });

  it("fires each callback from its item", async () => {
    const props = setup();
    await userEvent.click(screen.getByRole("menuitemradio", { name: /Acme/ }));
    expect(props.onSwitch).toHaveBeenCalledWith("w2");
    await userEvent.click(screen.getByRole("menuitem", { name: /Settings/ }));
    expect(props.onSettings).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByRole("menuitem", { name: "Create workspace" }));
    expect(props.onCreate).toHaveBeenCalledTimes(1);
    await userEvent.click(screen.getByRole("menuitem", { name: "Log out" }));
    expect(props.onLogOut).toHaveBeenCalledTimes(1);
  });
});

describe("WorkspaceMenu styles", () => {
  it("the Workspaces head uses the prototype's values: 11px, weight 600, muted, no uppercase", () => {
    const heads = rulesFor(".ws-head");
    expect(heads.length).toBeGreaterThan(0);
    for (const rule of heads) {
      expect(rule).not.toMatch(/text-transform/);
      expect(rule).not.toMatch(/letter-spacing/);
    }
    const all = heads.join(";");
    expect(all).toMatch(/font-size:\s*var\(--fs-xs\)/);
    expect(all).toMatch(/font-weight:\s*600/);
    expect(all).toMatch(/color:\s*var\(--muted\)/);
  });

  it("bolds the current workspace", () => {
    expect(rulesFor('.ws-item[aria-checked="true"]').join(";")).toMatch(/font-weight:\s*600/);
  });

  it("lifts the rail above the page so a folded sidebar's menu paints over the task list", () => {
    const rail = rulesFor(".rail").join(";");
    expect(rail).toMatch(/position:\s*relative/);
    expect(rail).toMatch(/z-index:\s*20/);
  });

  it("has no .ws-conn rule left", () => {
    expect(css).not.toMatch(/\.ws-conn\b/);
  });
});
