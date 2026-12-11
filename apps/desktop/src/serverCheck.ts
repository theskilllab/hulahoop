import { gql } from "./api";
import { reportOutdated } from "./serverAge";
import serverNeeds from "./serverNeeds.json";

/**
 * Whether the server offers everything the app's requests use. The list of
 * what they use (`serverNeeds.json`) is collected from the app's own source at
 * build time; what the server offers comes from the question every GraphQL
 * server answers about itself, so this works against servers older than the
 * check too.
 */

/** One thing the app uses, as `scripts/collect-server-needs.mjs` writes it. */
export interface Need {
  args?: Record<string, Need>;
  fields?: Record<string, Need>;
  /** Root fields only: the screens whose requests select this field. */
  screens?: string[];
  /** Root fields only: the named types of the variables sent with it. */
  types?: string[];
}

/** Everything the app uses, by root operation and root field. */
export type Needs = Record<"query" | "mutation" | "subscription", Record<string, Need>>;

/** A type as the server names it: wrappers (`NON_NULL`, `LIST`) hold the named type in `ofType`. */
export interface TypeRef {
  kind: string;
  name: string | null;
  ofType: TypeRef | null;
}

interface InputValue {
  name: string;
  type: TypeRef;
}

interface SchemaField extends InputValue {
  args: InputValue[];
}

interface SchemaType {
  name: string;
  fields: SchemaField[] | null;
  inputFields: InputValue[] | null;
}

/** The part of the server's `__schema` answer the comparison reads. */
export interface Schema {
  queryType: { name: string } | null;
  mutationType: { name: string } | null;
  subscriptionType: { name: string } | null;
  types: SchemaType[];
}

/** What the server lacks (`query.issue.runs.status`, `mutation.planIssue(planned)`) and the screens it breaks. */
export interface Missing {
  missing: string[];
  screens: string[];
}

/**
 * A type reference unwrapped six levels, deep enough for `[[T!]!]!`. Written
 * out, not built, so the collector reads this request as it reads any other.
 */
const TYPE_REF = `kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name ofType { kind name } } } } } }`;

/** The one request the check sends. It has no fragments, which the collector refuses. */
export const INTROSPECTION = `query { __schema { queryType { name } mutationType { name } subscriptionType { name } types { name fields(includeDeprecated: true) { name args { name type { ${TYPE_REF} } } type { ${TYPE_REF} } } inputFields { name type { ${TYPE_REF} } } } } }`;

const ROOTS = ["query", "mutation", "subscription"] as const;

function namedType(ref: TypeRef | null): string | null {
  let current = ref;
  while (current && !current.name) current = current.ofType;
  return current?.name ?? null;
}

/** Walks the needs against one server's schema, collecting the paths it lacks. */
class Comparison {
  readonly missing: string[] = [];
  private readonly types: Map<string, SchemaType>;

  constructor(types: SchemaType[]) {
    this.types = new Map(types.map((type) => [type.name, type]));
  }

  /** Checks one root field; true when anything under it is missing. */
  root(path: string, rootType: string | null, need: Need): boolean {
    const before = this.missing.length;
    this.field(path, rootType, need);
    for (const name of need.types ?? []) {
      if (!this.types.has(name)) this.missing.push(`${path}: ${name}`);
    }
    return this.missing.length > before;
  }

  private field(path: string, owner: string | null, need: Need): void {
    const name = path.slice(path.lastIndexOf(".") + 1);
    const found = (owner && this.types.get(owner)?.fields?.find((field) => field.name === name)) || null;
    if (!found) {
      this.missing.push(path);
      return;
    }
    for (const [argName, argNeed] of Object.entries(need.args ?? {})) {
      const arg = found.args.find((each) => each.name === argName);
      if (!arg) this.missing.push(`${path}(${argName})`);
      else this.inputFields(`${path}(${argName}`, namedType(arg.type), argNeed);
    }
    const into = namedType(found.type);
    for (const [child, childNeed] of Object.entries(need.fields ?? {})) {
      this.field(`${path}.${child}`, into, childNeed);
    }
  }

  private inputFields(path: string, owner: string | null, need: Need): void {
    const offered = (owner && this.types.get(owner)?.inputFields) || [];
    for (const [name, child] of Object.entries(need.fields ?? {})) {
      const found = offered.find((each) => each.name === name);
      if (!found) this.missing.push(`${path}.${name})`);
      else this.inputFields(`${path}.${name}`, namedType(found.type), child);
    }
  }
}

/** What the server described by `schema` (the value of `__schema`) lacks of `needs`. */
export function missingFrom(needs: Needs, schema: Schema): Missing {
  const comparison = new Comparison(schema.types);
  const screens = new Set<string>();
  for (const kind of ROOTS) {
    const rootType = schema[`${kind}Type`]?.name ?? null;
    for (const [name, need] of Object.entries(needs[kind])) {
      if (comparison.root(`${kind}.${name}`, rootType, need)) {
        for (const screen of need.screens ?? []) screens.add(screen);
      }
    }
  }
  return { missing: comparison.missing, screens: [...screens].sort() };
}

function isSchema(value: unknown): value is { __schema: Schema } {
  const schema = (value as { __schema?: Partial<Schema> } | null)?.__schema;
  return !!schema && Array.isArray(schema.types);
}

/** The server's description of itself; null when its answer is not one. Throws when it cannot be asked. */
export async function loadSchema(): Promise<Schema | null> {
  const answer = await gql<unknown>(INTROSPECTION);
  return isSchema(answer) ? answer.__schema : null;
}

const lacksListeners = new Set<(schema: Schema) => void>();

/** Calls `listener` with the server's schema each time a check finds it lacks something the app uses; returns the function that stops it. */
export function whenServerLacks(listener: (schema: Schema) => void): () => void {
  lacksListeners.add(listener);
  return () => {
    lacksListeners.delete(listener);
  };
}

/** Only the newest check may report: one started before a reconnect answers for the old server. */
let latest = 0;

/**
 * Asks the server what it offers and raises the "server is older" banner, with
 * the affected screens, when it lacks something the app uses, and hands the
 * schema to `whenServerLacks` listeners so they need not ask again. A check that
 * cannot be made changes nothing: the app goes on and relies on the banner a
 * rejected request raises.
 */
export async function checkServer(): Promise<void> {
  const ticket = ++latest;
  try {
    const schema = await loadSchema();
    if (ticket !== latest || !schema) return;
    const { missing, screens } = missingFrom(serverNeeds as Needs, schema);
    if (missing.length === 0) return;
    reportOutdated(screens);
    for (const listener of [...lacksListeners]) listener(schema);
  } catch {
    // The server cannot be asked; a request it rejects later says so instead.
  }
}
