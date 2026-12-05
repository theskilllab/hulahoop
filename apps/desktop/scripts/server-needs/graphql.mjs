/**
 * A GraphQL reader for exactly what the app writes: operations with variables,
 * fields, aliases, arguments of every value kind, directives and nested
 * selections. Fragments are refused rather than guessed at, so a document the
 * collector cannot read fails the build instead of leaving a gap in the list.
 */

const PUNCTUATION = new Set(["!", "$", "(", ")", ":", "=", "@", "[", "]", "{", "}", "|", "&"]);
const NAME = /[_A-Za-z][_0-9A-Za-z]*/y;
const NUMBER = /-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/y;
const BLOCK_STRING = /"""[\s\S]*?"""/y;
const STRING = /"(?:[^"\\\n]|\\.)*"/y;
const IGNORED = /(?:[\s,﻿]|#[^\n]*)+/y;

/** Thrown for a document the reader cannot or will not read. */
export class GraphqlError extends Error {}

const UNSUPPORTED = "fragments are not supported by the collector yet";

function match(pattern, text, at) {
  pattern.lastIndex = at;
  const found = pattern.exec(text);
  return found ? found[0] : null;
}

function tokenize(text) {
  const tokens = [];
  let at = 0;
  while (at < text.length) {
    const skipped = match(IGNORED, text, at);
    if (skipped) {
      at += skipped.length;
      continue;
    }
    if (text.startsWith("...", at)) {
      tokens.push({ kind: "punct", value: "..." });
      at += 3;
      continue;
    }
    if (PUNCTUATION.has(text[at])) {
      tokens.push({ kind: "punct", value: text[at] });
      at += 1;
      continue;
    }
    const token = readValueToken(text, at);
    if (!token) throw new GraphqlError(`unexpected character ${JSON.stringify(text[at])}`);
    tokens.push(token);
    at += token.length;
  }
  return tokens;
}

function readValueToken(text, at) {
  const name = match(NAME, text, at);
  if (name) return { kind: "name", value: name, length: name.length };
  const number = match(NUMBER, text, at);
  if (number) return { kind: "number", value: number, length: number.length };
  const string = match(BLOCK_STRING, text, at) ?? match(STRING, text, at);
  if (string) return { kind: "string", value: string, length: string.length };
  return null;
}

/** Recursive descent over the tokens of one document. */
class Reader {
  constructor(text) {
    this.tokens = tokenize(text);
    this.at = 0;
  }

  peek(value) {
    const token = this.tokens[this.at];
    return token !== undefined && (value === undefined || token.value === value);
  }

  peekKind(kind) {
    return this.tokens[this.at]?.kind === kind;
  }

  take(value) {
    const token = this.tokens[this.at];
    if (!token) throw new GraphqlError(value ? `expected "${value}" at the end` : "unexpected end");
    if (value !== undefined && token.value !== value) {
      throw new GraphqlError(`expected "${value}", found "${token.value}"`);
    }
    this.at += 1;
    return token;
  }

  name() {
    const token = this.take();
    if (token.kind !== "name") throw new GraphqlError(`expected a name, found "${token.value}"`);
    return token.value;
  }

  document() {
    const operations = [];
    while (this.peek()) operations.push(this.operation());
    if (operations.length === 0) throw new GraphqlError("no operation");
    return operations;
  }

  operation() {
    if (this.peek("{")) return { kind: "query", types: [], selections: this.selectionSet() };
    const kind = this.name();
    if (kind === "fragment") throw new GraphqlError(UNSUPPORTED);
    if (!["query", "mutation", "subscription"].includes(kind)) throw new GraphqlError(`unknown operation "${kind}"`);
    if (this.peekKind("name")) this.take();
    const types = this.peek("(") ? this.variableDefinitions() : [];
    this.directives();
    return { kind, types, selections: this.selectionSet() };
  }

  variableDefinitions() {
    const types = [];
    this.take("(");
    do {
      this.take("$");
      this.name();
      this.take(":");
      types.push(this.type());
      if (this.peek("=")) {
        this.take("=");
        this.value();
      }
      this.directives();
    } while (!this.peek(")"));
    this.take(")");
    return types;
  }

  type() {
    let named;
    if (this.peek("[")) {
      this.take("[");
      named = this.type();
      this.take("]");
    } else {
      named = this.name();
    }
    if (this.peek("!")) this.take("!");
    return named;
  }

  selectionSet() {
    const selections = [];
    this.take("{");
    do {
      if (this.peek("...")) throw new GraphqlError(UNSUPPORTED);
      selections.push(this.field());
    } while (!this.peek("}"));
    this.take("}");
    return selections;
  }

  field() {
    let name = this.name();
    if (this.peek(":")) {
      this.take(":");
      name = this.name();
    }
    const args = this.peek("(") ? this.arguments() : {};
    this.directives();
    const selections = this.peek("{") ? this.selectionSet() : [];
    return { name, args, selections };
  }

  arguments() {
    const args = {};
    this.take("(");
    do {
      const name = this.name();
      this.take(":");
      args[name] = mergeArg(args[name], this.value());
    } while (!this.peek(")"));
    this.take(")");
    return args;
  }

  directives() {
    while (this.peek("@")) {
      this.take("@");
      this.name();
      if (this.peek("(")) this.arguments();
    }
  }

  /** Reads a value; returns what it needs of the server: `{}`, or `{ fields }` for an object written out. */
  value() {
    if (this.peek("$")) {
      this.take("$");
      this.name();
      return {};
    }
    if (this.peek("[")) return this.listValue();
    if (this.peek("{")) return this.objectValue();
    const token = this.take();
    if (token.kind === "punct") throw new GraphqlError(`expected a value, found "${token.value}"`);
    return {};
  }

  listValue() {
    let need = {};
    this.take("[");
    while (!this.peek("]")) need = mergeArg(need, this.value());
    this.take("]");
    return need;
  }

  objectValue() {
    const fields = {};
    this.take("{");
    while (!this.peek("}")) {
      const name = this.name();
      this.take(":");
      fields[name] = mergeArg(fields[name], this.value());
    }
    this.take("}");
    return Object.keys(fields).length === 0 ? {} : { fields };
  }
}

function mergeArg(left, right) {
  if (!left) return right;
  if (!left.fields && !right.fields) return {};
  const fields = { ...(left.fields ?? {}) };
  for (const [name, need] of Object.entries(right.fields ?? {})) fields[name] = mergeArg(fields[name], need);
  return { fields };
}

/**
 * Reads one document into its operations: `{ kind, types, selections }`, where
 * a selection is `{ name, args, selections }` under the field's real name.
 * Throws a `GraphqlError` for anything it cannot read.
 */
export function parseDocument(text) {
  return new Reader(text).document();
}
