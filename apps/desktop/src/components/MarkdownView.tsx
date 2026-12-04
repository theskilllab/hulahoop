import { useLayoutEffect, useMemo, useRef, type MouseEvent, type ReactNode } from "react";
import { paintMentions, paintTaskKeys, renderMarkdown } from "./markdown";

/**
 * Markdown, rendered read-only through the same TipTap schema the editors use,
 * so a comment or a description looks the same shown as it did written. `@Name`
 * mentions are painted as chips; pass `mentions` to paint only known names.
 * Pass `taskKeys` to turn those keys into links that call `onTaskKey`.
 */
export default function MarkdownView({
  value,
  mentions,
  className,
  empty,
  taskKeys,
  onTaskKey,
}: {
  /** Markdown in. */
  value: string;
  /** Names that count as mentions. Omit to paint every `@word`. */
  mentions?: string[];
  className?: string;
  /** Shown instead when the markdown is blank. */
  empty?: ReactNode;
  /** Task keys to link. Omit to link none. */
  taskKeys?: string[];
  /** Opens the task a key link names. */
  onTaskKey?: (key: string) => void;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const html = useMemo(() => renderMarkdown(value), [value]);
  const mentionKey = mentions?.join("\u0000");
  const taskKeysKey = taskKeys?.join("\u0000");

  useLayoutEffect(() => {
    const root = ref.current;
    if (!root) return;
    root.innerHTML = html;
    paintMentions(root, mentions);
    // Task checkboxes show their state; ticking them is the editor's job.
    root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]').forEach((box) => {
      box.disabled = true;
    });
    root.querySelectorAll<HTMLAnchorElement>("a[href]").forEach((link) => {
      link.target = "_blank";
      link.rel = "noopener noreferrer";
    });
    // After the loop above: a key link opens the task here, not in a browser.
    if (taskKeys) paintTaskKeys(root, taskKeys);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [html, mentionKey, taskKeysKey]);

  function openTaskKey(event: MouseEvent<HTMLDivElement>) {
    const link = (event.target as HTMLElement).closest<HTMLElement>("[data-task-key]");
    if (!link?.dataset.taskKey) return;
    event.preventDefault();
    onTaskKey?.(link.dataset.taskKey);
  }

  if (!value.trim() && empty) return <>{empty}</>;
  return (
    <div
      ref={ref}
      className={`md richtext-prose ${className ?? ""}`.trim()}
      onClick={taskKeys ? openTaskKey : undefined}
    />
  );
}
