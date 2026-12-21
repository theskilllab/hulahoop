import { useId, useLayoutEffect, useMemo, useRef, useState } from "react";
import { gql, type Agent, type Comment, type Issue, type Run } from "../api";
import type { LumiAction } from "../lumiApi";
import { shownRuns, taskOfRun, useRollMode } from "../effortRoll";
import { answerText, commentRoles, openCardComment, underTheirComments, type CommentRole } from "../questionAnswer";
import { sendComment } from "../commentResumeApi";
import { sendOnIssue } from "../sendOnApi";
import { useSplitProposal } from "../splitApi";
import { useStoppedTurn } from "../turnApi";
import AnswerActions from "./AnswerActions";
import ComposerFoot from "./ComposerFoot";
import EffortRoll from "./EffortRoll";
import LumiActivityRow from "./LumiActivityRow";
import type { MentionCandidate } from "./MentionEditor";
import { MarkdownView, MentionEditor } from "./prose";
import { Stat } from "./PullRequestChips";
import { QaComment, QaHead } from "./QuestionAnswer";
import { readingLine } from "./runReading";
import Seg from "./Seg";
import SplitCard from "./SplitCard";
import StoppedTurnCard from "./StoppedTurnCard";
import { Avatar, RunStatusChip, fmtDuration, fmtTokens, fmtUsd, fmtWhen, isLiveRun, plural } from "./TaskBits";
import WaitingOnSubTasks from "./WaitingOnSubTasks";

function commentKind(comment: Comment): "agent" | "lumi" | "server" | "human" {
  if (comment.authorType === "agent") return "agent";
  if (comment.authorType === "server") return comment.author === "Lumi" ? "lumi" : "server";
  return "human";
}

const CHIP: Record<string, string | null> = { agent: "agent", lumi: "assistant", server: "server", human: null };

/// A long comment shows its first lines; `.cm-clamp` in styles.css sets the
/// same numbers (6 lines of 1.55) as its `max-height`.
const CLAMP_LINES = 6;
const CLAMP_LINE_HEIGHT = 1.55;

/**
 * A comment body cut to its first few lines, with a Show more / Show less
 * toggle that appears only when the text is actually longer than that. It
 * measures again whenever the column or the content changes size, including
 * when MarkdownView swaps its root element. With `clamp` off (a pinned
 * question) the whole text always shows.
 */
function ClampedMarkdown({ value, mentions, clamp = true }: { value: string; mentions: string[]; clamp?: boolean }) {
  const box = useRef<HTMLDivElement>(null);
  const id = useId();
  const [open, setOpen] = useState(false);
  const [overflows, setOverflows] = useState(false);

  useLayoutEffect(() => {
    const el = box.current;
    if (!el || !clamp) {
      setOverflows(false);
      return;
    }
    const measure = () => {
      const limit = parseFloat(getComputedStyle(el).fontSize) * CLAMP_LINE_HEIGHT * CLAMP_LINES;
      setOverflows(el.scrollHeight > limit + 1);
    };
    // The box itself stops growing once clamped, so its content's root is
    // watched too, and watched afresh whenever that root is replaced.
    const resize = new ResizeObserver(measure);
    let root: Element | null = null;
    const attach = () => {
      if (el.firstElementChild === root) return;
      if (root) resize.unobserve(root);
      root = el.firstElementChild;
      if (root) resize.observe(root);
      measure();
    };
    resize.observe(el);
    attach();
    measure();
    const swaps = new MutationObserver(attach);
    swaps.observe(el, { childList: true });
    return () => {
      resize.disconnect();
      swaps.disconnect();
    };
  }, [value, clamp]);

  const clamped = overflows && !open;
  return (
    <>
      <div
        ref={box}
        id={id}
        className={`cm-clamp${clamped ? " clamped" : ""}`}
        // A link tabbed to in the hidden part opens the text, so keyboard
        // focus never lands somewhere out of sight.
        onFocus={clamped ? (event) => event.target.matches(":focus-visible") && setOpen(true) : undefined}
      >
        <MarkdownView className="cm-body" value={value} mentions={mentions} />
      </div>
      {overflows ? (
        <button
          type="button"
          className="cm-more"
          aria-expanded={open}
          aria-controls={id}
          onClick={() => setOpen((shown) => !shown)}
        >
          {open ? "Show less" : "Show more"}
        </button>
      ) : null}
    </>
  );
}

