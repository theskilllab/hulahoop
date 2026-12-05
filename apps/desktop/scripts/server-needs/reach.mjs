/**
 * Which screens reach which top-level declarations, following the names each
 * declaration uses: its own file's declarations and what it imports. A screen
 * is a file directly in `src/screens/`; Connect is shown before there is a
 * workspace, so it names no screen.
 */
import { basename, dirname, join, resolve } from "node:path";
import ts from "typescript";

const NOT_SCREENS = new Set(["Connect"]);

/** "IssueDetail" → "Issue detail". */
export function screenName(file) {
  const words = basename(file).replace(/\.tsx$/, "").match(/[A-Z]?[a-z0-9]+|[A-Z]+(?![a-z])/g) ?? [];
  return words.map((word, index) => (index === 0 ? word : word.toLowerCase())).join(" ");
}

/** True for an identifier that names a value rather than a property, a key or a JSX attribute. */
function isReference(node) {
  const parent = node.parent;
  if (ts.isPropertyAccessExpression(parent) && parent.name === node) return false;
  if (ts.isPropertyAssignment(parent) && parent.name === node) return false;
  if (ts.isJsxAttribute(parent)) return false;
  return true;
}

function namesUsed(node, names = new Set()) {
  if (ts.isIdentifier(node) && isReference(node)) names.add(node.text);
  ts.forEachChild(node, (child) => {
    namesUsed(child, names);
  });
  return names;
}

const key = (module, name) => `${module.path}#${name}`;

/** The declarations reachable from each screen of a `SourceTree`. */
export class Reach {
  constructor(tree, srcDir) {
    this.tree = tree;
    this.edges = new Map();
    this.screensDir = join(resolve(srcDir), "screens");
  }

  /** The keys `name` in `module` leads to: one declaration, or every export of a namespace import. */
  targets(module, name) {
    const imported = module.imports.get(name);
    if (!module.declarations.has(name) && imported?.name === "*") {
      const target = this.tree.modules.get(imported.file);
      if (!target) return [];
      return [...target.exports.keys()].map((each) => this.tree.exported(target.path, each)).filter(Boolean);
    }
    const found = this.tree.declaration(module, name);
    return found ? [found] : [];
  }

  /** What one declaration uses, as `{ module, name }` pairs. */
  next(module, name) {
    const id = key(module, name);
    if (!this.edges.has(id)) {
      const node = module.declarations.get(name);
      const used = node ? [...namesUsed(node)] : [];
      this.edges.set(id, used.flatMap((each) => this.targets(module, each)));
    }
    return this.edges.get(id);
  }

  /** Keys of every declaration a screen file reaches, from all its own declarations. */
  reached(module) {
    const seen = new Set();
    const queue = [...module.declarations.keys()].map((name) => ({ module, name }));
    while (queue.length > 0) {
      const { module: at, name } = queue.pop();
      const id = key(at, name);
      if (seen.has(id)) continue;
      seen.add(id);
      queue.push(...this.next(at, name));
    }
    return seen;
  }

  /** Map from a declaration's key to the sorted names of the screens that reach it. */
  screensByDeclaration() {
    const found = new Map();
    for (const module of this.tree.modules.values()) {
      if (dirname(module.path) !== this.screensDir || !module.path.endsWith(".tsx")) continue;
      const name = screenName(module.path);
      if (NOT_SCREENS.has(basename(module.path, ".tsx"))) continue;
      for (const id of this.reached(module)) {
        if (!found.has(id)) found.set(id, new Set());
        found.get(id).add(name);
      }
    }
    return found;
  }
}

/** The key a document's owner has in `screensByDeclaration`. */
export const ownerKey = (document) => key(document.module, document.owner);
