---
name: perform-code-review
description: Reviews a change through evidence-based Rust, Verus, and web lanes. Use before accepting implementation or when asked for review.
---

# Perform code review

1. Stay read-only. Choose the explicit target, then staged changes, then the
   branch diff from its merge base. Record the base and candidate.
2. Map changed entry points to callers, invariants, boundary crossings, and
   checks. Read `code-review-focus-areas` for the boundaries crossed.
3. Reuse the candidate's recorded check results. Run only the check or probe
   that settles a finding.
   Investigate the lanes below. Try to refute each candidate by following the
   actual caller, guard, and error path. Drop findings without a concrete
   input, failing behavior, and consequence.
4. Lead with `Ship it`, `Fix first - N blocking`, or `Block - <reason>`.
   Give severity (Critical, High, Medium, Low), file and line, trigger, and
   effect. Mark findings CONFIRMED when traced or executed and PLAUSIBLE
   when a named check could settle them. Account for every lane and give a
   reason for each skip. Use structured findings when the tool supports them.

| Lane | Check |
| --- | --- |
| CORR | Units, signed quantities, rounding, overflow, expiry, state transitions |
| SPEC | Caller-visible postconditions and preconditions every real caller establishes |
| TRUST | Proof escape hatches, trusted-base entries and tests, runtime checks at unverified entry points |
| COVERAGE | Claimed logic inside Verus, actual verifier scope and item count, failing proof mutation |
| FLOAT | Finite inputs, numeric edge cases, quantization, and vector tolerances |
| RESIL | Partial data, disconnects, retry, cancellation, panic, and recoverability |
| TEST | [write-tests](../write-tests/SKILL.md): a missed scenario, or a test that would pass with the defect in place |
| CONTRACT | HTTP, broker, persistence, configuration, and compatibility |
| WEB | Review, submit, cancel, stale, and unknown states in `web/`; no pricing, payoff, order, or money rules beyond formatting and chart scaling; generated types current |
| UX | [ux-design](../ux-design/SKILL.md) for a visible change: shared components, theme tokens, charts, keyboard, empty and unknown states |
| AUTH | Browser sign-in, session and API token scope, Host and Origin checks, response headers, the Schwab callback listener |
| SECRET | The Schwab token stays in host memory and leaves only through the export route; app credentials reach disk only encrypted and on request; neither reaches logs, errors, any other response, or browser storage |
| HYGIENE | Dead paths, duplication, and warnings |
| GAP | Missing wiring, callers, or acceptance requirements |
