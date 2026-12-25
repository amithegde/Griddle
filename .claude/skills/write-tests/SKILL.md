---
name: write-tests
description: Plans test scenarios before code and writes tests that catch real defects. Use before writing or changing code or tests.
---

# Write tests

## Before code

1. Say what changes for the user, caller or broker, in one sentence each.
2. Walk the table and list the scenarios this change can reach.

   | Ask | Such as |
   | --- | --- |
   | Which values change the answer? | Zero, one, many; each side of a limit; negative, missing, unknown |
   | What can already be there? | A second leg, an old database row, a stored setting, a stale quote |
   | What can happen meanwhile? | A replaced token, a second click, a late reply, a symbol change |
   | What can fail? | Refusal, timeout, half an answer, no connection |
   | What must not change? | Other legs, the ticket, what the user typed, the saved token |
   | How does it end? | Release, cancel, close, restart, the next run |

3. Beside each scenario write the defect its test would catch. Drop it when the
   compiler, a Verus proof or an existing test already catches that defect.
4. Put each at the lowest level that can fail for that defect:

   | Behavior | Level |
   | --- | --- |
   | Math, parsing, geometry, scheduling | Unit test of a pure function. Extract one if the logic sits in a component or route |
   | Routes, storage, broker calls | `crates/host/tests` with the mock broker, through the HTTP route |
   | Web state and requests | `desk.test.ts` or `builder.test.ts` with `FakeApi` |
   | What a page shows and does | `components.test.tsx`, by role, name or `data-` attribute |
   | Overlap, clipping, looks | Test the geometry; then look at the built page. jsdom has no layout |

5. For a bug, write its test first and see it fail for the reported reason.

## The test

- Name the behavior and its condition: `keeps other legs still while one is
  dragged past them`, not `drag works`.
- Act as the user or caller does. Assert the outcome they see, what was sent
  or what was saved. Do not assert private state, call order or markup.
- Work out expected values by hand or from a specification. Never compute them
  with the code under test or paste in what it returned.
- Assert exact values. When the exact value does not matter, assert the
  property that does, for example that no two boxes overlap.
- Beside "nothing happened", show in the same test that the action can happen.
- One behavior a test, several inputs in a table. Keep only setup that matters
  to the outcome, and reuse the file's fixtures.
- Pause or inject the clock and wait for an event. Do not sleep to let work
  finish, or depend on another test, today's date or the network.

## Do not write

- Tests of a constant, a getter, a type, a library or a mock's own reply.
- A test that only says something renders, is defined or does not throw.
- Snapshots, class names, or full sentences of copy that carry no rule.
- A second test for the same defect. Extend the first one or replace it.
- A test loosened until it passes. Find out why it failed.

## Check

- [ ] Each listed scenario has a test or a reason it has none.
- [ ] For each test, name an edit to the code that would break it. If only
  deleting the feature would, strengthen it or drop it.
- [ ] A changed behavior changed its old test; no test asserts the old one.
- [ ] A failure message says what went wrong without a debugger.
