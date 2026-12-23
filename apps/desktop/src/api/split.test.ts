/**
 * `api.ts` is the one door to the server's API, and its code lives in
 * `src/api/` by subject. Each subject module declares its names, the door
 * re-exports every exported one by name (the server-needs collector follows
 * only named re-exports) and declares none of them itself.
 */
import { describe, expect, it } from "vitest";
import * as door from "../api";

const sources = import.meta.glob<string>(["./*.ts", "../api.ts", "!./*.test.ts"], { query: "?raw", import: "default", eager: true });
const modules = import.meta.glob<Record<string, unknown>>(["./*.ts", "!./*.test.ts"]);

interface Subject {
  values: string[];
  types: string[];
  /** Declared in the module and used only there: never exported. */
  private?: string[];
}

const SUBJECTS: Record<string, Subject> = {
  workspace: {
    values: [
      "loadWorkspace",
      "createWorkspace",
      "updateWorkspace",
      "createProject",
      "updateProject",
      "setProjectPrefix",
      "unlinkRepo",
      "loadGithubRepos",
      "loadGithubInstallations",
      "addRepo",
      "setBaseBookmark",
      "fetchRepo",
      "loadModels",
    ],
    types: ["Repo", "Agent", "ModelOption", "Project", "Workspace", "WorkspaceSnapshot", "NewRepo", "GithubRepo", "GithubPermission", "GithubInstallation"],
  },
  skills: {
    values: ["SKILL_FIELDS", "loadSkills", "createSkill", "updateSkill", "deleteSkill", "loadSkillUsage", "loadAgentSkills", "setAgentSkills", "setAgentInstructions"],
    types: ["Skill"],
  },
  workflow: {
    values: ["loadWorkflow", "saveWorkflow"],
    types: ["WorkflowSection", "WorkflowDoc"],
    private: ["WORKFLOW_FIELDS"],
  },
  lumi: {
    values: ["loadLumiMessages", "askLumi", "setWorkspaceLumi"],
    types: ["LumiSource", "LumiArtifactSource", "LumiMessage"],
    private: ["LUMI_FIELDS"],
  },
  artifacts: {
    values: [
      "deleteArtifact",
      "MILESTONE_FIELDS",
      "loadMilestones",
      "ARTIFACT_FIELDS",
      "loadArtifacts",
      "uploadArtifact",
      "addArtifactFiles",
      "PartialArtifactError",
      "createArtifact",
      "updateArtifact",
      "moveArtifact",
      "removeArtifactFile",
      "fetchArtifactBlob",
      "downloadArtifact",
    ],
    types: ["Milestone", "Artifact", "ArtifactFile"],
    private: ["toBase64"],
  },
  cost: {
    values: ["loadCostReport", "saveCostSettings", "saveCostPlan"],
    types: ["CostTotals", "CostCohort", "CostReport"],
  },
};

/** A source file by its path from `src/`; a file that does not exist fails the test that reads it. */
function read(path: string): string {
  const key = path === "api.ts" ? "../api.ts" : `./${path.slice("api/".length)}`;
  const source = sources[key];
  expect(source, `${path} exists`).toBeTypeOf("string");
  return source;
}

/** A top-level declaration of `name`, exported or not. */
function declares(source: string, name: string): boolean {
  const pattern = new RegExp(`^(export )?(declare )?(async )?(function\\*?|const|let|var|class|interface|type|enum) ${name}\\b`, "m");
  return pattern.test(source);
}

function exportsDeclared(source: string, name: string): boolean {
  return new RegExp(`^export (async )?(function|const|class|interface|type) ${name}\\b`, "m").test(source);
}

/** The names in the door's `export { … } from` (or `export type`) blocks for one module. */
function reExported(source: string, module: string, kind: "value" | "type"): string[] {
  const keyword = kind === "type" ? "export type" : "export";
  const pattern = new RegExp(`^${keyword} \\{([^}]*)\\} from "\\./api/${module}";`, "gm");
  return [...source.matchAll(pattern)].flatMap((match) =>
    match[1]
      .split(",")
      .map((name) => name.trim())
      .filter(Boolean),
  );
}

/** Lines that are neither blank nor comment, as the 500-line rule counts them. */
function countedLines(source: string): number {
  return source.split("\n").filter((line) => {
    const text = line.trim();
    return text !== "" && !text.startsWith("//") && !text.startsWith("/*") && !text.startsWith("*");
  }).length;
}

const doorSource = read("api.ts");

describe.each(Object.entries(SUBJECTS))("api/%s.ts", (module, subject) => {
  it("exists and stays within 500 counted lines", () => {
    expect(countedLines(read(`api/${module}.ts`))).toBeLessThanOrEqual(500);
  });

  it("declares and exports each of its names", () => {
    const source = read(`api/${module}.ts`);
    const missing = [...subject.values, ...subject.types].filter((name) => !exportsDeclared(source, name));
    expect(missing).toEqual([]);
  });

  it("keeps its private helpers private", () => {
    const source = read(`api/${module}.ts`);
    for (const name of subject.private ?? []) {
      expect(declares(source, name), name).toBe(true);
      expect(exportsDeclared(source, name), name).toBe(false);
    }
  });

  it("imports its siblings, not the door", () => {
    expect(read(`api/${module}.ts`)).not.toMatch(/from "\.\.\/api";/);
  });

  it("is what the door hands out, value for value", async () => {
    const load = modules[`./${module}.ts`];
    expect(load, `api/${module}.ts exists`).toBeTypeOf("function");
    const own = await load();
    const handed = door as Record<string, unknown>;
    for (const name of subject.values) {
      expect(own[name], name).toBeDefined();
      expect(handed[name], name).toBe(own[name]);
    }
  });

  it("is re-exported by the door by name, values and types apart", () => {
    expect(reExported(doorSource, module, "value").sort()).toEqual([...subject.values].sort());
    expect(reExported(doorSource, module, "type").sort()).toEqual([...subject.types].sort());
  });

  it("has none of its names declared in the door any more", () => {
    const left = [...subject.values, ...subject.types, ...(subject.private ?? [])].filter((name) => declares(doorSource, name));
    expect(left).toEqual([]);
  });
});

describe("the door", () => {
  it("never re-exports with export *", () => {
    expect(doorSource).not.toMatch(/^export \* from/m);
  });

  it("does not re-export a module's private helper", () => {
    const handed = door as Record<string, unknown>;
    for (const name of ["WORKFLOW_FIELDS", "LUMI_FIELDS", "toBase64"]) expect(handed[name], name).toBeUndefined();
  });
});
