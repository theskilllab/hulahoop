import { useLayoutEffect, useMemo, useRef, type MouseEvent, type ReactNode } from "react";
import { useTaskLinks } from "../taskLinks";
import { paintMentions, paintTaskKeys, renderMarkdown } from "./markdown";

/**
 * Markdown, rendered read-only through the same TipTap schema the editors use,
 * so a comment or a description looks the same shown as it did written. `@Name`
 * mentions are painted as chips; pass `mentions` to paint only known names.
 * The keys of loaded tasks, such as `HUL-3`, are links that open the task.
 * `plain` is for text from outside the app, such as release notes: no chips,
 * no task links, no images, and only web links.
 */
export default function MarkdownView({
  value,
  mentions,
  className,
  empty,
  plain = false,
}: {
  /** Markdown in. */
  value: string;
  /** Names that count as mentions. Omit to paint every `@word`. */
  mentions?: string[];
  className?: string;
  /** Shown instead when the markdown is blank. */
  empty?: ReactNode;
  /** Text from outside the app: nothing in it is painted or loaded. */
  plain?: boolean;
}) {
  const ref = useRef<HTMLDivElement>(null);
  const html = useMemo(() => renderMarkdown(value), [value]);
  const mentionKey = mentions?.join("\u0000");
  const links = useTaskLinks();
  const taskKeysKey = links.keys.join("\u0000");

  useLayoutEffect(() => {
    const root = ref.current;
    if (!root) return;
    root.innerHTML = html;
    if (plain) keepToWebLinks(root);
    else paintMentions(root, mentions);
    // Task checkboxes show their state; ticking them is the editor's job.
    root.querySelectorAll<HTMLInputElement>('input[type="checkbox"]').forEach((box) => {
      box.disabled = true;
    });
    root.querySelectorAll<HTMLAnchorElement>("a[href]").forEach((link) => {
      link.target = "_blank";
      link.rel = "noopener noreferrer";
    });
    // After the loop above: a key link opens the task here, not in a browser.
    if (!plain) paintTaskKeys(root, links.keys);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [html, mentionKey, taskKeysKey, plain]);

  function openTaskKey(event: MouseEvent<HTMLDivElement>) {
    const link = (event.target as HTMLElement).closest<HTMLElement>("[data-task-key]");
    if (!link?.dataset.taskKey) return;
    event.preventDefault();
    links.open(link.dataset.taskKey);
  }

  if (!value.trim() && empty) return <>{empty}</>;
  return (
    <div ref={ref} className={`md richtext-prose ${className ?? ""}`.trim()} onClick={openTaskKey} />
  );
}

/** Removes images, which would load from anywhere, and every link that does not go to the web. */
function keepToWebLinks(root: HTMLElement): void {
  root.querySelectorAll("img").forEach((image) => image.remove());
  root.querySelectorAll<HTMLAnchorElement>("a[href]").forEach((link) => {
    if (!/^https?:\/\//i.test(link.getAttribute("href") ?? "")) link.removeAttribute("href");
  });
}
