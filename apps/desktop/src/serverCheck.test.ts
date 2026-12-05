/**
 * Comparing what the app needs with what a server says about itself. The
 * schemas here are written the way a GraphQL server answers `__schema`.
 */
import { describe, expect, it } from "vitest";
import realNeeds from "./serverNeeds.json";
import { INTROSPECTION, missingFrom } from "./serverCheck";

type Ref = { kind: string; name: string | null; ofType: Ref | null };
type Arg = { name: string; type: Ref };
type Field = { name: string; args: Arg[]; type: Ref };
type SchemaType = { name: string; fields: Field[] | null; inputFields: Arg[] | null };
type Schema = {
  queryType: { name: string } | null;
  mutationType: { name: string } | null;
  subscriptionType: { name: string } | null;
  types: SchemaType[];
};
type Need = { args?: Record<string, Need>; fields?: Record<string, Need>; screens?: string[]; types?: string[] };
type Needs = Record<"query" | "mutation" | "subscription", Record<string, Need>>;

const named = (name: string, kind = "OBJECT"): Ref => ({ kind, name, ofType: null });
const nonNull = (of: Ref): Ref => ({ kind: "NON_NULL", name: null, ofType: of });
const list = (of: Ref): Ref => ({ kind: "LIST", name: null, ofType: of });
const scalar = (name: string) => named(name, "SCALAR");
const field = (name: string, type: Ref, args: Arg[] = []): Field => ({ name, args, type });
const arg = (name: string, type: Ref): Arg => ({ name, type });
const object = (name: string, fields: Field[]): SchemaType => ({ name, fields, inputFields: null });
const input = (name: string, inputFields: Arg[]): SchemaType => ({ name, fields: null, inputFields });
const scalarType = (name: string): SchemaType => ({ name, fields: null, inputFields: null });

const needs: Needs = {
  query: {
    issue: {
      args: { id: {} },
      fields: { id: {}, runs: { fields: { id: {}, status: {} } } },
      screens: ["Issue detail", "Tasks"],
      types: ["UUID"],
    },
    projects: { fields: { id: {} }, screens: ["Projects"], types: [] },
  },
  mutation: {
    planIssue: { args: { planned: {} }, fields: { id: {} }, screens: ["Tasks"], types: [] },
    createProject: {
      args: { input: { fields: { name: {}, repo: { fields: { url: {} } } } } },
      fields: { id: {} },
      screens: ["Cost", "Projects"],
      types: ["ProjectInput"],
    },
  },
  subscription: {},
};

/** A server that offers everything in `needs` above, wrappers and all. */
function fullSchema(): Schema {
  return {
    queryType: { name: "QueryRoot" },
    mutationType: { name: "MutationRoot" },
    subscriptionType: null,
    types: [
      object("QueryRoot", [
        field("issue", named("Issue"), [arg("id", nonNull(scalar("UUID")))]),
        field("projects", nonNull(list(nonNull(named("Project"))))),
      ]),
      object("MutationRoot", [
        field("planIssue", nonNull(named("Issue")), [arg("planned", scalar("Boolean"))]),
        field("createProject", named("Project"), [arg("input", nonNull(named("ProjectInput", "INPUT_OBJECT")))]),
      ]),
      object("Issue", [
        field("id", scalar("UUID")),
        field("runs", nonNull(list(nonNull(named("Run"))))),
      ]),
      object("Run", [field("id", scalar("UUID")), field("status", scalar("String"))]),
      object("Project", [field("id", scalar("UUID"))]),
      input("ProjectInput", [
        arg("name", scalar("String")),
        arg("repo", named("RepoInput", "INPUT_OBJECT")),
      ]),
      input("RepoInput", [arg("url", scalar("String"))]),
      scalarType("UUID"),
      scalarType("String"),
      scalarType("Boolean"),
    ],
  };
}

const typeNamed = (schema: Schema, name: string) => {
  const found = schema.types.find((type) => type.name === name);
  if (!found) throw new Error(`no type ${name}`);
  return found;
};

