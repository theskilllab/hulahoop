import { defineConfig } from "vitest/config";
import react from "@vitejs/plugin-react";

// Component tests run in jsdom; nothing here talks to a server.
export default defineConfig({
  plugins: [react()],
  test: {
    environment: "jsdom",
    include: ["src/**/*.test.{ts,tsx}"],
    setupFiles: ["src/test/setup.ts"],
    // Tests read these sheets as text (`?raw`) to check shared shapes and
    // layout rules; Vitest empties CSS it does not include.
    css: { include: [/styles\.css/, /phone(\.[\w-]+)?\.css/, /tablet\.css/, /components\/(SplitPane|TabBar|InboxList|Welcome|UpdateBanner|ConnectionBanner|RepoUnlink|DiagramPane|SubTasksSection|LumiActivityRow|ContextMenu|RailBadge|ProposalRow|SubTaskMarker|SubTaskBlocked|Sheet|TaskTools|SubTaskSheet|FilterPill|DiffView|ProposalPane|InboxTaskPane|LumiAskPane|ReleaseSheet|ReleaseTasks)\.css/] },
    // Every test starts with clean mocks. Vitest 4 narrowed `restoreMocks` to
    // `vi.spyOn` spies, so `mockReset` is what clears the calls and the
    // per-test implementations of the `vi.fn()` mocks, as `restoreMocks` did
    // alone up to Vitest 3.
    mockReset: true,
    restoreMocks: true,
  },
});