export function CommentItem({ comment, mentions, role }: { comment: Comment; mentions: string[]; role?: CommentRole }) {
  if (role && role.kind !== "plain") {
    const value = role.kind === "answer" ? answerText(comment, role.question) : comment.body;
    return (
      <QaComment comment={comment} role={role}>
        <ClampedMarkdown value={value} mentions={mentions} clamp={role.kind === "answer"} />
      </QaComment>
    );
  }
  const kind = commentKind(comment);
  const name = kind === "human" ? (comment.author === "you" ? "You" : comment.author) : comment.author;
  if (kind === "server") {
    return (
      <li className="act cm-note">
        <MarkdownView value={comment.body} mentions={mentions} />
        <time className="dim">{fmtWhen(comment.createdAt)}</time>
      </li>
    );
  }
  return (
    <li className="act" id={`comment-${comment.id}`}>
      <Avatar name={name} kind={kind} />
      <div className="act-main">
        <div className="act-head">
          <strong>{name}</strong>
          {CHIP[kind] ? <span className="chip">{CHIP[kind]}</span> : null}
          <time className="dim">{fmtWhen(comment.createdAt)}</time>
        </div>
        <ClampedMarkdown value={comment.body} mentions={mentions} />
      </div>
    </li>
  );
}

export function RunCard({
  run,
  agentName,
  showSummary = true,
  onOpenTranscript,
  onRunAgain,
  task,
}: {
  run: Run;
  agentName: string;
  /** Off when the agent posted the summary as its own comment, so it shows once. */
  showSummary?: boolean;
  onOpenTranscript: (run: Run) => void;
  /** Set on the task's newest run when it ended without finishing and nothing else runs. */
  onRunAgain?: () => void;
  /** Set on a sub-task's run shown in its parent: the sub-task it belongs to. */
  task?: { key: string; title: string; onOpen: () => void };
}) {
  const live = isLiveRun(run.status);
  // The server stores the reported model with its provider, so this is the
  // name Cost control counts it under.
  const model = run.actualModel || run.model;
  // The reason is the first line; what follows is the agent's last output.
  const [reason, ...output] = (run.error ?? "").split("\n");
  const tail = output.join("\n").trim();
  const meta = [
    model || null,
    run.modelTurns ? plural(run.modelTurns, "turn") : null,
    run.toolCalls ? plural(run.toolCalls, "tool call") : null,
    fmtDuration(run.startedAt, run.finishedAt),
    run.tokensIn + run.tokensOut ? `${fmtTokens(run.tokensIn + run.tokensOut)} tokens` : null,
    run.apiEquivalentUsd ? `${fmtUsd(run.apiEquivalentUsd)} at API rates` : null,
    run.credentialSource ? `Credential: ${run.credentialSource}` : null,
    // Shown only for a reading Hulahoop acted on: who read the turn, and how surely.
    readingLine(run.decisions),
  ].filter(Boolean);
  const sized = typeof run.additions === "number" && typeof run.deletions === "number";
  return (
    <li className={`act run-card${live ? " live" : ""}`} id={`run-${run.id}`}>
      <Avatar name={agentName} kind="agent" />
      <div className="act-main">
        <div className="act-head">
          <strong>{agentName}</strong>
          <span className="dim">· run {run.attempt} · {fmtWhen(run.startedAt ?? run.createdAt)}</span>
          {task ? (
            <button type="button" className="linkbtn mono" title={task.title} onClick={task.onOpen}>
              {task.key}
            </button>
          ) : null}
          <RunStatusChip status={run.status} />
        </div>
        {run.sandbox === "off" ? <p className="run-wait">Ran without the agent sandbox</p> : null}
        {showSummary && run.summary ? <ClampedMarkdown value={run.summary} mentions={[]} /> : null}
        {run.error && (run.status === "failed" || run.status === "timed_out") ? (
          <p className="run-why">
            {run.failureCategory ? <strong>{run.failureCategory.replace(/_/g, " ")}: </strong> : null}
            {reason}
          </p>
        ) : null}
        {tail && (run.status === "failed" || run.status === "timed_out") ? (
          <details className="run-tail">
            <summary>Last output</summary>
            <pre>{tail}</pre>
          </details>
        ) : null}
        {sized || meta.length ? (
          <p className="run-meta">
            {sized ? <Stat additions={run.additions as number} deletions={run.deletions as number} /> : null}
            {sized && meta.length ? " · " : null}
            {meta.join(" · ")}
          </p>
        ) : null}
        <div className="row">
          <button type="button" className="secondary small-btn" onClick={() => onOpenTranscript(run)}>
            {live ? (
              <>
                <span className="pulse" aria-hidden="true" /> Follow live
              </>
            ) : (
              "Open transcript"
            )}
          </button>
          {onRunAgain ? (
            <button type="button" className="secondary small-btn" onClick={onRunAgain}>
              Run {agentName} again
            </button>
          ) : null}
          {run.prNumber && run.prUrl ? (
            <a className="chip info" href={run.prUrl} target="_blank" rel="noreferrer">
              PR #{run.prNumber}
            </a>
          ) : null}
        </div>
      </div>
    </li>
  );
}

