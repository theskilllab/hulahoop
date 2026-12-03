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
      // "A component owns its styles": a look that never changes belongs in
      // a class. An inline style is for a value only known when the app runs:
      // a project's colour, a bar's width, where a popup opens.
      "no-restricted-syntax": [
        "error",
        {
          selector:
            "JSXAttribute[name.name='style'] Property[value.type='Literal'], JSXAttribute[name.name='style'] Property[value.type='TemplateLiteral'][value.expressions.length=0]",
          message: "A fixed look goes in a stylesheet class. Keep inline styles for values computed at runtime.",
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
