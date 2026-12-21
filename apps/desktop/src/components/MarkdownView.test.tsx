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

describe("MarkdownView plain, for text from outside the app", () => {
  it("paints no mention and links no task key", () => {
    publishTaskLinks({ keys: ["HUL-3"], open: vi.fn() });
    const { container } = render(<MarkdownView plain value="Thanks @reza for HUL-3." />);
    expect(keyLinks(container)).toEqual([]);
    expect(container.querySelector(".mention, [data-mention], [data-type='mention']")).toBeNull();
    expect(container.textContent).toContain("Thanks @reza for HUL-3.");
  });

  it("removes images", () => {
    const { container } = render(<MarkdownView plain value={"Look:\n\n![a chart](https://example.com/chart.png)"} />);
    expect(container.querySelector("img")).toBeNull();
  });

  it("keeps an https link, opened in the browser", () => {
    const { container } = render(<MarkdownView plain value="See [the docs](https://example.com/docs)." />);
    const link = container.querySelector("a")!;
    expect(link.getAttribute("href")).toBe("https://example.com/docs");
    expect(link.target).toBe("_blank");
  });

  it.each([
    ["a javascript: link", "[click](javascript:alert(1))"],
    ["a relative link", "[settings](/settings)"],
    ["a file link", "[secret](file:///etc/passwd)"],
  ])("takes the href off %s", (_name, value) => {
    const { container } = render(<MarkdownView plain value={value} />);
    for (const link of container.querySelectorAll("a")) expect(link.hasAttribute("href")).toBe(false);
  });

  it("changes nothing without plain", () => {
    publishTaskLinks({ keys: ["HUL-3"], open: vi.fn() });
    const { container } = render(<MarkdownView value={"See HUL-3.\n\n![a chart](https://example.com/chart.png)"} />);
    expect(keyLinks(container).length).toBe(1);
    expect(container.querySelector("img")).not.toBeNull();
  });
});

describe("MarkdownView moments", () => {
  afterEach(() => {
    vi.unstubAllEnvs();
  });

  it("words a moment in a comment in the device's clock", () => {
    vi.stubEnv("TZ", "Asia/Jakarta");
    const at = new Date();
    at.setMilliseconds(0);
    const token = `{at:${at.toISOString().replace(".000Z", "Z")}}`;
    const local = at.toLocaleTimeString(undefined, { hour: "2-digit", minute: "2-digit" });
    const { container } = render(
      <MarkdownView value={`Ran again by itself: the provider asked to slow down; it starts at ${token} (Jev, 95%).`} />,
    );
    expect(container.textContent).toContain(`it starts at ${local}`);
    expect(container.textContent).not.toContain("{at:");
    expect(container.textContent).not.toContain("UTC");
  });
});
