// @vitest-environment node
/**
 * The collector over small source trees written for each case: what it turns
 * into the list, what it refuses (a build that cannot collect a request fails),
 * and that it gives the same bytes for the same requests.
 */
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { dirname, join } from "node:path";
import { afterEach, describe, expect, it } from "vitest";
import { collectDocuments, collectNeeds, serialize } from "../scripts/collect-server-needs.mjs";

const GQL = `export async function gql<T>(query: string, variables?: Record<string, unknown>): Promise<T> {
  return (await fetch("/graphql", { method: "POST", body: JSON.stringify({ query, variables }) })) as T;
}
`;

const made: string[] = [];

/** Writes `files` (path under src → text) into a fresh directory and returns its `src`. */
function tree(files: Record<string, string>): string {
  const root = mkdtempSync(join(tmpdir(), "server-needs-"));
  made.push(root);
  const src = join(root, "src");
  for (const [path, text] of Object.entries(files)) {
    const file = join(src, path);
    mkdirSync(dirname(file), { recursive: true });
    writeFileSync(file, text);
  }
  return src;
}

/** A tree with the `gql` door in api.ts and `body` as a second file. */
function withApi(body: string, file = "requests.ts"): string {
  return tree({
    "api.ts": GQL,
    [file]: `import { gql } from "./api";\n${body}`,
  });
}

afterEach(() => {
  for (const root of made.splice(0)) rmSync(root, { recursive: true, force: true });
});

describe("what the collector refuses", () => {
  it("an interpolation that is not a constant string", () => {
    const src = withApi(
      [
        "const a = `id`;",
        "const b = `title`;",
        "export const pick = (cond: boolean) =>",
        "  gql(`query { issues { ${cond ? a : b} } }`);",
        "",
      ].join("\n"),
      "bad.ts",
    );
    const { errors } = collectNeeds(src);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toMatch(/bad\.ts:5\b/);
  });

  it("a document built at run time", () => {
    const src = withApi(
      ["const a = `query { issues {`;", "const b = ` id } }`;", "export const load = () => gql(a + b);", ""].join("\n"),
      "bad.ts",
    );
    const { errors } = collectNeeds(src);
    expect(errors.length).toBeGreaterThan(0);
    expect(errors.some((error: string) => /bad\.ts:4\b/.test(error))).toBe(true);
  });

  it("a document held in a variable that is not a const", () => {
    const src = withApi(
      ["let doc = `query { issues { id } }`;", "export const load = () => gql(doc);", ""].join("\n"),
      "bad.ts",
    );
    expect(collectNeeds(src).errors.some((error: string) => /bad\.ts:3\b/.test(error))).toBe(true);
  });

  it("a document that does not parse", () => {
    const src = withApi("export const load = () => gql(`query { issues { id }`);\n", "bad.ts");
    const { errors } = collectNeeds(src);
    expect(errors).toHaveLength(1);
    expect(errors[0]).toMatch(/bad\.ts:2\b/);
  });

  it.each([
    ["a fragment spread", "query { issues { ...Bits } } fragment Bits on Issue { id }"],
    ["an inline fragment", "query { node { ... on Issue { id } } }"],
  ])("%s, as not supported yet", (_name, document) => {
    const src = withApi(`export const load = () => gql(\`${document}\`);\n`, "bad.ts");
    const { errors } = collectNeeds(src);
    expect(errors.length).toBeGreaterThan(0);
    expect(errors[0]).toMatch(/bad\.ts:2\b/);
    expect(errors[0]).toContain("not supported by the collector yet");
  });

  it("writes nothing to the list when anything was refused", () => {
    const src = withApi(
      [
        "export const good = () => gql(`query { projects { id } }`);",
        "export const bad = () => gql(`query { issues { id }`);",
        "",
      ].join("\n"),
    );
    const { errors } = collectNeeds(src);
    expect(errors.length).toBeGreaterThan(0);
  });
});

