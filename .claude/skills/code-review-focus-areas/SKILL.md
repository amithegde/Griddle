---
name: code-review-focus-areas
description: Supplies boundary-specific questions for Griddle reviews. Use to investigate boundaries a diff crosses.
---

# Code review focus areas

| Boundary | Lane | Ask |
| --- | --- | --- |
| Contract time | CORR | Which market date, calendar, timezone, DST offset, early close, root and settlement instant apply? |
| Order arithmetic | CORR | Are side, price tick, quantity ratio, multiplier, debit or credit, fee and partial-fill units consistent? |
| Proof entry | SPEC | Which facts does each caller need, and which facts does the runtime adapter establish before entry? |
| Trusted code | TRUST | Which external result is assumed and which named test checks the assumption? |
| Pricing | FLOAT | Can failed IV, non-finite inputs, or overflow reach core? Are modeled extrema marked as sampled? |
| Provider data | RESIL | How do nulls, sentinel Greeks, stale or delayed ticks, unknown status, retries and reconnects affect state? |
| Live execution | RESIL | Can crash, cancellation, fill race, or ambiguous response cause a second send or hide a fill? |
| Local HTTP | CONTRACT | Are Host, Origin, and bearer enforced on every route? Are requests bounded and previews bound to an immutable intent? |
| Browser to host | AUTH | Can a login code be replayed, outlive its window, or reach a log? Can a browser obtain the API token? Does a static or fallback response skip a header or check? |
| Schwab sign-in | AUTH | Can a callback reach the listener with another Host, path, or state, or outside a pending attempt? Can a cancelled or older exchange install a grant? Does the code, token, or app secret reach a log or response? |
| Schwab token | SECRET | Can the token or app credentials reach disk, logs, telemetry, errors, browser storage, or a response other than the export? Does a new span or event pass only listed attributes and fixed text? Can a late refresh or earlier preview survive removal or replacement? |
| Web app | WEB | Can an edit, stale feed, late response, double click, or reload send an unreviewed or second order? Does the page decide anything the host should? Is an unknown value shown as a number? |
| Storage | CONTRACT | Can concurrent requests, a partial write, or a persisted-shape change break replay or reconciliation? |
| UI and adapters | GAP | Does the normal API path enforce each invariant and expose pending or unknown execution state? |

Walk only crossed boundaries. Count callers, writers, and cardinality before
claiming a race or scaling problem. Use the existing mechanism when it covers
the path. Add a question when a real review missed the defect it would catch.
