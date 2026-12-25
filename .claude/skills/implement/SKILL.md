---
name: implement
description: Coordinates implementation and acceptance across work lanes. Use before implementing a scoped change.
---

# Implement

1. Define the outcome, acceptance checks, and file ownership. Keep bounded edits
   with the coordinator. Assign each delegated lane one Codex gpt-6.2-sol
   implementer with exclusive write access and its own worktree when lanes run
   concurrently. Serialize edits to shared files. Delegate one level deep.
2. Brief each implementer with its outcome, checks, worktree, base and target
   SHAs, owned files, and required skills. Keep the run open until its checks
   finish. Return the candidate commit or working diff, commands and exits,
   evidence, and unverified items.
3. Integrate one lane at a time. Run read-only validation on the exact
   candidate. Use a fresh, read-only Claude Opus reviewer under
   `perform-code-review`. Route fixes to the implementer and re-review fixes.
4. For substantive changes, run a second fresh, read-only Claude Opus review.
   Include the original brief, prior findings, and their dispositions.
5. Run final checks after the last edit. A changed diff requires fresh evidence.
   The coordinator owns scope, acceptance, integration, and authorized landing.
