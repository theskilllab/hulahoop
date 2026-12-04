import { act, render } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it, vi } from "vitest";
import { publishTaskLinks } from "../taskLinks";
import MarkdownView from "./MarkdownView";

afterEach(() => publishTaskLinks(null));

function keyLinks(container: HTMLElement) {
  return [...container.querySelectorAll<HTMLAnchorElement>("a[data-task-key]")];
}

describe("MarkdownView task keys", () => {
  it("links the keys of loaded tasks wherever markdown is shown, and opens the task", async () => {
    const open = vi.fn();
    publishTaskLinks({ keys: ["HUL-3"], open });
    const { container } = render(<MarkdownView value="Follows HUL-3, not HUL-9 or utf-8." />);
    const links = keyLinks(container);
    expect(links.map((link) => link.textContent)).toEqual(["HUL-3"]);
    await userEvent.click(links[0]);
    expect(open).toHaveBeenCalledWith("HUL-3");
  });

  it("leaves a key inside code alone", () => {
    publishTaskLinks({ keys: ["HUL-3"], open: vi.fn() });
    const { container } = render(<MarkdownView value={"Run `git switch HUL-3`."} />);
    expect(keyLinks(container)).toEqual([]);
  });

  it("links a key once its task is loaded", () => {
    const { container } = render(<MarkdownView value="See HUL-3." />);
    expect(keyLinks(container)).toEqual([]);
    act(() => publishTaskLinks({ keys: ["HUL-3"], open: vi.fn() }));
    expect(keyLinks(container).length).toBe(1);
  });
});
