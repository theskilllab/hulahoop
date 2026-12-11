// Contract (HUL-135): the task screen needs no change, because a person's
// answer to Lumi's (unpinned) question is drawn as an answer by `commentRoles`.
import { describe, expect, it } from "vitest";
import type { Comment } from "./api";
import { commentRoles } from "./questionAnswer";

const lumiQuestion: Comment = {
  id: "c-lumi",
  author: "Lumi",
  authorType: "server",
  body: "Should the export include archived tasks?",
  pinned: false,
  createdAt: "2026-12-07T10:00:00Z",
  answersCommentId: null,
};
const answer: Comment = {
  id: "c-answer",
  author: "you",
  authorType: "human",
  body: "Yes, all of them.",
  pinned: false,
  createdAt: "2026-12-07T11:00:00Z",
  answersCommentId: "c-lumi",
};

describe("commentRoles: an answer to Lumi", () => {
  it("calls the person's reply an answer to Lumi's question", () => {
    const roles = commentRoles({ status: "todo", pinnedCommentId: null, comments: [lumiQuestion, answer] });
    expect(roles.get("c-answer")).toEqual({ kind: "answer", question: lumiQuestion });
  });
});
