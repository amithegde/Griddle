---
name: dev-discipline
description: Preserves invariants and verifies changes on the intended candidate. Use before changing code or running its checks.
---

# Development discipline

## Before code

- Work in a task worktree ([new-worktree](../new-worktree/SKILL.md)).
- For a business rule, state transition, or function others call, follow
  [write-contracts](../write-contracts/SKILL.md): state what it promises, then
  choose the type, proof, check, or test that enforces it.
- Follow [write-tests](../write-tests/SKILL.md): list the scenarios the change
  can reach and the test for each, then write code. Bug fixes start with a
  failing test. Hand the list to the reviewer with the change.

## Code

- Trace a reachable input before adding a guard or knob. Search existing code,
  then the standard library, dependencies, and lower layers for reusable logic.
  Preserve validation and regression coverage.
- Read the enclosing type and trace callers. Find every consumer of changed
  signatures, fields, enums, serialized shapes, or defaults. Update affected
  callers and tests together. Delete superseded implementations in the same
  refactor and avoid compatibility shims for internal callers.
- After changing `griddle-api`, regenerate the web types and update `web/`.
- Fix warnings. Keep necessary lint exceptions in the owning crate's lint
  configuration with a reason.

## Avoid

- Persisted shapes: give a new field a default or a migration, and test loading
  an old row.
- Dormant paths: before turning on a callback, flag, or feed state, test what
  it starts doing.
- Old data: mark it old and keep its fields. Never price or review from it,
  whatever feed it came from.
- False certainty: show a failed or pending read as unknown, not expired,
  offline, or sent. A refusal before send has its own error code.
- Blast radius: an optional feature's failure must not disable health, review,
  or cancel.
- Revocation: an in-flight operation must not restore or save anything the user
  replaced, invalidated, or forgot.
- Credentials: save one only after the provider accepts it.
- External values: ask for anything a provider must match exactly, such as a
  callback URL, and send that exact string.
- Time: display ET, decide dates on the ET calendar, and reload date-derived
  lists at ET midnight.
- Units: rescaling order quantities rescales the price with them.
- The user's processes: never stop or call their running host. Give a test host
  and the CLI an explicit port and a temporary `LOCALAPPDATA`.
- Generated files: ignore them in `.gitignore` before a tool creates them.

## Checks

- Run `.\check.cmd` while editing and `.\check.cmd --full --base main` before
  review or commit; `--base` also counts what the branch has committed. [toolchain.md](../../../docs/toolchain.md) lists the extra checks.
  Pass a check once per candidate, then rerun only what a later edit affects.
- Run long commands only when their result can change the next step. Apart
  from a task worktree's own `target/`, never build or prove into a new empty
  directory.
- Apart from bug fixes, prove a test fails without its guard only for order,
  auth, secret, and proof guards. Run that one test, restore the guard, and rerun it. Use
  `verus-verification` for proof changes.
- Check the build exit before using a test command that skips compilation.
  Ensure restored files get fresh modification times. Keep commands attached
  or collect their final exit status.
- Verify the tree, candidate, binary, and test count. Rebuild before diagnosing
  a missing test or conflicting result. Compare a repeatable surprise against
  the unchanged base.
- Report the candidate, commands, results, and gaps. Record a new reproducible
  trap here by updating a rule before adding one.
