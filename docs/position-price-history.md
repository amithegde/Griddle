# Position price history

## Goal

When a tracked Paper or Live position has confirmed option holdings, collect
the prices of those contracts every three minutes during their regular option
sessions. Keep historical observations after the position closes. Show each
attempt and its steps on the existing Jobs page.

## Queue and scheduling

The host holds an exclusive file lock on its data directory and serializes
each system job with a scheduler slot. One durable SQLite work item serves
all positions and retains the last scheduled start across restarts.

- The capture worker claims the due occurrence with its `run_` UUID. An
  unfinished claim becomes an interrupted run after a restart. The next
  scheduled run samples the current market. Missed occurrences are skipped.
- Commit observations and complete the claim in one SQLite transaction.
  One run writes at most one observation per position. Job history records
  the trigger, outcome, and steps separately. A saved observation keeps its
  run UUID after the rolling job history removes it.
- Manual and scheduled attempts share the same slot and session rules.
  Running by hand leaves the scheduled cadence as it was.

## Market and quotes

- Query Schwab's `marketdata/v1/markets` for today's Eastern market date using
  the shared client cache. Use the `regularMarket` windows for `option.EQO`
  and `option.IND`, from open inclusive to close exclusive. Distinguish
  known closures from unavailable hours and retry unavailable hours on a
  bounded interval. End eligibility at the contract's settlement cutoff
  when it comes before its product's close.
- The scheduler checks eligibility every three minutes. A capture requires
  at least one confirmed, unexpired leg in an open session. Outside the
  session there is no scheduled run or quote request. Recheck eligibility
  after asynchronous quote reads before committing.
- Deduplicate canonical OSI symbols across positions. Use fresh quotes from
  existing streamer subscriptions and bounded REST reads for misses. Record
  returned prices with their feed status and provider timestamp. Record an
  unavailable leg with null prices so readers can identify a gap.

## Observation and read contract

Each observation belongs to one position and stores the capture time, run
UUID, and the legs eligible at capture. Each leg stores its canonical symbol,
signed quantity, provider quote time, and nullable bid, ask, last, and mark
in the API's fixed-point price units, along with feed status. Reuse the host's fill-based inventory
for quantities. Recheck it and the Schwab session at write time. Position
history is available through a bounded cursor-based host API and the CLI.
Capture requires an active Schwab connection. After a host restart it resumes
when the user reconnects.

```powershell
griddle tracked-positions prices --position-id pos_... --limit 50
```

Pass the returned `nextBefore` as `--before` to read the next page.

## Acceptance

- A tracked position with confirmed legs produces a sample and a run with
  steps. The same contract across positions is quoted once per batch.
- Empty, closed, expired, and unconfirmed inventories produce no observations.
- Before open, at and after close, on holidays, and with unreported hours,
  the worker collects no quotes. Check different equity and index windows,
  early closes, and an expiration cutoff.
- Delayed, stale, and missing quotes retain their quality status. A slow read
  crossing close, a connection replacement, or a changed inventory cannot
  commit the original sample.
- A concurrent manual request cannot overlap a capture. Earlier databases
  migrate with job history intact and an interrupted claim is visible after
  restart.
