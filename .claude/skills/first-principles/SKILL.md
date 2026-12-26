---
name: first-principles
description: Derives a design for a new subsystem or an architectural decision from the outcome and constraints.
---

# First principles

1. State the observable outcome. Read the nearest implementation, its callers,
   and any prior attempts. Mark assumptions that could change the design.
2. Distinguish constraints the outcome requires from choices the current design
   happens to make. Check whether a borrowed design solves a constraint this
   project shares.
3. Consider approaches with different owners or mechanisms, including the
   smallest extension of existing code. For each viable approach, state the
   assumption it depends on and the cheapest check that could disprove it.
4. Choose using that evidence. Record the deciding constraint and one check
   that would make you revisit the choice.
