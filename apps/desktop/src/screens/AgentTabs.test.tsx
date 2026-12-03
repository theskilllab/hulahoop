import { render, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

const longPath = "apps/desktop/src/components/some/deeply/nested/folder/with/a/very/long/file-name.tsx";
const patch = `diff --git a/${longPath} b/${longPath}
--- a/${longPath}
+++ b/${longPath}
@@ -1,1 +1,1 @@
-old
+new
`;

vi.mock("../ws", async (importOriginal) => ({
  ...(await importOriginal<typeof import("../ws")>()),
  useRunDiff: () => ({ patch, live: false, updatedAt: null, error: null, reconnecting: false }),
}));

import type { RecentRun } from "../api";
import { DiffTab } from "./AgentTabs";

describe("Live diff file list", () => {
  it("shows a long path whole, for the list to scroll, instead of cutting it with an ellipsis", () => {
    render(<DiffTab run={{ id: "r1" } as RecentRun} blocked={false} agentName="Dev" />);
    const list = screen.getByRole("list", { name: "Changed files" });
    const path = within(list).getByText(longPath);
    expect(path.classList.contains("truncate")).toBe(false);
  });
});
