import { act, fireEvent, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, describe, expect, it } from "vitest";
import DiagramPane from "./DiagramPane";

const sheets = import.meta.glob<string>("./DiagramPane.css", { query: "?raw", import: "default", eager: true });

const SIZE = { width: 400, height: 200 };

afterEach(() => {
  delete document.documentElement.dataset.os;
});

/** The pane, with a textarea beside it standing for the workflow's editor. */
function renderPane(size: { width: number; height: number } | null = SIZE, child = <svg viewBox="0 0 400 200" />) {
  const view = render(
    <>
      <textarea aria-label="Editor" />
      <DiagramPane label="State diagram" meta="5 statuses · 7 transitions" size={size}>
        {child}
      </DiagramPane>
    </>,
  );
  return view;
}

const group = () => screen.getByRole("group", { name: "Diagram zoom" });
const percent = () => within(group()).getAllByRole("button")[1];
const zoomIn = () => screen.getByRole("button", { name: "Zoom in" });
const zoomOut = () => screen.getByRole("button", { name: "Zoom out" });
const frame = (container: HTMLElement) => container.querySelector<HTMLElement>(".wf-svgwrap")!;
const sizer = (container: HTMLElement) => container.querySelector<HTMLElement>(".wf-sizer")!;

/** Sends a key to the focused editor; true when the pane swallowed it. */
function press(target: Element, init: KeyboardEventInit) {
  return !fireEvent.keyDown(target, init);
}

describe("DiagramPane's header", () => {
  it("shows the label, the meta, and zoom out, the percentage and zoom in, in that order", () => {
    renderPane();
    expect(screen.getByText("State diagram")).toBeTruthy();
    expect(screen.getByText("5 statuses · 7 transitions")).toBeTruthy();
    const buttons = within(group()).getAllByRole("button");
    expect(buttons).toHaveLength(3);
    expect(buttons[0].getAttribute("aria-label")).toBe("Zoom out");
    expect(buttons[1].textContent?.trim()).toBe("100%");
    expect(buttons[2].getAttribute("aria-label")).toBe("Zoom in");
    expect(screen.queryByRole("button", { name: /fit/i })).toBeNull();
  });

  it("names the shortcut with ⌘ on macOS and Ctrl elsewhere", () => {
    const { unmount } = renderPane();
    expect(zoomIn().getAttribute("title")).toContain("Ctrl");
    expect(zoomIn().getAttribute("title")).not.toContain("⌘");
    unmount();
    document.documentElement.dataset.os = "mac";
    renderPane();
    expect(zoomIn().getAttribute("title")).toContain("⌘");
    expect(percent().getAttribute("title")).toContain("⌘");
  });
});

describe("DiagramPane's zoom buttons", () => {
  it("move up through the seven steps and stop at 200%", async () => {
    renderPane();
    const seen = [percent().textContent?.trim()];
    for (let i = 0; i < 3; i++) {
      await userEvent.click(zoomIn());
      seen.push(percent().textContent?.trim());
    }
    expect(seen).toEqual(["100%", "125%", "150%", "200%"]);
    expect((zoomIn() as HTMLButtonElement).disabled).toBe(true);
    expect((zoomOut() as HTMLButtonElement).disabled).toBe(false);
  });

  it("move down through the seven steps and stop at 50%", async () => {
    renderPane();
    const seen = [percent().textContent?.trim()];
    for (let i = 0; i < 3; i++) {
      await userEvent.click(zoomOut());
      seen.push(percent().textContent?.trim());
    }
    expect(seen).toEqual(["100%", "80%", "67%", "50%"]);
    expect((zoomOut() as HTMLButtonElement).disabled).toBe(true);
    expect((zoomIn() as HTMLButtonElement).disabled).toBe(false);
  });

  it("reset to 100% from the percentage", async () => {
    renderPane();
    await userEvent.click(zoomIn());
    await userEvent.click(zoomIn());
    expect(percent().textContent?.trim()).toBe("150%");
    await userEvent.click(percent());
    expect(percent().textContent?.trim()).toBe("100%");
  });
});

describe("DiagramPane's frame", () => {
  it("sizes the diagram by the zoom and keeps its own height fixed", async () => {
    const { container } = renderPane();
    const base = frame(container).style.getPropertyValue("--wf-base-h");
    expect(base).toBe("200px");
    expect(sizer(container).style.width).toBe("400px");
    expect(sizer(container).style.height).toBe("200px");

    await userEvent.click(zoomIn());
    expect(sizer(container).style.width).toBe("500px");
    expect(sizer(container).style.height).toBe("250px");

    await userEvent.click(zoomOut());
    await userEvent.click(zoomOut());
    expect(sizer(container).style.width).toBe(`${Math.round(400 * 0.8)}px`);
    await userEvent.click(zoomOut());
    expect(sizer(container).style.width).toBe(`${Math.round(400 * 0.67)}px`);
    expect(sizer(container).style.height).toBe(`${Math.round(200 * 0.67)}px`);

    expect(frame(container).style.getPropertyValue("--wf-base-h")).toBe(base);
  });

  it("keeps the diagram inside the sizer", () => {
    const { container } = renderPane();
    expect(sizer(container).parentElement).toBe(frame(container));
    expect(sizer(container).querySelector("svg")).toBeTruthy();
  });

  it("does not draw the diagram again when the zoom changes", async () => {
    let renders = 0;
    function Diagram() {
      renders += 1;
      return <svg viewBox="0 0 400 200" />;
    }
    renderPane(SIZE, <Diagram />);
    expect(renders).toBe(1);
    await userEvent.click(zoomIn());
    await userEvent.click(zoomIn());
    await userEvent.click(zoomOut());
    await userEvent.click(percent());
    expect(renders).toBe(1);
  });

  it("has a stylesheet that keeps zoom inside the frame", () => {
    const css = sheets["./DiagramPane.css"] ?? "";
    const rule = css.match(/\.wf-svgwrap\s*\{([^}]*)\}/)?.[1] ?? "";
    expect(rule).toMatch(/contain:\s*size/);
    expect(rule).toMatch(/overflow:\s*auto/);
    expect(rule).toMatch(/max-height:\s*60vh/);
    expect(rule).toMatch(/height:\s*calc\(var\(--wf-base-h\)/);
  });
});