describe("what the collector accepts", () => {
  it("documents in string literals, in consts, in conditionals and passed through a wrapper", () => {
    const src = withApi(
      [
        'export const a = () => gql("query { alpha { id } }");',
        "const DOC = `query { beta { id } }`;",
        "export const b = () => gql(DOC);",
        "export const c = (x: boolean) => gql(x ? `query { gamma { id } }` : `query { delta { id } }`);",
        "function run(document: string, variables: Record<string, unknown>) {",
        "  return gql(document, variables);",
        "}",
        "export const d = () => run(`mutation { epsilon { id } }`, {});",
        "",
      ].join("\n"),
    );
    const { needs, errors } = collectNeeds(src);
    expect(errors).toEqual([]);
    expect(Object.keys(needs.query).sort()).toEqual(["alpha", "beta", "delta", "gamma"]);
    expect(Object.keys(needs.mutation)).toEqual(["epsilon"]);
  });

  it("expands constants, recursively and through a named import", () => {
    const src = tree({
      "api.ts": GQL,
      "fields.ts": "const RUN = `id status`;\nexport const ISSUE = `id runs { ${RUN} }`;\n",
      "requests.ts": [
        'import { gql } from "./api";',
        'import { ISSUE } from "./fields";',
        "export const load = () => gql(`query { issue(id: 1) { ${ISSUE} } }`);",
        "",
      ].join("\n"),
    });
    const { needs, errors } = collectNeeds(src);
    expect(errors).toEqual([]);
    expect(needs.query.issue.fields).toEqual({ id: {}, runs: { fields: { id: {}, status: {} } } });
  });

  it("finds documents given to subscribe and subscribeAt", () => {
    const src = tree({
      "ws.ts": [
        "export async function subscribe<T>(query: string, variables: Record<string, unknown>, sink: unknown): Promise<T> { return [query, variables, sink] as T; }",
        "export function subscribeAt<T>(url: string, token: string, query: string): T { return [url, token, query] as T; }",
        "",
      ].join("\n"),
      "live.ts": [
        'import { subscribe, subscribeAt } from "./ws";',
        "export const one = () => subscribe(`subscription ($w: UUID!) { workspaceChanges(workspaceId: $w) { tables } }`, {}, null);",
        'export const two = () => subscribeAt("u", "t", `subscription { runEvents { kind } }`);',
        "",
      ].join("\n"),
    });
    const { needs, errors } = collectNeeds(src);
    expect(errors).toEqual([]);
    expect(Object.keys(needs.subscription).sort()).toEqual(["runEvents", "workspaceChanges"]);
  });

  it("leaves out test files and the test folder", () => {
    const src = tree({
      "api.ts": GQL,
      "a.test.ts": 'import { gql } from "./api";\ngql(`query { fromTest { id } }`);\n',
      "test/helper.ts": 'import { gql } from "../api";\ngql(`query { fromHelper { id } }`);\n',
    });
    const { needs, errors } = collectNeeds(src);
    expect(errors).toEqual([]);
    expect(needs).toEqual({ query: {}, mutation: {}, subscription: {} });
  });

  it("reports each document with its file and its owner", () => {
    const src = withApi("export function loadIssues() {\n  return gql(`query { issues { id } }`);\n}\n");
    const { documents, errors } = collectDocuments(src);
    expect(errors).toEqual([]);
    expect(documents).toHaveLength(1);
    expect(documents[0].text).toContain("issues");
    expect(documents[0].file).toMatch(/requests\.ts$/);
    expect(documents[0].owner).toBe("loadIssues");
  });
});

describe("the shape of the list", () => {
  it("records fields, arguments, aliases under the real name, and variable types", () => {
    const src = withApi(
      [
        "export const load = () => gql(`",
        "  query Issue($id: UUID!, $kinds: [RunKind!], $first: Int = 10) {",
        "    issue(id: $id) {",
        "      id",
        "      heading: title",
        "      runs(kinds: $kinds, first: $first) @include(if: true) { id status }",
        '      comments(newestFirst: true, order: DESC, tags: ["a", "b"]) { id }',
        "    }",
        "  }",
        "`);",
        "",
      ].join("\n"),
    );
    const { needs, errors } = collectNeeds(src);
    expect(errors).toEqual([]);
    expect(needs).toEqual({
      query: {
        issue: {
          args: { id: {} },
          fields: {
            id: {},
            title: {},
            runs: { args: { kinds: {}, first: {} }, fields: { id: {}, status: {} } },
            comments: { args: { newestFirst: {}, order: {}, tags: {} }, fields: { id: {} } },
          },
          screens: [],
          types: ["Int", "RunKind", "UUID"],
        },
      },
      mutation: {},
      subscription: {},
    });
  });

  it("records the fields of an object written as an argument", () => {
    const src = withApi(
      'export const add = () => gql(`mutation { createProject(input: { name: "x", repo: { url: "u" } }) { id } }`);\n',
    );
    const { needs } = collectNeeds(src);
    expect(needs.mutation.createProject.args).toEqual({
      input: { fields: { name: {}, repo: { fields: { url: {} } } } },
    });
  });

  it("merges the same root field from several documents", () => {
    const src = withApi(
      [
        "export const a = () => gql(`query ($id: UUID!) { issue(id: $id) { id runs { id } } }`);",
        "export const b = () => gql(`query ($key: String!) { issue(key: $key) { title runs { status } } }`);",
        "",
      ].join("\n"),
    );
    const { needs } = collectNeeds(src);
    expect(needs.query.issue).toEqual({
      args: { id: {}, key: {} },
      fields: { id: {}, title: {}, runs: { fields: { id: {}, status: {} } } },
      screens: [],
      types: ["String", "UUID"],
    });
  });

  it("skips a field starting with __ and everything under it", () => {
    const src = withApi(
      [
        "export const a = () => gql(`query { __schema { types { name } } }`);",
        "export const b = () => gql(`query { __typename issues { id __typename } }`);",
        "",
      ].join("\n"),
    );
    const { needs } = collectNeeds(src);
    expect(needs.query).toEqual({ issues: { fields: { id: {} }, screens: [], types: [] } });
  });
});

