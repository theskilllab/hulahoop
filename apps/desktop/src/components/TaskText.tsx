import { type ReactNode, useEffect, useRef, useState } from "react";
import { MarkdownView, RichText } from "./prose";

/** The task's title, edited in place: Enter or leaving the field saves, Escape puts the old title back. */
export function TitleField({ title, onSave }: { title: string; onSave: (title: string) => void }) {
  const [draft, setDraft] = useState(title);
  const cancelled = useRef(false);
  useEffect(() => setDraft(title), [title]);
  const commit = () => {
    if (cancelled.current) {
      cancelled.current = false;
      setDraft(title);
      return;
    }
    const next = draft.replace(/\s+/g, " ").trim();
    if (!next) setDraft(title);
    else if (next !== title) onSave(next);
  };
  return (
    <h2 className="tpage-title">
      <textarea
        aria-label="Title"
        rows={1}
        value={draft}
        onChange={(event) => setDraft(event.target.value.replace(/\n/g, " "))}
        onBlur={commit}
        onKeyDown={(event) => {
          if (event.key === "Enter") {
            event.preventDefault();
            event.currentTarget.blur();
          } else if (event.key === "Escape") {
            event.preventDefault();
            event.stopPropagation();
            cancelled.current = true;
            event.currentTarget.blur();
          }
        }}
      />
    </h2>
  );
}

/** Raw HTML, which the formatted editor would turn into plain text. */
const RAW_HTML = /<\/?[A-Za-z][^>]*>/;

/**
 * The description, read as markdown and edited as formatted text or, for a body
 * the formatted editor cannot hold (raw HTML, say), as the markdown source. It
 * saves only when the text changed: opening the editor and pressing Done on an
 * agent's description writes nothing back, and a formatted edit that comes out
 * the same as the original is not a change either.
 */
export function DescriptionField({
  body,
  draft,
  onDraft,
  onSave,
  marker,
}: {
  body: string;
  /** The text being edited, or undefined when not editing. */
  draft: string | undefined;
  onDraft: (update: (current: string | undefined) => string | undefined) => void;
  onSave: (body: string) => Promise<boolean>;
  /** Shown first in the heading's tools. */
  marker?: ReactNode;
}) {
  const editing = draft !== undefined;
  const [source, setSource] = useState(() => RAW_HTML.test(body));
  const [saving, setSaving] = useState(false);
  // A source edit is saved as typed; a formatted one is compared by meaning.
  const typedSource = useRef(false);

  function start() {
    typedSource.current = false;
    setSource(RAW_HTML.test(body));
    onDraft(() => body);
  }

  async function changed(next: string): Promise<boolean> {
    if (next.trim() === body.trim()) return false;
    if (typedSource.current) return true;
    const { normalizeMarkdown } = await import("./markdown");
    return normalizeMarkdown(next) !== normalizeMarkdown(body);
  }

  async function done() {
    if (draft === undefined || saving) return;
    const next = draft;
    if (!(await changed(next))) {
      onDraft(() => undefined);
      return;
    }
    setSaving(true);
    const saved = await onSave(next);
    setSaving(false);
    // A failed save keeps the editor open with the text in it.
    if (saved) onDraft((current) => (current === next ? undefined : current));
  }

  return (
    <section className="tsec" aria-labelledby="desc-head">
      <div className="tsec-head">
        <h3 id="desc-head">Description</h3>
        <div className="tsec-tools">
          {marker}
          {editing ? (
            <button
              type="button"
              className="ghost small-btn"
              aria-pressed={source}
              title={source ? "Edit as formatted text" : "Edit the markdown as written"}
              onClick={() => setSource((was) => !was)}
            >
              Markdown source
            </button>
          ) : null}
          <button type="button" className="ghost small-btn" disabled={saving} onClick={() => (editing ? void done() : start())}>
            {editing ? (saving ? "Saving…" : "Done") : "Edit"}
          </button>
        </div>
      </div>
      {editing ? (
        <div
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              void done();
            } else if (event.key === "Escape") {
              event.preventDefault();
              event.stopPropagation();
              void done();
            }
          }}
        >
          {source ? (
            <textarea
              className="desc-source"
              aria-label="Description (markdown)"
              autoFocus
              rows={10}
              value={draft}
              onChange={(event) => {
                typedSource.current = true;
                const value = event.target.value;
                onDraft(() => value);
              }}
            />
          ) : (
            <RichText
              value={draft}
              onChange={(value) => onDraft(() => value)}
              autoFocus
              ariaLabel="Description"
              minHeight={160}
              placeholder="Describe the task. Markdown works."
            />
          )}
        </div>
      ) : (
        <MarkdownView
          className="tpage-desc"
          value={body}
          empty={<p className="dim small">No description yet. Choose Edit to add one. Markdown is supported.</p>}
        />
      )}
    </section>
  );
}
