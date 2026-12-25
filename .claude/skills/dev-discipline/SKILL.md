---
name: dev-discipline
description: Preserves invariants and verifies changes on the intended candidate. Use before changing code or running its checks.
---

# Development discipline

- Trace a reachable input before adding a guard or knob. Search existing code,
  then the standard library, dependencies, and lower layers for reusable logic.
  Preserve validation and regression coverage.
- Read the enclosing type and trace callers. Find every consumer of changed
  signatures, fields, enums, serialized shapes, or defaults. Update affected
  callers and tests together. Delete superseded implementations in the same
  refactor and avoid compatibility shims for internal callers.
- Make each new guard's test fail when the guard is disabled. Restore the guard
  and rerun. Use `verus-verification` for proof changes.
- Verify at lane boundaries. Confirm the tree, candidate, binary, and test
  count. Rebuild before diagnosing a missing test or conflicting result.
  Compare a repeatable surprise against the unchanged base.
- Check the build exit before using a test command that skips compilation.
  Ensure restored files get fresh modification times. Keep commands attached
  or collect their final exit status.
- Fix warnings. Keep necessary lint exceptions in the owning crate's lint
  configuration with a reason.
- Run the full check tier from [toolchain.md](../../../docs/toolchain.md)
  before landing. Report the candidate, commands, scope, results, and gaps.
  Record new reproducible traps in the owning skill and update existing rules
  before adding another.
