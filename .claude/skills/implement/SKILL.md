---
name: implement
description: Coordinates implementation and acceptance across work lanes. Use before implementing a scoped change.
---

# Implement

1. Define the outcome, its test scenarios
   ([write-tests](../write-tests/SKILL.md)), acceptance checks, and file
   ownership. Ask early for
   values only the user has. Keep bounded edits with the coordinator. Assign
   each delegated lane one implementer: Codex gpt-6.2-sol, or a Claude Sonnet
   subagent when Codex is unavailable or out of tokens. Give it exclusive write
   access to a task worktree ([new-worktree](../new-worktree/SKILL.md)), one per
   concurrent lane. Serialize edits to shared files. Delegate one level deep.
   For an architectural decision use [first-principles](../first-principles/SKILL.md).
   Use [fable-mode](../fable-mode/SKILL.md) when an unknown could invalidate
   several steps of the plan.
2. Brief each implementer with its outcome, checks, worktree, base
   and target SHAs, owned files, and required skills. Do not hold implementation
   for research it does not need. If a delegate shows no activity after a few
   minutes, read its thread and replace it.
3. Integrate one lane at a time. Review by risk:

   | Change | Review |
   | --- | --- |
   | Docs, guidance, config, copy, or a small local fix | Coordinator reads the diff |
   | Other code | One fresh, read-only Claude Opus reviewer under `perform-code-review` |
   | Order, auth, secret, persistence, or `griddle-core` behavior | Opus review, then a narrow Opus re-review if it found Critical or High |

4. Route all findings to the implementer in one batch. The coordinator reads
   small fix diffs; do not start another review round for them.
5. Run `.\check.cmd --full --base main` after the last edit. Do not repeat a check that
   already passed on the same candidate. The coordinator owns scope, acceptance,
   integration, and authorized [landing](../land-branch/SKILL.md).
