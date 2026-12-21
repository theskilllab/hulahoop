import { describe, expect, it } from "vitest";
import type { Comment, Issue } from "./api";
import { answerText, commentRoles, openCardComment, underTheirComments } from "./questionAnswer";

const comment = (over: Partial<Comment> & { id: string }): Comment => ({
  author: "you",
  authorType: "human",
  body: "A note.",
  pinned: false,
  createdAt: "2026-03-01T10:00:00Z",
  answersCommentId: null,
  ...over,
});

const question = comment({ id: "q1", author: "Developer", authorType: "agent", body: "Tabs or spaces?", pinned: true, createdAt: "2026-03-01T10:00:00Z" });
const reason = comment({ id: "s1", author: "server", authorType: "server", body: "The runner lost its host.", pinned: true, createdAt: "2026-03-01T10:00:00Z" });
const answer = comment({ id: "a1", body: 'Answer to "Tabs or spaces?":\n\nSpaces, four of them.', createdAt: "2026-03-01T11:00:00Z", answersCommentId: "q1" });

type Thread = Pick<Issue, "status" | "pinnedCommentId" | "comments">;
const thread = (comments: Comment[], over: Partial<Thread> = {}): Thread => ({
  status: "in_progress",
  pinnedCommentId: null,
  comments,
  ...over,
});

describe("commentRoles", () => {
  it("calls a pinned agent comment a question, open while the task is blocked on it", () => {
    const roles = commentRoles(thread([question], { status: "blocked", pinnedCommentId: "q1" }));
    expect(roles.get("q1")).toEqual({ kind: "question", state: "open", answerId: null });
  });

  it("calls a pinned server comment a reason, open while the task is blocked on it", () => {
    const roles = commentRoles(thread([reason], { status: "blocked", pinnedCommentId: "s1" }));
    expect(roles.get("s1")).toEqual({ kind: "reason", state: "open", answerId: null });
  });

  it("marks a question answered by the comment that links to it, and that comment the answer", () => {
    const roles = commentRoles(thread([answer, question]));
    expect(roles.get("q1")).toEqual({ kind: "question", state: "answered", answerId: "a1" });
    expect(roles.get("a1")).toEqual({ kind: "answer", question });
  });

  it("marks a reason answered by the resume that links to it", () => {
    const resume = comment({ id: "a2", body: "Try again.", createdAt: "2026-03-01T11:00:00Z", answersCommentId: "s1" });
    const roles = commentRoles(thread([resume, reason]));
    expect(roles.get("s1")).toEqual({ kind: "reason", state: "answered", answerId: "a2" });
    expect(roles.get("a2")).toEqual({ kind: "answer", question: reason });
  });

  it("keeps the answered state after the task resumed and the pin is still set", () => {
    const roles = commentRoles(thread([answer, question], { status: "in_progress", pinnedCommentId: "q1" }));
    expect(roles.get("q1")).toMatchObject({ kind: "question", state: "answered" });
  });

  it("does not call a question open when the pin is left on a task that is no longer blocked", () => {
    const roles = commentRoles(thread([question], { status: "in_progress", pinnedCommentId: "q1" }));
    expect(roles.get("q1")).toEqual({ kind: "question", state: "closed", answerId: null });
  });

  it("does not call a question open when the blocked task is pinned on another comment", () => {
    const later = comment({ id: "q2", author: "Developer", authorType: "agent", body: "And the indent width?", pinned: true, createdAt: "2026-03-02T10:00:00Z" });
    const roles = commentRoles(thread([later, question], { status: "blocked", pinnedCommentId: "q2" }));
    expect(roles.get("q1")).toMatchObject({ state: "closed" });
    expect(roles.get("q2")).toMatchObject({ state: "open" });
  });

  it("points an answered question at its oldest answer", () => {
    const second = comment({ id: "a3", body: "Spaces, really.", createdAt: "2026-03-01T12:00:00Z", answersCommentId: "q1" });
    const roles = commentRoles(thread([second, answer, question]));
    expect(roles.get("q1")).toMatchObject({ state: "answered", answerId: "a1" });
  });

  it("treats an answer whose question is not in the thread as an ordinary comment", () => {
    const orphan = comment({ id: "a4", body: "Spaces.", answersCommentId: "gone" });
    expect(commentRoles(thread([orphan])).get("a4")).toEqual({ kind: "plain" });
  });

  it("treats a later comment by the same person, and unpinned agent and server comments, as plain", () => {
    const later = comment({ id: "c2", body: "Thanks for asking.", createdAt: "2026-03-01T12:00:00Z" });
    const summary = comment({ id: "c3", author: "Developer", authorType: "agent", body: "Done." });
    const note = comment({ id: "c4", author: "server", authorType: "server", body: "Moved to Review." });
    const roles = commentRoles(thread([later, answer, question, summary, note]));
    for (const id of ["c2", "c3", "c4"]) expect(roles.get(id), id).toEqual({ kind: "plain" });
  });

  it("does not take a pinned human comment for a question", () => {
    const pinnedHuman = comment({ id: "h1", pinned: true });
    expect(commentRoles(thread([pinnedHuman])).get("h1")).toEqual({ kind: "plain" });
  });
});