describe("DiagramPane's shortcuts", () => {
  it("zoom with Cmd while the editor has the focus", () => {
    renderPane();
    const editor = screen.getByRole("textbox", { name: "Editor" });
    editor.focus();
    expect(press(editor, { key: "=", metaKey: true })).toBe(true);
    expect(percent().textContent?.trim()).toBe("125%");
    expect(press(editor, { key: "-", metaKey: true })).toBe(true);
    expect(press(editor, { key: "-", metaKey: true })).toBe(true);
    expect(percent().textContent?.trim()).toBe("80%");
    expect(press(editor, { key: "0", metaKey: true })).toBe(true);
    expect(percent().textContent?.trim()).toBe("100%");
  });

  it("zoom with Ctrl, as on Linux, while the editor has the focus", () => {
    renderPane();
    const editor = screen.getByRole("textbox", { name: "Editor" });
    editor.focus();
    expect(press(editor, { key: "=", ctrlKey: true })).toBe(true);
    expect(press(editor, { key: "+", ctrlKey: true, shiftKey: true })).toBe(true);
    expect(percent().textContent?.trim()).toBe("150%");
    expect(press(editor, { key: "-", ctrlKey: true })).toBe(true);
    expect(percent().textContent?.trim()).toBe("125%");
    expect(press(editor, { key: "0", ctrlKey: true })).toBe(true);
    expect(percent().textContent?.trim()).toBe("100%");
  });

  it("leave plain typing alone", () => {
    renderPane();
    const editor = screen.getByRole("textbox", { name: "Editor" });
    editor.focus();
    expect(press(editor, { key: "=" })).toBe(false);
    expect(press(editor, { key: "-" })).toBe(false);
    expect(press(editor, { key: "=", metaKey: true, altKey: true })).toBe(false);
    expect(percent().textContent?.trim()).toBe("100%");
  });

  it("are swallowed even with nothing to draw, so the app never zooms", () => {
    renderPane(null, <p>Nothing to draw yet</p>);
    expect(screen.queryByRole("group", { name: "Diagram zoom" })).toBeNull();
    expect(screen.getByText("Nothing to draw yet")).toBeTruthy();
    const editor = screen.getByRole("textbox", { name: "Editor" });
    editor.focus();
    expect(press(editor, { key: "=", metaKey: true })).toBe(true);
    expect(press(editor, { key: "0", ctrlKey: true })).toBe(true);
  });

  it("stop once the pane is gone", () => {
    const { unmount } = renderPane();
    unmount();
    expect(fireEvent.keyDown(document.body, { key: "=", metaKey: true })).toBe(true);
  });
});

describe("DiagramPane's pinch", () => {
  it("zooms the diagram on a ctrl wheel over the frame", () => {
    const { container } = renderPane();
    const event = new WheelEvent("wheel", {
      ctrlKey: true,
      deltaY: -100,
      clientX: 10,
      clientY: 10,
      bubbles: true,
      cancelable: true,
    });
    act(() => {
      sizer(container).dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(true);
    expect(percent().textContent?.trim()).toBe(`${Math.round(Math.exp(0.5) * 100)}%`);
  });

  it("does not zoom on a ctrl wheel outside the frame", () => {
    renderPane();
    act(() => {
      group().dispatchEvent(new WheelEvent("wheel", { ctrlKey: true, deltaY: -100, bubbles: true, cancelable: true }));
    });
    expect(percent().textContent?.trim()).toBe("100%");
  });

  it("lets a plain wheel scroll the frame", () => {
    const { container } = renderPane();
    const event = new WheelEvent("wheel", { deltaY: -100, bubbles: true, cancelable: true });
    act(() => {
      frame(container).dispatchEvent(event);
    });
    expect(event.defaultPrevented).toBe(false);
    expect(percent().textContent?.trim()).toBe("100%");
  });

  it("zooms the diagram on Safari's gesture events over the frame", () => {
    const { container } = renderPane();
    const gesture = (type: string, scale: number) => {
      const event = Object.assign(new Event(type, { bubbles: true, cancelable: true }), {
        scale,
        clientX: 10,
        clientY: 10,
      });
      act(() => {
        frame(container).dispatchEvent(event);
      });
      return event;
    };
    expect(gesture("gesturestart", 1).defaultPrevented).toBe(true);
    expect(gesture("gesturechange", 1.5).defaultPrevented).toBe(true);
    expect(percent().textContent?.trim()).toBe("150%");
    gesture("gesturechange", 3);
    expect(percent().textContent?.trim()).toBe("200%");
  });
});
