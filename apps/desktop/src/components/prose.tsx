import { deferred } from "./deferred";

// Everything that needs TipTap, ProseMirror or markdown-it is reached through
// here, so that code loads after the first screen instead of with it. Each
// placeholder has its real component's root shape, so the layout does not jump.

/** The rich text editor, loaded lazily. */
export const RichText = deferred(
  () => import("../RichText"),
  // 120 repeats RichText's own default `minHeight`.
  (props) => <div className="richtext" style={{ minHeight: props.minHeight ?? 120 }} />,
);

/** The workflow's editor, with metadata lines, loaded lazily. */
export const WorkflowText = deferred(
  () => import("./WorkflowText"),
  (props) => <div className="richtext" style={{ minHeight: props.minHeight ?? 120 }} />,
);

/** The comment composer with @mentions, loaded lazily. */
export const MentionEditor = deferred(
  () => import("./MentionEditor"),
  () => null,
);

/** Read-only rendered markdown, loaded lazily. */
export const MarkdownView = deferred(
  () => import("./MarkdownView"),
  ({ value, empty, className }) =>
    !value.trim() && empty ? <>{empty}</> : <div className={`md richtext-prose ${className ?? ""}`.trim()} />,
);

/** A run's transcript, loaded lazily. */
export const Transcript = deferred(
  () => import("./Transcript"),
  () => <div className="transcript" />,
);

/** Loads every deferred prose component. Called once the first screen is up, and by the test setup. */
export function preloadProse(): Promise<unknown> {
  return Promise.all([
    RichText.preload(),
    WorkflowText.preload(),
    MentionEditor.preload(),
    MarkdownView.preload(),
    Transcript.preload(),
  ]);
}
