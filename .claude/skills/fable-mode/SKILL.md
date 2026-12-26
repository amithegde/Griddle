---
name: fable-mode
description: Probes assumptions during multi-step work when a result could change the plan.
---

# Fable mode

1. Identify the unknown that would invalidate the most work. Probe it directly
   with the cheapest check that can change the plan.
2. Get one representative case through the full path before expanding coverage.
   After each probe, revise the next step if the evidence changes the plan.
3. After two failed fixes for the same symptom, test the diagnosis directly.
   When a check passes unexpectedly, verify it can see the case it claims to cover.
