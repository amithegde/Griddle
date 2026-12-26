---
name: new-worktree
description: Creates an isolated task worktree under .claude/worktrees/. Use before changing code, or when the worktree hook blocks an edit.
---

# New worktree

Code changes happen in a task worktree. The primary checkout takes only
Markdown changes and trivial ones: at most 10 uncommitted lines of code there
in total, whoever wrote them. Reading and analysis need no worktree. Reuse the
task's worktree if it has one.

```powershell
powershell -ExecutionPolicy Bypass -File scripts/new-worktree.ps1 -TaskName <kebab-case-name>
```

It branches from local `main` into `.claude/worktrees/<name>/`, inside the
repository. Create worktrees here, not in a temporary or user-profile
directory. If the session already runs in a linked worktree another tool made,
keep working there; landing takes its branch name, so give a detached worktree
a branch first.

## Codex

- The `workspace-write` sandbox keeps `.git` read-only. Request access outside
  it for `new-worktree.ps1`, git commits and `land-branch.ps1`.
- The hook needs [one-time trust](../../../docs/toolchain.md#codex-worktree-hook).
  Without it Codex skips the hook silently.

## Then

- Run every edit, build, test and git command for the task inside the worktree.
  Use absolute paths or `git -C <worktree>` when the shell is elsewhere.
- Read the other cards in the primary checkout's `.claude/agent-coordination/`,
  then list the paths you will edit on yours. Agree an order before editing a
  path someone else claimed.
- For work that spans sessions, keep `.agent/handoff.md` current.
- The worktree has its own `target/` and `web/node_modules`, so its first build
  is cold. Do not share a target directory between checkouts: Cargo can then
  reuse another checkout's binaries.
- Before `run.cmd`, check that no host is on port 17345. `run.cmd` opens a
  running host instead of starting yours, and you would test the wrong build.
  Never stop the user's host.

## Primary checkout

Uncommitted changes there belong to the user or another agent. Do not stash,
reset, check out, clean or commit them. Commit a Markdown or trivial change
made there by naming your own files.

`.agent/allow-primary-edits` in the primary checkout turns the hook off for 24
hours. Only the user decides to create it.

## Next

Commit on the task branch, then [land-branch](../land-branch/SKILL.md).
