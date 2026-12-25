import { defineConfig } from "oxlint";

export default defineConfig({
  plugins: ["typescript", "react", "oxc"],
  categories: { correctness: "error", suspicious: "error" },
  rules: {
    "react/react-in-jsx-scope": "off",
    "react/no-danger": "error",
  },
  ignorePatterns: ["dist", "src/api.gen.ts"],
});
