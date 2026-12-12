import { useId, useState, type ReactNode } from "react";
import type { TranscriptEntry } from "../api";
import Icon from "../Icon";
import MarkdownView from "./MarkdownView";
import { Avatar } from "./TaskBits";

/** A prompt longer than this is shown clamped to its first lines, with "Show all". */
const PROMPT_LINES = 8;
const PROMPT_CHARS = 640;

/** One line of a tool's input, enough to tell calls apart. */
export function inputSummary(input: string | null): string {
  if (!input) return "";
  try {
    const parsed = JSON.parse(input) as unknown;
    if (parsed && typeof parsed === "object") {
      const record = parsed as Record<string, unknown>;
      const first =
        record.command ?? record.file_path ?? record.path ?? record.pattern ?? record.url ?? record.query ?? Object.values(record)[0];
      if (typeof first === "string") return first.split("\n")[0].slice(0, 160);
    }
  } catch {
    // Not JSON: show it as written.
  }
  return input.split("\n")[0].slice(0, 160);
}

/** One stdout line can yield several entries with the same `seq`, so rows key on arrival order. */
export type Keyed = TranscriptEntry & { key: number };

/** A drawn row: a plain entry, or a tool call paired with its result. */
export type Row =
  | { kind: "entry"; entry: Keyed }
  | { kind: "tool"; call: Keyed; result: Keyed | null };

/** Pair each tool call with its result, so a tool reads as one row. */
export function toRows(entries: Keyed[]): Row[] {
  const rows: Row[] = [];
  const open = new Map<string, Extract<Row, { kind: "tool" }>>();
  for (const entry of entries) {
    if (entry.kind === "tool_call") {
      const row = { kind: "tool" as const, call: entry, result: null };
      rows.push(row);
      if (entry.toolId) open.set(entry.toolId, row);
    } else if (entry.kind === "tool_result" && entry.toolId && open.has(entry.toolId)) {
      const row = open.get(entry.toolId)!;
      row.result = entry;
      open.delete(entry.toolId);
    } else {
      rows.push({ kind: "entry", entry });
    }
  }
  return rows;
}

/** The last tool call still waiting for its result, as the bar names it. */
export function runningTool(rows: Row[]): { tool: string; target: string } | null {
  for (let index = rows.length - 1; index >= 0; index--) {
    const row = rows[index];
    if (row.kind === "tool" && !row.result) {
      return { tool: row.call.tool ?? "tool", target: inputSummary(row.call.input) || row.call.text };
    }
  }
  return null;
}

/** One transcript row: the narrow icon column, then the content. */
function Entry({ className = "", icon, children }: { className?: string; icon: ReactNode; children: ReactNode }) {
  return (
    <li className={`tx-e ${className}`.trim()}>
      <span className="tx-i">{icon}</span>
      <div className="tx-c">{children}</div>
    </li>
  );
}

function toolIcon(failed: boolean, done: boolean, live: boolean) {
  if (failed) return <Icon name="alert" size={14} />;
  if (done) return <Icon name="check" size={14} />;
  if (!live) return <Icon name="question" size={14} />;
  return (
    <span className="tx-spin">
      <Icon name="refresh" size={14} />
    </span>
  );
}

function ToolRow({ call, result, live, expandAll }: { call: TranscriptEntry; result: TranscriptEntry | null; live: boolean; expandAll: boolean }) {
  const [open, setOpen] = useState<boolean | null>(null);
  const expanded = open ?? expandAll;
  const failed = Boolean(result?.isError || call.isError);
  const state = result ? (failed ? "Error" : "Done") : live ? "Running…" : "No result";
  const output = result?.output ?? result?.text ?? "";
  return (
    <Entry className={`tx-tool${failed ? " bad" : ""}`} icon={toolIcon(failed, result !== null, live)}>
      <button type="button" className="tx-tl" aria-expanded={expanded} onClick={() => setOpen(!expanded)}>
        <strong>{call.tool ?? "tool"}</strong>
        <code className="truncate">{inputSummary(call.input) || call.text}</code>
        <span className="tx-st">{state}</span>
      </button>
      {expanded && call.input ? <pre>{call.input}</pre> : null}
      {expanded && output ? <pre className="tx-out">{output}</pre> : null}
    </Entry>
  );
}

