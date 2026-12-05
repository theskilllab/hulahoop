/**
 * The app's source files, read with the TypeScript compiler's parser, and
 * what the collector needs to know about each: its top-level declarations,
 * its imports and exports, and how to find the file a relative import names.
 */
import { existsSync, readdirSync, readFileSync, statSync } from "node:fs";
import { dirname, join, relative, resolve, sep } from "node:path";
import ts from "typescript";

const EXTENSIONS = [".ts", ".tsx"];

function isSource(path) {
  return EXTENSIONS.some((extension) => path.endsWith(extension)) && !/\.test\.tsx?$/.test(path) && !path.endsWith(".d.ts");
}

function walk(directory, found) {
  for (const entry of readdirSync(directory, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name))) {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) walk(path, found);
    else if (isSource(path)) found.push(path);
  }
  return found;
}

/** Every `.ts`/`.tsx` under `srcDir`, leaving out tests and the `test/` folder, in a fixed order. */
export function sourceFiles(srcDir) {
  const root = resolve(srcDir);
  const tests = join(root, "test") + sep;
  return walk(root, []).filter((path) => !path.startsWith(tests));
}

/** The file a relative import names, or null for a package or a non-source file. */
export function resolveImport(fromFile, specifier) {
  if (!specifier.startsWith(".")) return null;
  const base = resolve(dirname(fromFile), specifier);
  const candidates = [base, ...EXTENSIONS.map((extension) => base + extension), ...EXTENSIONS.map((e) => join(base, `index${e}`))];
  return candidates.find((path) => isSource(path) && existsSync(path) && statSync(path).isFile()) ?? null;
}

/** `file:line` as an error names it, relative to where the collector runs. */
export function where(file, sourceFile, node) {
  const { line } = sourceFile.getLineAndCharacterOfPosition(node.getStart(sourceFile));
  return `${relative(process.cwd(), file)}:${line + 1}`;
}

function bindingNames(name, names) {
  if (ts.isIdentifier(name)) names.push(name.text);
  else for (const element of name.elements) if (!ts.isOmittedExpression(element)) bindingNames(element.name, names);
  return names;
}

function hasModifier(node, kind) {
  return (ts.canHaveModifiers(node) ? ts.getModifiers(node) : undefined)?.some((modifier) => modifier.kind === kind) ?? false;
}

/** The names a top-level statement declares (`default` for an anonymous default export), and whether it exports them. */
function declared(statement) {
  if (ts.isVariableStatement(statement)) {
    const names = statement.declarationList.declarations.flatMap((declaration) => bindingNames(declaration.name, []));
    return { names, exported: hasModifier(statement, ts.SyntaxKind.ExportKeyword) };
  }
  if (ts.isFunctionDeclaration(statement) || ts.isClassDeclaration(statement) || ts.isEnumDeclaration(statement)) {
    const isDefault = hasModifier(statement, ts.SyntaxKind.DefaultKeyword);
    const names = statement.name ? [statement.name.text] : ["default"];
    return { names, exported: hasModifier(statement, ts.SyntaxKind.ExportKeyword), isDefault };
  }
  if (ts.isExportAssignment(statement)) return { names: ["default"], exported: true };
  return { names: [], exported: false };
}

function readImports(path, statement, imports) {
  const target = resolveImport(path, statement.moduleSpecifier.text);
  const clause = statement.importClause;
  if (!target || !clause || clause.isTypeOnly) return;
  if (clause.name) imports.set(clause.name.text, { file: target, name: "default" });
  const bindings = clause.namedBindings;
  if (bindings && ts.isNamespaceImport(bindings)) imports.set(bindings.name.text, { file: target, name: "*" });
  if (bindings && ts.isNamedImports(bindings)) {
    for (const element of bindings.elements) {
      if (element.isTypeOnly) continue;
      imports.set(element.name.text, { file: target, name: (element.propertyName ?? element.name).text });
    }
  }
}

function readExports(path, statement, exports) {
  const target = statement.moduleSpecifier ? resolveImport(path, statement.moduleSpecifier.text) : null;
  if (statement.isTypeOnly || !statement.exportClause || !ts.isNamedExports(statement.exportClause)) return;
  for (const element of statement.exportClause.elements) {
    const local = (element.propertyName ?? element.name).text;
    exports.set(element.name.text, target ? { file: target, name: local } : { local });
  }
}

/** One source file: its syntax tree, top-level declarations, imports and exports. */
export function readModule(path) {
  const text = readFileSync(path, "utf8");
  const kind = path.endsWith(".tsx") ? ts.ScriptKind.TSX : ts.ScriptKind.TS;
  const sourceFile = ts.createSourceFile(path, text, ts.ScriptTarget.Latest, true, kind);
  const declarations = new Map();
  const imports = new Map();
  const exports = new Map();
  for (const statement of sourceFile.statements) {
    if (ts.isImportDeclaration(statement)) readImports(path, statement, imports);
    if (ts.isExportDeclaration(statement)) readExports(path, statement, exports);
    const { names, exported, isDefault } = declared(statement);
    for (const name of names) {
      declarations.set(name, statement);
      if (exported) exports.set(isDefault ? "default" : name, { local: name });
    }
  }
  return { path, sourceFile, declarations, imports, exports };
}

/** The top-level statement that holds `node`. */
export function topLevel(node) {
  let current = node;
  while (current.parent && !ts.isSourceFile(current.parent)) current = current.parent;
  return current;
}

/** The name of the top-level declaration that holds `node`, or null for a bare statement. */
export function ownerName(node) {
  const statement = topLevel(node);
  if (ts.isVariableStatement(statement)) {
    const declaration = statement.declarationList.declarations.find(
      (each) => each.pos <= node.pos && node.end <= each.end,
    );
    return declaration ? bindingNames(declaration.name, [])[0] : null;
  }
  return declared(statement).names[0] ?? null;
}
