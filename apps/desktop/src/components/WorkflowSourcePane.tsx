import { useRef, useState } from "react";

import type { WorkflowDoc } from "../api";
import Icon from "../Icon";
import { WorkflowText } from "./prose";

/** Where the caret sits inside a textarea, in the textarea's own coordinates. */
/**
 * Where the caret is, in the textarea's own coordinates.
 *
 * A mirror of the text is laid over the textarea itself rather than appended to
 * the page, so padding and border cancel out, and the textarea's own scroll is
 * subtracted. Without that subtraction the caret of a long file reports its
 * height in the document and the `@` list walks off the bottom of the pane — which
 * is exactly what happened once a document grew past one screen.
 */
function caretPoint(
  area: HTMLTextAreaElement,
  index: number,
): { x: number; y: number; height: number; line: number } {
  const style = window.getComputedStyle(area);
  const rect = area.getBoundingClientRect();
  const mirror = document.createElement("div");
  mirror.style.position = "absolute";
  mirror.style.visibility = "hidden";
  mirror.style.pointerEvents = "none";
  mirror.style.left = `${rect.left + window.scrollX}px`;
  mirror.style.top = `${rect.top + window.scrollY}px`;
  mirror.style.whiteSpace = "pre-wrap";
  mirror.style.overflowWrap = "break-word";
  mirror.style.width = `${area.clientWidth}px`;
  mirror.style.fontFamily = style.fontFamily;
  mirror.style.fontSize = style.fontSize;
  mirror.style.fontWeight = style.fontWeight;
  mirror.style.lineHeight = style.lineHeight;
  mirror.style.letterSpacing = style.letterSpacing;
  mirror.style.padding = style.padding;
  mirror.style.border = style.border;
  mirror.style.boxSizing = style.boxSizing;
  mirror.textContent = area.value.slice(0, index);
  const marker = document.createElement("span");
  marker.textContent = "\u200b";
  mirror.appendChild(marker);
  document.body.appendChild(mirror);
  const line = Number.parseFloat(style.lineHeight || "18") || 18;
  const point = {
    x: marker.offsetLeft - area.scrollLeft,
    y: marker.offsetTop - area.scrollTop,
    height: area.clientHeight,
    line,
  };
  mirror.remove();
  return point;
}

/** The file pane of the Workflow screen: WORKFLOWS.md as formatted text or as source, with its `@` list. */
export default function WorkflowSourcePane({
  doc,
  source,
  dirty,
  rich,
  names,
  undo,
  setRich,
  setSource,
  setNote,
  onChange: change,
}: {
  doc: WorkflowDoc | null;
  source: string;
  dirty: boolean;
  rich: boolean;
  names: string[];
  /** The sources before each edit, newest last. The screen empties it on save. */
  undo: React.MutableRefObject<string[]>;
  setRich: (rich: boolean) => void;
  setSource: (source: string) => void;
  setNote: (note: string) => void;
  onChange: (next: string, remember?: boolean) => void;
}) {
  const area = useRef<HTMLTextAreaElement | null>(null);

  const [mention, setMention] = useState<
    { start: number; query: string; x: number; y: number; above: boolean; index: number } | null
  >(null);

  /** `@` at the caret opens the team up: type to filter, arrows and Enter to pick. */
  function trackMention(value: string, caret: number) {
    const before = value.slice(0, caret);
    const match = /(?:^|\s)@([\w -]*)$/.exec(before);
    if (!match || !area.current) return setMention(null);
    const point = caretPoint(area.current, caret);
    const below = point.y + point.line + 232;
    setMention({
      start: caret - match[1].length - 1,
      query: match[1],
      x: point.x,
      y: point.y,
      // More room above than below, and the caret is past the halfway mark: open
      // upwards so the list is never clipped by the pane.
      above: below > point.height && point.y > point.height - point.y,
      index: 0,
    });
  }

  function pick(name: string) {
    if (!mention || !area.current) return;
    const caret = area.current.selectionStart;
    const next = `${source.slice(0, mention.start)}@${name} ${source.slice(caret)}`;
    setMention(null);
    change(next);
    requestAnimationFrame(() => {
      const at = mention.start + name.length + 2;
      area.current?.focus();
      area.current?.setSelectionRange(at, at);
    });
  }

  const candidates = mention
    ? names.filter((name) => name.toLowerCase().includes(mention.query.trim().toLowerCase())).slice(0, 8)
    : [];

  return (
    <section className="wf-src" aria-label="WORKFLOWS.md">
      <div className="wf-h">
        <span className="mono od-fill">WORKFLOWS.md</span>
        <button
          type="button"
          className={rich ? "linkbtn on" : "linkbtn"}
          aria-pressed={rich}
          title={rich ? "Show the file as text" : "Show the file formatted"}
          onClick={() => {
            const next = !rich;
            setRich(next);
            localStorage.setItem("hulahoop.wf-editor", next ? "rich" : "source");
          }}
        >
          {rich ? "Formatted" : "Source"}
        </button>
        {dirty ? <span className="chip warn">Unsaved</span> : null}
        {dirty ? (
          <button
            className="linkbtn"
            onClick={() => {
              setSource(doc?.source ?? "");
              setNote("");
            }}
          >
            Revert
          </button>
        ) : null}
        {undo.current.length > 0 ? (
          <button
            className="linkbtn"
            onClick={() => {
              const previous = undo.current[undo.current.length - 1];
              undo.current = undo.current.slice(0, -1);
              setSource(previous);
            }}
          >
            Undo edit
          </button>
        ) : null}
      </div>
      <div className="wf-edit">
        {rich ? (
          <WorkflowText
            value={source}
            onChange={(markdown) => change(markdown)}
            minHeight={480}
            ariaLabel="WORKFLOWS.md"
            placeholder={"# Workflows\n\n## Backlog\nUsers: human\nNext: To do - an issue is ready"}
          />
        ) : (
        <textarea
          ref={area}
          className="textarea mono"
          spellCheck={false}
          value={source}
          onChange={(event) => {
            change(event.target.value);
            trackMention(event.target.value, event.target.selectionStart ?? 0);
          }}
          onKeyDown={(event) => {
            if (!mention || candidates.length === 0) return;
            if (event.key === "ArrowDown") {
              event.preventDefault();
              setMention({ ...mention, index: (mention.index + 1) % candidates.length });
            } else if (event.key === "ArrowUp") {
              event.preventDefault();
              setMention({
                ...mention,
                index: (mention.index - 1 + candidates.length) % candidates.length,
              });
            } else if (event.key === "Enter" || event.key === "Tab") {
              event.preventDefault();
              pick(candidates[mention.index] ?? candidates[0]);
            } else if (event.key === "Escape") {
              setMention(null);
            }
          }}
          onBlur={() => window.setTimeout(() => setMention(null), 120)}
          aria-label="WORKFLOWS.md contents"
        />
        )}
        {!rich && mention && candidates.length > 0 ? (
          <ul
            className={mention.above ? "wf-at above" : "wf-at"}
            style={{ left: mention.x, top: mention.above ? mention.y : mention.y + 20 }}
            role="listbox"
          >
            {candidates.map((name, index) => (
              <li key={name}>
                <button
                  type="button"
                  role="option"
                  aria-selected={index === mention.index}
                  className={index === mention.index ? "on" : undefined}
                  onMouseDown={(event) => event.preventDefault()}
                  onClick={() => pick(name)}
                >
                  <Icon name="bot" /> {name}
                </button>
              </li>
            ))}
          </ul>
        ) : null}
      </div>
    </section>
  );
}
