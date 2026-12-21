/**
 * SplitPane's `nodetail` (iPad plan D9): the list alone, with the class the
 * tablet stylesheet makes one column, and no detail rendered. A phone that
 * pushes its detail ignores it.
 */
import { render, screen } from "@testing-library/react";
import type { ComponentProps, ComponentType } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import { atPhoneWidth } from "../test/device";
import { atTablet, leaveTablet } from "../test/tablet";
import SplitPaneNow from "./SplitPane";

// `nodetail` is not in the component's type yet; the contract is checked at run time.
const SplitPane = SplitPaneNow as unknown as ComponentType<ComponentProps<typeof SplitPaneNow> & { nodetail?: boolean }>;

afterEach(() => leaveTablet());

const root = () => document.querySelector(".split-pane") as HTMLElement;

describe("SplitPane on a tablet", () => {
  it("shows the list and the detail side by side without nodetail", async () => {
    await atTablet();
    render(<SplitPane label="Inbox" list={<p>The list</p>} detail={<p>The item</p>} />);
    expect(root().classList.contains("nodetail")).toBe(false);
    expect(document.querySelector(".split-pane-detail")).toBeTruthy();
    expect(screen.getByText("The item")).toBeTruthy();
  });

  it("with nodetail adds the class and leaves the detail out", async () => {
    await atTablet();
    render(<SplitPane nodetail label="Inbox" list={<p>The list</p>} detail={<p>The item</p>} />);
    expect(root().className).toBe("split-pane nodetail");
    expect(document.querySelector(".split-pane-detail")).toBeNull();
    expect(screen.queryByText("The item")).toBeNull();
    expect(screen.getByRole("region", { name: "Inbox" }).textContent).toBe("The list");
  });
});

describe("SplitPane on a phone", () => {
  it("ignores nodetail while it pushes the detail", () => {
    atPhoneWidth();
    render(
      <SplitPane nodetail label="Inbox" list={<p>The list</p>} detail={<p>The item</p>} pushed={{ open: true, onBack: vi.fn(), back: "Inbox" }} />,
    );
    expect(root().classList.contains("nodetail")).toBe(false);
    expect(screen.getByText("The item")).toBeTruthy();
  });
});