function ThinkingRow({ text, expandAll }: { text: string; expandAll: boolean }) {
  const [open, setOpen] = useState<boolean | null>(null);
  const expanded = open ?? expandAll;
  return (
    <Entry icon={<Icon name="msg" size={14} />}>
      <button type="button" className="linkbtn" aria-expanded={expanded} onClick={() => setOpen(!expanded)}>
        {expanded ? "Thinking ▾" : "Thinking ▸"}
      </button>
      {expanded ? <p className="tx-think">{text}</p> : null}
    </Entry>
  );
}

/** The prompt Hulahoop sent; long, so it opens on its own link and not on "Expand tool output". */
function PromptRow({ text, issueKey }: { text: string; issueKey: string }) {
  const id = useId();
  const [open, setOpen] = useState(false);
  const long = text.split("\n").length > PROMPT_LINES || text.length > PROMPT_CHARS;
  const clamped = long && !open;
  return (
    <Entry className="tx-user" icon={<Icon name="file" size={14} />}>
      <div className="tx-l">Task prompt · {issueKey}</div>
      <div
        id={id}
        className={`tx-prompt${clamped ? " clamped" : ""}`}
        // A link tabbed to in the hidden part opens the text, so keyboard
        // focus never lands somewhere out of sight.
        onFocus={clamped ? (event) => event.target.matches(":focus-visible") && setOpen(true) : undefined}
      >
        <MarkdownView value={text} />
      </div>
      {long ? (
        <button type="button" className="linkbtn" aria-expanded={open} aria-controls={id} onClick={() => setOpen((shown) => !shown)}>
          {open ? "Show less" : "Show all"}
        </button>
      ) : null}
    </Entry>
  );
}

function TranscriptLine({ entry, issueKey, agentName, expandAll }: { entry: TranscriptEntry; issueKey: string; agentName: string; expandAll: boolean }) {
  switch (entry.kind) {
    case "prompt":
      return <PromptRow text={entry.text} issueKey={issueKey} />;
    case "thinking":
      return <ThinkingRow text={entry.text} expandAll={expandAll} />;
    case "text":
      return (
        <Entry icon={<Avatar name={agentName} kind="agent" />}>
          <MarkdownView value={entry.text} />
        </Entry>
      );
    case "error":
      return (
        <Entry className="bad" icon={<Icon name="alert" size={14} />}>
          <div className="tx-error">{entry.text}</div>
        </Entry>
      );
    case "done":
      return (
        <Entry icon={<Icon name="check" size={14} />}>
          <span className="dim">{entry.text || "Run finished"}</span>
        </Entry>
      );
    default:
      return (
        <Entry icon={null}>
          <pre className="tx-out">{entry.output ?? entry.text}</pre>
        </Entry>
      );
  }
}

/**
 * The transcript's entries as two-column rows. `working` ends the list with
 * a "Thinking…" row, for a live run with no tool running.
 */
export default function TranscriptRows({
  rows,
  live,
  expandAll,
  issueKey,
  agentName,
  working,
}: {
  rows: Row[];
  live: boolean;
  expandAll: boolean;
  issueKey: string;
  agentName: string;
  working: boolean;
}) {
  return (
    <ol className="tx-list">
      {rows.map((row) =>
        row.kind === "tool" ? (
          <ToolRow key={row.call.key} call={row.call} result={row.result} live={live} expandAll={expandAll} />
        ) : (
          <TranscriptLine key={row.entry.key} entry={row.entry} issueKey={issueKey} agentName={agentName} expandAll={expandAll} />
        ),
      )}
      {working ? (
        <Entry className="tx-working" icon={<span className="pulse" aria-hidden="true" />}>
          <span className="dim">Thinking…</span>
        </Entry>
      ) : null}
    </ol>
  );
}
