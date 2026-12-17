import type { ReactNode } from "react";
import type { Comment } from "../api";
import Icon from "../Icon";
import type { AskState, CommentRole } from "../questionAnswer";
import { Avatar, fmtWhen } from "./TaskBits";
import "./QuestionAnswer.css";

/** The roles drawn with their own look; every other comment is ordinary. */
export type QaKind = "question" | "reason" | "answer";

const STATE_LABEL: Record<"question" | "reason", Record<Exclude<AskState, "answered">, string>> = {
  question: { open: "Waiting for an answer", closed: "Closed" },
  reason: { open: "Blocked", closed: "Resumed" },
};

/**
 * Moves the reader to a comment of the thread. Does nothing when the comment
 * is not on the page, as when the Agent runs filter hides comments.
 */
export function jumpToComment(id: string) {
  const target = document.getElementById(`comment-${id}`);
  if (!target) return;
  target.scrollIntoView({ block: "center" });
  target.focus();
}

/**
 * The heading of a question, a blocked reason or an answer, shared by the
 * thread and the blocked box. `author` is who asked: for an answer, the author
 * of the question it answers. `onJump` goes to the other half of the pair.
 */
export function QaHead({ kind, author, state, when, onJump }: {
  kind: QaKind;
  author: string;
  state?: AskState;
  when?: string;
  onJump?: () => void;
}) {
  return (
    <div className="act-head qa-head">
      {kind === "answer" ? (
        <>
          <Icon name="check" />
          <span className="chip info">Answer</span>
          <button type="button" className="link" onClick={onJump}>
            {author ? `to ${author}'s question` : "to why the task stopped"}
          </button>
        </>
      ) : (
        <>
          <Icon name={kind === "question" ? "question" : "alert"} />
          <strong>{kind === "question" ? `Question from ${author}` : "Hulahoop stopped the task"}</strong>
          {state ? <StateChip kind={kind} state={state} onJump={onJump} /> : null}
        </>
      )}
      {when ? <time className="dim">{fmtWhen(when)}</time> : null}
    </div>
  );
}

function StateChip({ kind, state, onJump }: { kind: "question" | "reason"; state: AskState; onJump?: () => void }) {
  if (state === "answered") {
    return (
      <button type="button" className="chip ok" onClick={onJump}>
        Answered
      </button>
    );
  }
  const tone = state === "closed" ? "" : kind === "question" ? " warn" : " bad";
  return <span className={`chip${tone}`}>{STATE_LABEL[kind][state]}</span>;
}

/**
 * A question, blocked reason, answer or an agent's reply in the thread: its
 * own colours, its heading, and `children` as the body. It carries the
 * `comment-<id>` anchor the other half of the pair jumps to.
 */
export function QaComment({ comment, role, children }: {
  comment: Comment;
  role: Exclude<CommentRole, { kind: "plain" }>;
  children: ReactNode;
}) {
  const open = (role.kind === "question" || role.kind === "reason") && role.state === "open";
  return (
    <li className={`act qa qa-${role.kind}${open ? " qa-open" : ""}`} id={`comment-${comment.id}`} tabIndex={-1}>
      {role.kind === "reason" ? <span aria-hidden="true" /> : <Avatar name={displayName(comment)} kind={avatarKind(comment)} />}
      <div className="act-main">
        <QaPairHead comment={comment} role={role} />
        {children}
      </div>
    </li>
  );
}

function QaPairHead({ comment, role }: { comment: Comment; role: Exclude<CommentRole, { kind: "plain" }> }) {
  if (role.kind === "reply") {
    return (
      <div className="act-head">
        <strong>{comment.author} replied</strong>
        <time className="dim">{fmtWhen(comment.createdAt)}</time>
      </div>
    );
  }
  if (role.kind === "answer") {
    const asker = role.question.authorType === "agent" ? role.question.author : "";
    return <QaHead kind="answer" author={asker} when={comment.createdAt} onJump={() => jumpToComment(role.question.id)} />;
  }
  const answerId = role.answerId;
  return (
    <QaHead
      kind={role.kind}
      author={comment.author}
      state={role.state}
      when={comment.createdAt}
      onJump={answerId ? () => jumpToComment(answerId) : undefined}
    />
  );
}

function displayName(comment: Comment): string {
  return comment.authorType === "human" && comment.author === "you" ? "You" : comment.author;
}

function avatarKind(comment: Comment): "agent" | "human" {
  return comment.authorType === "agent" ? "agent" : "human";
}
