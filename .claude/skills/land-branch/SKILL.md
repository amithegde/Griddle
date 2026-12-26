---
name: land-branch
description: Lands a finished task branch on local main with linear history and removes its worktree. Use instead of git merge. Never pushes.
---

# Land a branch

Land when the change is committed, reviewed and the user's request covers it.
Run from the primary checkout:

```powershell
powershell -ExecutionPolicy Bypass -File scripts/land-branch.ps1 -TaskName <branch>
```

| Option | Effect |
| --- | --- |
| `-Mode squash -MessageFile <path>` | One commit on `main`, message per [commit-style](../commit-style/SKILL.md). Keep the file outside the worktree |
| `-SkipChecks` | Only if `.\check.cmd --full --base main` passed on this commit and `main` has not moved since |
| `-NoCleanup` | Keep the worktree and branch |

The script takes a lock, rebases the branch onto local `main`, runs
`check.ps1 --full` in its worktree and fast-forwards `main` to the checked
commit. It then removes the worktree and branch if the worktree is under
`.claude/worktrees/`. It never pushes, stashes or switches branches.

## When it stops

| Message | Do |
| --- | --- |
| Rebase conflicts | `git rebase main` in the worktree, resolve, check, land again |
| Checks failed | Fix in the worktree, commit, land again |
| The branch changed while checked | Commit what belongs, then land again |
| Could not fast-forward | `main` moved: land again. Primary files would be overwritten: ask their owner, leave them as they are |
| `origin/main` has commits local `main` lacks | Ask the user before updating `main` |
| Another landing is running | Retry after it finishes |

Publishing (`git push origin main`) needs the user's authorization. Never use
`git merge` without `--ff-only`, and never force-push `main`.
