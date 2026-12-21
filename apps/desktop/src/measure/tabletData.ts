/**
 * The iPad's answers over the phone's fixtures (see `overlayFixtures`): the
 * tablet's stage draws screens the phone never opens, so each of their lists
 * gets the smallest answer that draws a row, and each field only those
 * screens ask gets a valid answer. The phone's tests never see these.
 */
import type { ApiToken, Artifact, ConnectorRow, DecisionSetup, Milestone, RecentRun, Skill, WorkflowDoc } from "../api";
import type { Routine } from "../routineApi";
import type { Fixture } from "./fixtures";

const NOW = "2026-12-15T09:00:00Z";

const MILESTONE: Milestone = {
  id: "ms-1",
  projectId: "p-orchard",
  title: "Orchard import, first harvest",
  body: "Every crate from the autumn import is in the ledger.",
  status: "open",
  targetDate: "2027-01-31",
  createdAt: NOW,
};

const ARTIFACT: Artifact = {
  id: "art-1",
  projectId: "p-orchard",
  milestoneId: null,
  issueId: null,
  title: "Ledger rounding spec",
  type: "spec",
  content: "# Rounding\n\nEvery total rounds half to even.",
  files: [],
  author: "Planner",
  authorIsAgent: true,
  createdAt: NOW,
  updatedAt: NOW,
};

const SKILL: Skill = {
  id: "sk-1",
  name: "ledger-rounding",
  description: "How the ledger rounds currency totals.",
  source: "Round every currency total half to even.",
  updatedAt: NOW,
};

const ROUTINE: Routine = {
  id: "rt-1",
  name: "Evening summary",
  prompt: "Summarise what moved today.",
  schedule: "Daily at 18:00",
  timeZone: "Europe/Amsterdam",
  active: true,
  nextRunAt: NOW,
  runs: [],
};

const RUN: RecentRun = {
  id: "run-1",
  issueId: "t-3",
  agentId: "a-builder",
  status: "succeeded",
  adapter: "claude",
  model: "sonnet",
  attempt: 1,
  tokensIn: 12000,
  tokensOut: 3400,
  error: null,
  startedAt: NOW,
  finishedAt: NOW,
  headBookmark: null,
};

const CONNECTOR: ConnectorRow = {
  id: "github",
  provider: "github",
  kind: "oauth",
  group: "Code",
  name: "GitHub",
  icon: "github",
  desc: "Pull requests and checks.",
  enables: "Pull requests",
  connected: false,
  label: null,
  appId: null,
  connectedAt: null,
  harnesses: [],
  plans: [],
  plan: null,
};

const WORKFLOW: WorkflowDoc = {
  source: "# Todo\n\nAgent: Builder\n",
  updatedAt: NOW,
  errors: [],
  sections: [
    {
      status: "todo",
      title: "Todo",
      owner: "Builder",
      agent: "Builder",
      users: [],
      agents: ["Builder"],
      anyAgent: false,
      next: null,
      nexts: [],
      transitions: [],
      when: null,
      body: "",
    },
  ],
};

const DECISION_SETUP: DecisionSetup = { source: "none", active: false, sources: [] };

const API_TOKENS: ApiToken[] = [];

/** Every field the tablet's answers replace or add. */
export const TABLET_FIXTURES: Record<string, Fixture> = {
  milestones: [MILESTONE],
  artifacts: [ARTIFACT],
  skills: [SKILL],
  routines: [ROUTINE],
  recentRuns: [RUN],
  connections: [CONNECTOR],
  workflow: WORKFLOW,
  // Support data beside a screen's own rows: an empty answer is a valid one.
  preflight: [],
  skillUsage: [],
  decisionSetup: DECISION_SETUP,
  apiTokens: API_TOKENS,
  releases: [],
  // Showing a skill saves it once: RichText's `setEditable` emits an update on mount.
  updateSkill: SKILL,
};