describe("missingFrom", () => {
  it("finds nothing missing on a server that offers everything", () => {
    expect(missingFrom(needs, fullSchema())).toEqual({ missing: [], screens: [] });
  });

  it("names a nested field the server lacks, and the screens of its root", () => {
    const schema = fullSchema();
    const run = typeNamed(schema, "Run");
    run.fields = run.fields!.filter((each) => each.name !== "status");
    expect(missingFrom(needs, schema)).toEqual({
      missing: ["query.issue.runs.status"],
      screens: ["Issue detail", "Tasks"],
    });
  });

  it("names a root field the server lacks", () => {
    const schema = fullSchema();
    const root = typeNamed(schema, "QueryRoot");
    root.fields = root.fields!.filter((each) => each.name !== "projects");
    expect(missingFrom(needs, schema)).toEqual({ missing: ["query.projects"], screens: ["Projects"] });
  });

  it("names an argument the server lacks", () => {
    const schema = fullSchema();
    const root = typeNamed(schema, "MutationRoot");
    root.fields = root.fields!.map((each) => (each.name === "planIssue" ? { ...each, args: [] } : each));
    expect(missingFrom(needs, schema)).toEqual({ missing: ["mutation.planIssue(planned)"], screens: ["Tasks"] });
  });

  it("names a field of an input object the server lacks", () => {
    const schema = fullSchema();
    const repo = typeNamed(schema, "RepoInput");
    repo.inputFields = [arg("address", scalar("String"))];
    const result = missingFrom(needs, schema);
    expect(result.missing).toHaveLength(1);
    expect(result.missing[0]).toMatch(/^mutation\.createProject/);
    expect(result.missing[0]).toContain("url");
    expect(result.screens).toEqual(["Cost", "Projects"]);
  });

  it("names a variable type the server lacks", () => {
    const schema = fullSchema();
    schema.types = schema.types.filter((type) => type.name !== "UUID");
    const result = missingFrom(needs, schema);
    expect(result.missing.some((path: string) => path.includes("UUID"))).toBe(true);
    expect(result.screens).toEqual(["Issue detail", "Tasks"]);
  });

  it("takes every mutation as missing from a server with no mutation root", () => {
    const schema = fullSchema();
    schema.mutationType = null;
    const result = missingFrom(needs, schema);
    expect([...result.missing].sort()).toEqual(["mutation.createProject", "mutation.planIssue"]);
    expect(result.screens).toEqual(["Cost", "Projects", "Tasks"]);
  });

  it("gives the screens sorted and once each", () => {
    const schema = fullSchema();
    schema.types = schema.types.filter((type) => type.name !== "Run" && type.name !== "Project");
    const result = missingFrom(needs, schema);
    expect(result.screens).toEqual(["Cost", "Issue detail", "Projects", "Tasks"]);
  });
});

describe("INTROSPECTION", () => {
  it("asks for roots, fields with their arguments, and input fields, without fragments", () => {
    expect(INTROSPECTION.trimStart().startsWith("query")).toBe(true);
    expect(INTROSPECTION).toContain("__schema");
    expect(INTROSPECTION).toContain("mutationType");
    expect(INTROSPECTION).toContain("subscriptionType");
    expect(INTROSPECTION).toMatch(/fields\(includeDeprecated: true\)/);
    expect(INTROSPECTION).toContain("inputFields");
    expect(INTROSPECTION).not.toContain("...");
    expect(INTROSPECTION).not.toContain("fragment");
  });
});

/** A server built from the list itself: one made-up type per node, so everything needed is there. */
function schemaFrom(needsList: Needs): Schema {
  const types: SchemaType[] = [];
  const typeNames = new Set<string>();

  function inputType(name: string, fields: Record<string, Need>): Ref {
    types.push(
      input(
        name,
        Object.entries(fields).map(([key, node]) =>
          arg(key, node.fields ? inputType(`${name}_${key}`, node.fields) : scalar("String")),
        ),
      ),
    );
    return named(name, "INPUT_OBJECT");
  }

  function objectType(name: string, fields: Record<string, Need>): Ref {
    types.push(
      object(
        name,
        Object.entries(fields).map(([key, node]) => fieldFor(`${name}_${key}`, key, node)),
      ),
    );
    return named(name);
  }

  function fieldFor(typeName: string, key: string, node: Need): Field {
    for (const type of node.types ?? []) typeNames.add(type);
    const args = Object.entries(node.args ?? {}).map(([name, value]) =>
      arg(name, value.fields ? inputType(`${typeName}_in_${name}`, value.fields) : scalar("String")),
    );
    const type = node.fields ? nonNull(list(objectType(typeName, node.fields))) : scalar("String");
    return field(key, type, args);
  }

  const queryType = objectType("Q", needsList.query);
  const mutationType = objectType("M", needsList.mutation);
  const subscriptionType = objectType("S", needsList.subscription);
  typeNames.add("String");
  for (const name of typeNames) types.push(scalarType(name));
  return {
    queryType: { name: queryType.name! },
    mutationType: { name: mutationType.name! },
    subscriptionType: { name: subscriptionType.name! },
    types,
  };
}

describe("the app's own list", () => {
  const appNeeds = realNeeds as unknown as Needs;

  it("finds nothing missing on a server that offers all of it", () => {
    expect(missingFrom(appNeeds, schemaFrom(appNeeds))).toEqual({ missing: [], screens: [] });
  });

  it("reports a field taken away from that server", () => {
    const schema = schemaFrom(appNeeds);
    const root = typeNamed(schema, "Q");
    const [gone, ...rest] = root.fields!;
    root.fields = rest;
    const result = missingFrom(appNeeds, schema);
    expect(result.missing).toEqual([`query.${gone.name}`]);
    expect(result.screens).toEqual(appNeeds.query[gone.name].screens);
  });
});
