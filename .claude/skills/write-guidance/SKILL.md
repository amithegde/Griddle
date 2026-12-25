---
name: write-guidance
description: Keeps agent guidance concise and actionable. Use before creating or editing agent instructions.
---

# Write guidance

Before editing a skill, AGENTS.md, CLAUDE.md, or a doc for agents, identify the
behavior to change and locate the file that owns the rule.

- [ ] Write instructions and observable checks. Cut filler, history, and
  defaults already supplied by the tool or runtime.
- [ ] Keep each rule in one place. Link to the owning file when another workflow
  needs it. Keep domain facts and fixtures in their technical specs.
- [ ] Give each skill an ASCII trigger description. Match the name to its
  directory and mirror its name and description in the pointer.
- [ ] Keep AGENTS.md under 60 lines, each canonical skill under 80, and each
  standalone agent guide under 100. Keep CLAUDE.md to one import line.
- [ ] Check links, trigger descriptions, and pointer paths before handing back.
