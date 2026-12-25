---
name: verus-verification
description: Verifies griddle-core functional behavior and maintains its trusted base. Use before changing verified code, specs, proofs, or trusted edges.
---

# Verus verification

- Put each `griddle-core` exec function in verifier scope and specify its full
  caller-visible behavior with `requires` and `ensures` as appropriate.
  Cover error results, boundary values, units, and state changes. Prove bounds
  and termination. Give loops invariants that establish the result.
- Establish each precondition at every real caller. Check untrusted inputs at
  runtime before entering verified code. Prove checked conversion, rounding,
  overflow behavior, and order state invariants wherever they apply.
- Use no `assume` or `admit`. Keep verified domain logic out of `external`
  and `external_body`. List every `external_body` and `assume_specification`
  by symbol in [trusted-base.md](../../../docs/trusted-base.md), with the
  assumed contract and a test that exercises it.
- Show each changed proof can fail. Mutate the implementation to violate the
  intended contract while preserving compilation, verify the expected proof
  failure, restore the implementation, and verify again. Record the mutation
  and failure location.
- Run the pinned `griddle-core` Verus command in
  [toolchain.md](../../../docs/toolchain.md). Check the tree, verified scope,
  and reported item count. Record verification and test results separately.
