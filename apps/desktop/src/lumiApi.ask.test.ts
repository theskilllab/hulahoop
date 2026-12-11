// Contract (HUL-135): the app answers a Lumi question with the GraphQL
// mutation `answerLumiQuestion(issueId: UUID!, answer: String!)`.
import { beforeEach, describe, expect, it, vi } from "vitest";

const api = vi.hoisted(() => ({ gql: vi.fn() }));
vi.mock("./api", async (importOriginal) => ({ ...(await importOriginal<typeof import("./api")>()), ...api }));

import * as lumiApi from "./lumiApi";

beforeEach(() => {
  api.gql.mockReset().mockResolvedValue({ answerLumiQuestion: { id: "t12" } });
});

describe("answerLumiQuestion", () => {
  it("posts the mutation with the task's id and the answer as variables", async () => {
    const answer = (lumiApi as unknown as { answerLumiQuestion: (issueId: string, answer: string) => Promise<unknown> }).answerLumiQuestion;
    expect(typeof answer).toBe("function");
    await answer("t12", "Yes, all of them.");
    const [document, variables] = api.gql.mock.calls[0];
    expect(document).toContain("answerLumiQuestion(");
    expect(document).toMatch(/issueId:\s*\$\w+/);
    expect(document).toMatch(/answer:\s*\$\w+/);
    expect(Object.values(variables as Record<string, unknown>).sort()).toEqual(["Yes, all of them.", "t12"]);
  });
});