describe("answerText", () => {
  it("drops the quoted question the server stores in front of the answer", () => {
    expect(answerText(answer, question)).toBe("Spaces, four of them.");
  });

  it("returns the whole body when it does not start with that question's prefix", () => {
    const plain = comment({ id: "a5", body: "Spaces, four of them.", answersCommentId: "q1" });
    expect(answerText(plain, question)).toBe("Spaces, four of them.");
    const other = comment({ id: "a6", body: 'Answer to "Something else?":\n\nYes.', answersCommentId: "q1" });
    expect(answerText(other, question)).toBe('Answer to "Something else?":\n\nYes.');
  });
});

describe("the reply role", () => {
  const asked = comment({ id: "p1", body: "Use ISO dates.", createdAt: "2026-03-01T10:00:00Z" });
  const reply = comment({ id: "r1", author: "Developer", authorType: "agent", body: "ISO dates it is; the export first.", createdAt: "2026-03-01T10:01:00Z", repliesToCommentId: "p1" });

  it("calls a comment that replies to a comment of the task a reply to it", () => {
    const roles = commentRoles(thread([reply, asked]));
    expect(roles.get("r1")).toEqual({ kind: "reply", to: asked });
    expect(roles.get("p1")).toEqual({ kind: "plain" });
  });

  it("gives the reply role before the answer role", () => {
    const both = comment({ id: "r2", author: "Developer", authorType: "agent", body: "On it.", repliesToCommentId: "a1", answersCommentId: "q1" });
    expect(commentRoles(thread([both, answer, question])).get("r2")).toEqual({ kind: "reply", to: answer });
  });

  it("keeps the answer the reply answers an answer, and its question answered", () => {
    const toAnswer = comment({ id: "r3", author: "Developer", authorType: "agent", body: "Spaces it is.", createdAt: "2026-03-01T11:01:00Z", repliesToCommentId: "a1" });
    const roles = commentRoles(thread([toAnswer, answer, question]));
    expect(roles.get("a1")).toEqual({ kind: "answer", question });
    expect(roles.get("q1")).toEqual({ kind: "question", state: "answered", answerId: "a1" });
  });

  it("treats a reply to a comment that is not the task's as plain", () => {
    const orphan = comment({ id: "r4", author: "Developer", authorType: "agent", body: "On it.", repliesToCommentId: "gone" });
    expect(commentRoles(thread([orphan])).get("r4")).toEqual({ kind: "plain" });
  });
});

describe("underTheirComments", () => {
  type Entry = { key: string; comment?: Comment };
  const of = (c: Comment): Entry => ({ key: c.id, comment: c });
  const keys = (entries: Entry[]) => entries.map((entry) => entry.key);
  const asked = comment({ id: "p1", body: "Use ISO dates.", createdAt: "2026-03-01T10:00:00Z" });
  const reply = comment({ id: "r1", author: "Developer", authorType: "agent", body: "ISO dates it is.", createdAt: "2026-03-01T10:01:00Z", repliesToCommentId: "p1" });
  const later = comment({ id: "c2", body: "Also the header.", createdAt: "2026-03-01T10:02:00Z" });
  const run: Entry = { key: "run:1" };

  it("moves a reply to directly after the comment it answers, in the newest-first list", () => {
    const entries = [of(later), of(reply), run, of(asked)];
    expect(keys(underTheirComments(entries))).toEqual(["c2", "run:1", "p1", "r1"]);
  });

  it("keeps several replies to one comment in their order", () => {
    const second = comment({ id: "r2", author: "Reviewer", authorType: "agent", body: "Reviewing the dates.", createdAt: "2026-03-01T10:03:00Z", repliesToCommentId: "p1" });
    const entries = [of(second), of(later), of(reply), of(asked)];
    expect(keys(underTheirComments(entries))).toEqual(["c2", "p1", "r2", "r1"]);
  });

  it("leaves a reply whose comment is not in the list where it is, and everything else in place", () => {
    const orphan = comment({ id: "r5", author: "Developer", authorType: "agent", body: "On it.", repliesToCommentId: "gone" });
    const entries = [of(later), of(orphan), run, of(asked)];
    expect(keys(underTheirComments(entries))).toEqual(["c2", "r5", "run:1", "p1"]);
  });

  it("does not change the list it is given", () => {
    const entries = [of(reply), of(asked)];
    underTheirComments(entries);
    expect(keys(entries)).toEqual(["r1", "p1"]);
  });
});

describe("openCardComment", () => {
  type Card = Pick<Issue, "status" | "pinnedCommentId" | "comments" | "waitsOnSubTasks">;
  const card = (over: Partial<Card>): Card => ({ status: "blocked", pinnedCommentId: "q1", comments: [answer, question], waitsOnSubTasks: false, ...over });

  it("is the pinned comment while the task is blocked on it", () => {
    expect(openCardComment(card({}))).toBe(question);
    expect(openCardComment(card({ pinnedCommentId: "s1", comments: [reason] }))).toBe(reason);
  });

  it("is nothing once the task is no longer blocked, though the pin stays", () => {
    expect(openCardComment(card({ status: "in_progress" }))).toBeNull();
  });

  it("is nothing on a blocked task without a pin", () => {
    expect(openCardComment(card({ pinnedCommentId: null }))).toBeNull();
  });

  it("is nothing on a parent that waits on its sub-tasks", () => {
    expect(openCardComment(card({ waitsOnSubTasks: true }))).toBeNull();
  });

  it("is nothing when the pin names a comment the task does not hold", () => {
    expect(openCardComment(card({ pinnedCommentId: "gone" }))).toBeNull();
  });
});
