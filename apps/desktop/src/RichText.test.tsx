/**
 * RichText reports a change only when the document changes in the editor:
 * mounting it, or turning editing on and off, tells `onChange` nothing, so a
 * screen that saves on `onChange` saves nothing a person did not write.
 */
import type { Editor } from "@tiptap/core";
import { act, render, waitFor } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";
import RichText from "./RichText";

/** The live editor tiptap keeps on its DOM node. */
const live = () => (document.querySelector(".richtext-prose") as HTMLElement & { editor: Editor }).editor;
const settle = () => act(() => new Promise((done) => setTimeout(done, 50)));

describe("RichText", () => {
  it("does not call onChange when an editable field is mounted", async () => {
    const onChange = vi.fn();
    render(<RichText value="Hello" onChange={onChange} />);
    await waitFor(() => expect(document.querySelector(".richtext-prose")).toBeTruthy());
    await settle();
    expect(onChange).not.toHaveBeenCalled();
  });

  it("does not call onChange when editing is turned on and off again", async () => {
    const onChange = vi.fn();
    const { rerender } = render(<RichText value="Hello" onChange={onChange} editable={false} />);
    await waitFor(() => expect(document.querySelector(".richtext-prose")).toBeTruthy());
    await settle();
    expect(onChange).not.toHaveBeenCalled();

    rerender(<RichText value="Hello" onChange={onChange} editable />);
    await settle();
    expect(live().isEditable).toBe(true);
    expect(onChange).not.toHaveBeenCalled();

    rerender(<RichText value="Hello" onChange={onChange} editable={false} />);
    await settle();
    expect(live().isEditable).toBe(false);
    expect(onChange).not.toHaveBeenCalled();
  });

  it("calls onChange with the markdown when the text is changed in the editor", async () => {
    const onChange = vi.fn();
    render(<RichText value="Hello" onChange={onChange} />);
    await waitFor(() => expect(document.querySelector(".richtext-prose")).toBeTruthy());
    act(() => {
      live().commands.focus("end");
      live().commands.insertContent(" there");
    });
    expect(onChange).toHaveBeenCalled();
    expect(onChange.mock.lastCall?.[0]).toContain("Hello there");
  });
});
