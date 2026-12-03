// The checks `AGENTS.md` asks of the desktop app's code that a tool can make.
// `just lint-ui` runs them. Types are the compiler's job (`tsc`), not this
// file's: it holds only rules about how the app is put together.
import reactHooks from "eslint-plugin-react-hooks";
import globals from "globals";
import tseslint from "typescript-eslint";

export default [
  { ignores: ["dist/**", "src-tauri/**", "node_modules/**"] },
  {
    files: ["src/**/*.{ts,tsx}"],
    languageOptions: {
      parser: tseslint.parser,
      parserOptions: { ecmaFeatures: { jsx: true } },
      globals: globals.browser,
    },
    plugins: { "react-hooks": reactHooks },
    rules: {
      // A hook called in a branch or a loop breaks React's bookkeeping.
      "react-hooks/rules-of-hooks": "error",
      // An effect that reads a value it does not list runs with a stale one.
      // A warning until the ones already there are looked at.
      "react-hooks/exhaustive-deps": "warn",
      // "A component owns its styles": looks belong in a class. A value only
      // known when the app runs (a dragged width) goes in as a CSS variable.
      // A warning until the ones already there are sorted.
      "no-restricted-syntax": [
        "warn",
        {
          selector: "JSXAttribute[name.name='style']",
          message: "Use a class from a stylesheet. For a value computed at runtime, set a CSS variable.",
        },
      ],
    },
  },
  {
    // "Keep files small": never past 500 lines, tests not counted.
    files: ["src/**/*.{ts,tsx}"],
    ignores: ["src/**/*.test.{ts,tsx}"],
    rules: {
      "max-lines": ["error", { max: 500, skipBlankLines: true, skipComments: true }],
    },
  },
  {
    // "A screen adds no CSS of its own."
    files: ["src/screens/**/*.{ts,tsx}"],
    rules: {
      "no-restricted-imports": [
        "error",
        { patterns: [{ group: ["*.css"], message: "A screen adds no CSS of its own. Put the styles with a component." }] },
      ],
    },
  },
];
