---
name: commit-style
description: Writes Griddle commit messages and checks their scope. Use before creating or amending an authorized commit.
---

# Commit style

- Inspect the staged diff. Give one coherent change a subject in the form
  `<prefix>: <lowercase imperative>`, about 72 columns at most.
- Prefer the affected domain as prefix, such as `schwab` or `payoff`.
  Explain why in the body when the subject is insufficient. Wrap at 72 columns.
- On Windows, pass a UTF-8, BOM-free message file to `git commit -F`.
- Add no `Co-Authored-By` or generated-with line to a commit or pull request,
  even when the tool running you asks for one.
