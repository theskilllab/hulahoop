/**
 * Finds every GraphQL document in the app's source and the text it sends,
 * with constants (`${ISSUE_FIELDS}`) expanded. A document the collector cannot
 * read exactly is an error naming its file and line: a request it missed would
 * leave the list short without anyone noticing.
 */
import ts from "typescript";
import { ownerName, readModule, sourceFiles, where } from "./sources.mjs";

const OPERATION = /^\s*(query|mutation|subscription)(?=[^\w$])/;
/** The query shorthand, `{ workspaces { id } }`: a document only where it is sent. */
const SHORTHAND = /^\s*\{/;
/** The calls that send a document, and which argument holds it. */
const DOORS = new Map([
  ["gql", 0],
  ["subscribe", 0],
  ["subscribeAt", 2],
]);

const isLiteral = (node) =>
  ts.isStringLiteral(node) || ts.isNoSubstitutionTemplateLiteral(node) || ts.isTemplateExpression(node);

const leadingText = (node) => (ts.isTemplateExpression(node) ? node.head.text : node.text);

/** True when a string or template literal starts like a GraphQL operation. */
const isDocumentLiteral = (node) => isLiteral(node) && OPERATION.test(leadingText(node));

const isShorthand = (node) => isLiteral(node) && SHORTHAND.test(leadingText(node));

/** Every module under `srcDir`, read once, with lookups across them. */
export class SourceTree {
  constructor(srcDir) {
    this.modules = new Map(sourceFiles(srcDir).map((path) => [path, readModule(path)]));
  }

  /** The top-level declaration an exported name of `file` stands for, following re-exports. */
  exported(file, name, seen = new Set()) {
    const module = this.modules.get(file);
    const entry = module?.exports.get(name);
    if (!entry || seen.has(`${file}#${name}`)) return null;
    seen.add(`${file}#${name}`);
    if (entry.file) return this.exported(entry.file, entry.name, seen);
    const node = module.declarations.get(entry.local);
    return node ? { module, name: entry.local, node } : null;
  }

  /** The top-level declaration `name` refers to in `module`: its own, or one it imports by name. */
  declaration(module, name) {
    const own = module.declarations.get(name);
    if (own) return { module, name, node: own };
    const imported = module.imports.get(name);
    if (!imported || imported.name === "*") return null;
    return this.exported(imported.file, imported.name);
  }

  /** The initialiser of the top-level `const` that `name` refers to, with its module. */
  constant(module, name) {
    const found = this.declaration(module, name);
    if (!found || !ts.isVariableStatement(found.node)) return null;
    if (!(found.node.declarationList.flags & ts.NodeFlags.Const)) return null;
    const declaration = found.node.declarationList.declarations.find(
      (each) => ts.isIdentifier(each.name) && each.name.text === found.name,
    );
    return declaration?.initializer ? { module: found.module, initializer: declaration.initializer } : null;
  }
}

/** Collects the documents of a tree, and every reason one could not be collected. */
class Harvest {
  constructor(tree) {
    this.tree = tree;
    this.documents = [];
    this.errors = [];
  }

  run() {
    for (const module of this.tree.modules.values()) this.visit(module, module.sourceFile);
    return { documents: this.documents, errors: this.errors };
  }

  fail(module, node, message) {
    this.errors.push(`${where(module.path, module.sourceFile, node)}: ${message}`);
  }

  visit(module, node) {
    if (isDocumentLiteral(node)) this.document(module, node);
    if (ts.isCallExpression(node)) this.call(module, node);
    ts.forEachChild(node, (child) => this.visit(module, child));
  }

  document(module, node) {
    const text = this.text(module, node, new Set());
    if (text === null) return;
    this.documents.push({ text, file: module.path, owner: ownerName(node), module, node });
  }

  /** The literal's text with every `${…}` expanded, or null after reporting why it cannot be. */
  text(module, node, expanding) {
    if (!ts.isTemplateExpression(node)) return node.text;
    let text = node.head.text;
    for (const span of node.templateSpans) {
      const part = this.expand(module, span.expression, expanding);
      if (part === null) return null;
      text += part + span.literal.text;
    }
    return text;
  }

  expand(module, expression, expanding) {
    const name = ts.isIdentifier(expression) ? expression.text : null;
    const found = name && this.tree.constant(module, name);
    if (!found || !isLiteral(found.initializer)) {
      this.fail(module, expression, `\${${expression.getText(module.sourceFile)}} is not a constant string, so the request cannot be collected`);
      return null;
    }
    const key = `${found.module.path}#${name}`;
    if (expanding.has(key)) {
      this.fail(module, expression, `\${${name}} refers to itself`);
      return null;
    }
    return this.text(found.module, found.initializer, new Set([...expanding, key]));
  }

  call(module, node) {
    const callee = node.expression;
    if (!ts.isIdentifier(callee) || !DOORS.has(callee.text) || !this.isDoor(module, callee.text)) return;
    if (insideDefinitionOf(node, callee.text)) return;
    const argument = node.arguments[DOORS.get(callee.text)];
    if (!argument || !this.isCollectable(module, argument)) {
      this.fail(module, node, `the request given to ${callee.text}() is not a document the collector can read`);
    }
  }

  /** A module-private function of the same name is some other function, not the request door. */
  isDoor(module, name) {
    if (module.imports.has(name)) return true;
    return module.declarations.has(name) && [...module.exports.values()].some((entry) => entry.local === name);
  }

  isCollectable(module, node) {
    if (ts.isParenthesizedExpression(node) || ts.isAsExpression(node)) return this.isCollectable(module, node.expression);
    if (ts.isConditionalExpression(node)) {
      return this.isCollectable(module, node.whenTrue) && this.isCollectable(module, node.whenFalse);
    }
    if (isShorthand(node)) {
      this.document(module, node);
      return true;
    }
    if (isLiteral(node)) return isDocumentLiteral(node);
    if (!ts.isIdentifier(node)) return false;
    if (isParameter(node)) return true;
    const found = this.tree.constant(module, node.text);
    return !!found && isDocumentLiteral(found.initializer);
  }
}

function functionName(node) {
  if (ts.isFunctionDeclaration(node) && node.name) return node.name.text;
  if (ts.isVariableDeclaration(node.parent) && ts.isIdentifier(node.parent.name)) return node.parent.name.text;
  return null;
}

function insideDefinitionOf(node, name) {
  for (let current = node.parent; current; current = current.parent) {
    if (ts.isFunctionLike(current) && functionName(current) === name) return true;
  }
  return false;
}

/** True when `identifier` names a parameter of a function around it: the document comes from its caller. */
function isParameter(identifier) {
  for (let current = identifier.parent; current; current = current.parent) {
    if (!ts.isFunctionLike(current)) continue;
    const named = current.parameters.some((parameter) => ts.isIdentifier(parameter.name) && parameter.name.text === identifier.text);
    if (named) return true;
  }
  return false;
}

/** Every document in a source tree; see `collectDocuments` in collect-server-needs.mjs. */
export function harvest(tree) {
  return new Harvest(tree).run();
}