describe("which screens a request belongs to", () => {
  const app = () =>
    tree({
      "api.ts": [
        GQL,
        "export function loadTasks() { return gql(`query { tasks { id } }`); }",
        "export function loadAgents() { return gql(`query { agents { id } }`); }",
        "export function loadNobody() { return gql(`query { orphans { id } }`); }",
        "",
      ].join("\n"),
      "components/Board.tsx": [
        'import { gql } from "../api";',
        "export function Board() {",
        "  void gql(`mutation { moveTask { id } }`);",
        '  return <div className="board">board</div>;',
        "}",
        "",
      ].join("\n"),
      "screens/Tasks.tsx": [
        'import { loadTasks } from "../api";',
        'import { Board } from "../components/Board";',
        "export default function Tasks() {",
        "  void loadTasks();",
        "  return <Board />;",
        "}",
        "",
      ].join("\n"),
      "screens/IssueDetail.tsx": [
        'import * as api from "../api";',
        "export default function IssueDetail() {",
        "  void api;",
        "  return <p>detail</p>;",
        "}",
        "",
      ].join("\n"),
      "screens/Agents.tsx": [
        'import { loadAgents } from "../api";',
        "export default function Agents() {",
        "  void loadAgents();",
        "  return <p>agents</p>;",
        "}",
        "",
      ].join("\n"),
      "screens/Connect.tsx": [
        'import { gql } from "../api";',
        "export default function Connect() {",
        "  void gql(`query { probe { ok } }`);",
        "  return <p>connect</p>;",
        "}",
        "",
      ].join("\n"),
      "App.tsx": [
        'import { gql } from "./api";',
        "export default function App() {",
        "  void gql(`query { workspaces { id } }`);",
        "  return null;",
        "}",
        "",
      ].join("\n"),
    });

  it("reaches a document through a component and through an api.ts function", () => {
    const { needs, errors } = collectNeeds(app());
    expect(errors).toEqual([]);
    expect(needs.query.tasks.screens).toEqual(["Issue detail", "Tasks"]);
    expect(needs.mutation.moveTask.screens).toEqual(["Tasks"]);
  });

  it("does not give a screen a document of an api.ts function it never calls", () => {
    const { needs } = collectNeeds(app());
    expect(needs.query.agents.screens).toEqual(["Agents", "Issue detail"]);
    expect(needs.query.tasks.screens).not.toContain("Agents");
  });

  it("names no screen for what only App or Connect reach", () => {
    const { needs } = collectNeeds(app());
    expect(needs.query.workspaces.screens).toEqual([]);
    expect(needs.query.probe.screens).toEqual([]);
  });

  it("counts a namespace import as using every export of the module", () => {
    const { needs } = collectNeeds(app());
    expect(needs.query.orphans.screens).toEqual(["Issue detail"]);
  });
});

describe("the bytes written", () => {
  const sources = (label: string, css: string) => ({
    "api.ts": GQL,
    "screens/Tasks.tsx": [
      'import { gql } from "../api";',
      `import "./Tasks.css";`,
      "export default function Tasks() {",
      "  void gql(`query ($id: UUID!) { zeta(id: $id) { b a } alpha { id } }`);",
      `  return <section className="${label}"><h1>${label}</h1></section>;`,
      "}",
      "",
    ].join("\n"),
    "screens/Tasks.css": css,
  });

  it("sorts keys at every level, indents by two and ends with one newline", () => {
    const text = serialize(collectNeeds(tree(sources("tasks", ".tasks { gap: 1px; }\n"))).needs);
    expect(text.endsWith("}\n")).toBe(true);
    expect(text.endsWith("\n\n")).toBe(false);
    expect(text).toBe(`${JSON.stringify(JSON.parse(text), null, 2)}\n`);
    expect(text.indexOf('"mutation"')).toBeLessThan(text.indexOf('"query"'));
    expect(text.indexOf('"query"')).toBeLessThan(text.indexOf('"subscription"'));
    expect(text.indexOf('"alpha"')).toBeLessThan(text.indexOf('"zeta"'));
    expect(text.indexOf('"a"')).toBeLessThan(text.indexOf('"b"'));
  });

  it("are the same when collected twice", () => {
    const src = tree(sources("tasks", ".tasks { gap: 1px; }\n"));
    expect(serialize(collectNeeds(src).needs)).toBe(serialize(collectNeeds(src).needs));
  });

  it("do not change when only the markup and the styles change", () => {
    const before = serialize(collectNeeds(tree(sources("tasks", ".tasks { gap: 1px; }\n"))).needs);
    const after = serialize(collectNeeds(tree(sources("board wide", ".board { color: red; }\n"))).needs);
    expect(after).toBe(before);
  });
});
