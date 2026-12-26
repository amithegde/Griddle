---
name: write-contracts
description: States what code must guarantee before it is written and shapes the code so the guarantee can be checked. Use before writing or changing a business rule, state transition, or function that others call.
---

# Write contracts

A contract says what a function needs, what it promises, and what it leaves
alone. In `griddle-core` it is `requires` and `ensures`, under
[verus-verification](../verus-verification/SKILL.md). Elsewhere it is the types
and, for what they cannot say, a short doc comment.

## State the promise

1. Write it before the body, in the caller's terms: what the result means, not
   how it is computed or stored.
2. Attack it. What could a lazy implementation return and still keep it? Try
   always refusing, an empty list, an unchanged state, a swallowed failure.
   Add the clause that rules each one out.
3. Cover every ending: when each error occurs, each field of the new state, and
   what must not change.
4. State a rule the code does not already spell out. A spec that repeats the
   body repeats its mistakes. `claim_preview` matches its spec and also never
   replays `Ready`; `lifecycle_trace_safety` allows one send at most.
5. Say what is left open, such as order or rounding, so no caller relies on it.

## Enforce it at the first place that can hold it

1. A type: an enum variant for each state, a newtype for each unit, a private
   field behind a checked constructor.
2. A proof, for domain rules in `griddle-core`.
3. One runtime check where outside data enters, returning the checked type.
4. A test, under [write-tests](../write-tests/SKILL.md), for what remains.

## Shape the code for it

- Separate deciding from doing. The host gathers facts, a pure function
  decides, and the host commits the result.
- Rely on a callee's contract, not its body. If a caller needs more,
  strengthen the contract.
- Check the answer of a search, heuristic, or outside solver instead of
  trusting how it was found. Refuse or fall back when the check fails.
- Write the plain version first. Keep it as the test oracle if a faster one
  replaces it, under the same contract.
- For each loop or retry, know what holds on every pass and what shrinks until
  it stops. Include bounds and lengths that stay fixed.

## When a proof or test will not pass

- Ask whether the claim follows from the facts at that point. If not, fix the
  bug, or strengthen the invariant or the callee's promise. If so, split out
  the missing step as a lemma or a smaller function.
- Never weaken a promise, add a precondition, or drop a case to get a pass.
  Report the claim that stays open and why.

## Specs that say less than they seem

- A `requires` nobody can meet, or an `==>` whose left side is never true,
  proves anything. Name a real input that reaches each clause.
- Spec arithmetic never overflows. State the machine bound where it matters.
- In a spec, `unwrap` of `None`, an index out of range, and division by zero
  give an unknown value, not an error. Guard them. `recommends` is not enforced.

## Check

- [ ] Someone reading only the contract can predict every result.
- [ ] For each promise, a named proof or test fails when the body breaks it.
