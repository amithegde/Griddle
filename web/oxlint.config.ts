import { defineConfig } from "oxlint";

export default defineConfig({
  plugins: ["typescript", "react", "oxc"],
  categories: { correctness: "error", suspicious: "error" },
  rules: {
    "react/react-in-jsx-scope": "off",
    "react/no-danger": "error",
    // Charts are handed functions that draw at the size they are given.
    "react/no-unstable-nested-components": ["error", { allowAsProps: true }],
  },
  ignorePatterns: ["dist", "src/api.gen.ts"],
});
