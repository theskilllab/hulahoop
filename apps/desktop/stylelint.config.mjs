// The checks `AGENTS.md` asks of the desktop app's CSS that a tool can make.
// `just lint-ui` runs them.

/** Values a property may take without a token. */
const UNSET = ["inherit", "initial", "unset", "currentColor", "transparent", "none", "0", "auto"];

export default {
  plugins: ["stylelint-declaration-strict-value"],
  rules: {
    // "Use the tokens": a colour or a font size is a variable from styles.css,
    // never a literal.
    "scale-unlimited/declaration-strict-value": [
      ["/color$/", "fill", "stroke", "font-size"],
      { ignoreValues: UNSET, disableFix: true },
    ],
    // "Do not repeat a selector": two rules for one selector hide which wins.
    // A warning until the ones already there are merged, each checked by eye.
    "no-duplicate-selectors": [true, { severity: "warning" }],
  },
};