/**
 * Why a blocked task is blocked, and the way out. An agent's question gets an
 * answer box. When Hulahoop stopped the task, or a person blocked it without a
 * word, nothing was asked: the reason is shown with one Resume button, and a
 * person who wants to steer the next turn comments first.
 */
export function BlockedQuestion({ issue, question, onChanged, onError }: {
  issue: Pick<Issue, "id" | "blockedBy" | "sendOn">;
  question: Comment | null;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const [answer, setAnswer] = useState("");
  const [busy, setBusy] = useState(false);
  const asked = question?.authorType === "agent";
  const split = useSplitProposal(issue.id, asked && question ? question.id : null);
  const stopped = useStoppedTurn(issue.id, question?.authorType === "server" ? question.id : null);
  async function resume(sendOn = false) {
    if (asked && !answer.trim()) return;
    setBusy(true);
    try {
      if (sendOn) await sendOnIssue(issue.id, answer.trim());
      else await gql(`mutation ($id: UUID!, $answer: String!) { resumeIssue(issueId: $id, answer: $answer) { id } }`, { id: issue.id, answer: asked ? answer.trim() : "" });
      setAnswer("");
      await onChanged();
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setBusy(false);
    }
  }
  if (split && question) {
    return <SplitCard issueId={issue.id} question={question} proposal={split} onChanged={onChanged} onError={onError} />;
  }
  if (stopped && question) {
    return <StoppedTurnCard issueId={issue.id} note={question} stopped={stopped} onChanged={onChanged} onError={onError} />;
  }
  return (
    <div
      className={`blocked-q qa ${asked ? "qa-question" : "qa-reason"}`}
      role="region"
      aria-label={asked ? "Question from the agent" : "Why the task is blocked"}
    >
      {question ? (
        <QaHead kind={asked ? "question" : "reason"} author={question.author} state="open" />
      ) : (
        <div className="act-head">
          <span className="chip bad">Blocked</span>
          <strong>This task is blocked</strong>
        </div>
      )}
      {question ? <MarkdownView className="cm-body" value={question.body} /> : issue.blockedBy ? <p>{issue.blockedBy}</p> : null}
      {asked ? (
        <textarea
          rows={3}
          value={answer}
          aria-label="Your answer"
          placeholder="Answer, and the agent picks the task back up."
          onChange={(event) => setAnswer(event.target.value)}
          onKeyDown={(event) => {
            if (event.key === "Enter" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              void resume();
            }
          }}
        />
      ) : (
        <p className="dim blocked-hint">Resuming sends the task back to where it was, with a fresh count of turns. To steer the next turn, comment first.</p>
      )}
      {asked ? (
        <AnswerActions offer={issue.sendOn} disabled={busy || !answer.trim()} onResume={() => void resume()} onSendOn={() => void resume(true)} />
      ) : (
        <div className="row end">
          <button type="button" className="primary" disabled={busy} onClick={() => void resume()}>
            Resume
          </button>
        </div>
      )}
    </div>
  );
}

type Filter = "all" | "comments" | "runs";

/**
 * The task's activity: the effort strip, a composer that can `@` agents and
 * Lumi, and one newest-first stream of comments and run cards.
 */
export default function Activity({
  issue,
  agents,
  draft,
  onDraft,
  onOpenTranscript,
  onOpenTask,
  onChanged,
  onError,
}: {
  issue: Issue;
  agents: Agent[];
  /** The unsent comment; the task screen keeps it per task. */
  draft: string;
  onDraft: (update: (current: string) => string) => void;
  onOpenTranscript: (run: Run) => void;
  /** Opens another task in the panel: a sub-task from its row or its run. */
  onOpenTask: (id: string) => void;
  onChanged: () => void | Promise<void>;
  onError: (message: string) => void;
}) {
  const [filter, setFilter] = useState<Filter>("all");
  const [mode, setMode] = useRollMode(issue.id);
  const runs = useMemo(() => shownRuns(issue, mode), [issue, mode]);
  const [sending, setSending] = useState(false);

  const agentName = useMemo(() => new Map(agents.map((agent) => [agent.id, agent.name])), [agents]);
  const candidates: MentionCandidate[] = useMemo(
    () => [
      ...agents.map((agent) => ({ id: agent.id, name: agent.name, kind: "agent" as const })),
      { id: "lumi", name: "Lumi", kind: "lumi" as const },
    ],
    [agents],
  );
  const mentionNames = useMemo(() => candidates.map((entry) => entry.name), [candidates]);

  const question = issue.comments.find((comment) => comment.id === issue.pinnedCommentId) ?? null;
  const shown = openCardComment(issue);
  const roles = useMemo(() => commentRoles(issue), [issue]);
  const entries = useMemo(() => {
    const list: { at: string; comment?: Comment; run?: Run; lumi?: LumiAction }[] = [];
    if (filter !== "runs") for (const comment of issue.comments) if (comment.id !== shown?.id) list.push({ at: comment.createdAt, comment });
    if (filter !== "runs") for (const action of issue.lumiActions ?? []) list.push({ at: action.createdAt, lumi: action });
    if (filter !== "comments") for (const run of runs) list.push({ at: run.startedAt ?? run.createdAt ?? "", run });
    return underTheirComments(list.sort((a, b) => b.at.localeCompare(a.at)));
  }, [issue.comments, issue.lumiActions, runs, filter, shown?.id]);
  // Runs whose summary the agent also posted as a comment: the comment carries
  // the text — the run card only the run. A pinned question or a server note
  // from the run is not its summary.
  const commented = useMemo(
    () =>
      new Set(
        issue.comments.flatMap((comment) =>
          comment.runId && comment.authorType === "agent" && !comment.pinned && !comment.repliesToCommentId ? [comment.runId] : [],
        ),
      ),
    [issue.comments],
  );

  // Only the task's newest run can be run again, and only when it ended without
  // finishing, nothing else is running and the run limit still has room.
  const [starting, setStarting] = useState(false);
  const rerunnable = useMemo(() => {
    // A blocked task is resumed, which runs the failed agent again.
    if (issue.status === "done" || issue.status === "cancelled" || issue.status === "blocked") return null;
    if (issue.runs.some((run) => isLiveRun(run.status))) return null;
    if (issue.runLimit !== undefined && (issue.runsSinceCap ?? 0) >= issue.runLimit) return null;
    const newest = issue.runs.reduce<Run | null>(
      (best, run) => (!best || (run.createdAt ?? "") > (best.createdAt ?? "") ? run : best),
      null,
    );
    return newest && ["failed", "timed_out", "cancelled"].includes(newest.status) ? newest.id : null;
  }, [issue.status, issue.runs, issue.runsSinceCap, issue.runLimit]);

  function subTaskOf(run: Run) {
    const task = taskOfRun(issue, run);
    return task ? { key: task.key, title: task.title, onOpen: () => onOpenTask(task.id) } : undefined;
  }

  async function runAgain(run: Run) {
    if (starting) return;
    setStarting(true);
    try {
      await gql(
        `mutation ($issue: UUID!, $agent: UUID!, $parent: UUID) { startRun(issueId: $issue, agentId: $agent, parentRunId: $parent) { id } }`,
        { issue: issue.id, agent: run.agentId, parent: run.parentRunId ?? null },
      );
      await onChanged();
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setStarting(false);
    }
  }

  async function send(resume = false) {
    const sent = draft;
    const body = sent.trim();
    if (!body || sending) return;
    setSending(true);
    try {
      const note = await sendComment(issue.id, body, resume);
      // Only clear what was sent: text typed while the comment was on its way stays.
      onDraft((current) => (current === sent ? "" : current));
      await onChanged();
      if (note) onError(note);
    } catch (cause) {
      onError(cause instanceof Error ? cause.message : String(cause));
    } finally {
      setSending(false);
    }
  }

  return (
    <section className="tsec activity" aria-labelledby="activity-head">
      <div className="tsec-head">
        <h3 id="activity-head">
          Activity{" "}
          <span className="dim">
            · {plural(issue.comments.length - (shown ? 1 : 0), "comment")}, {plural(runs.length, "run")}
          </span>
        </h3>
        <Seg<Filter>
          small
          label="Show"
          value={filter}
          onChange={setFilter}
          options={[
            { value: "all", label: "All" },
            { value: "comments", label: "Comments" },
            { value: "runs", label: "Agent runs" },
          ]}
        />
      </div>
      <EffortRoll issue={issue} mode={mode} onMode={setMode} onOpen={onOpenTask} />
      {issue.waitsOnSubTasks ? <WaitingOnSubTasks issue={issue} onOpen={onOpenTask} /> : null}
      {issue.status === "blocked" && !issue.waitsOnSubTasks ? <BlockedQuestion issue={issue} question={shown} onChanged={onChanged} onError={onError} /> : null}
      <div className="composer">
        <MentionEditor value={draft} onChange={(value) => onDraft(() => value)} candidates={candidates} onSubmit={() => void send()} />
        <ComposerFoot blocked={issue.status === "blocked"} asked={question?.authorType === "agent" && !issue.waitsOnSubTasks} resumeOffered={!!issue.resumeOffered} disabled={sending || !draft.trim()} onSend={(resume) => void send(resume)} />
      </div>
      {entries.length ? (
        <ol className="act-list">
          {entries.map((entry) =>
            entry.comment ? (
              <CommentItem key={`c-${entry.comment.id}`} comment={entry.comment} mentions={mentionNames} role={roles.get(entry.comment.id)} />
            ) : entry.run ? (
              <RunCard
                key={`r-${entry.run.id}`}
                run={entry.run}
                agentName={agentName.get(entry.run.agentId) ?? "Agent"}
                showSummary={filter === "runs" || !commented.has(entry.run.id)}
                onOpenTranscript={onOpenTranscript}
                onRunAgain={entry.run.id === rerunnable && !starting ? () => void runAgain(entry.run!) : undefined}
                task={subTaskOf(entry.run)}
              />
            ) : entry.lumi ? (
              <LumiActivityRow key={`l-${entry.lumi.id}`} action={entry.lumi} />
            ) : null,
          )}
        </ol>
      ) : shown ? null : (
        <p className="dim small">Nothing yet. Comments and agent runs show up here, newest first.</p>
      )}
    </section>
  );
}
