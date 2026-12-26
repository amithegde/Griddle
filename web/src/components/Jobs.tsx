import { useEffect, useState, type FormEvent } from "react";

import type { Job, JobId, JobNeed, JobOutcome, JobRun, JobTrigger } from "../api.gen";
import type { Desk } from "../desk";
import { clockTime, elapsed, parseQuantity, time, title, UNKNOWN } from "../format";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Card, CardHeader, Empty } from "../ui/Card";
import { Field, Input } from "../ui/Field";
import { Facts } from "../ui/Figures";
import { cx, toneText, type Tone } from "../ui/tone";

const names: Record<JobId, [name: string, does: string]> = {
  orderTracking: [
    "Order tracking",
    "Reconciles sends with unknown outcome and reads open orders.",
  ],
  tokenRefresh: [
    "Token refresh",
    "Renews the Schwab access token, which lasts 30 minutes, before it expires. Pause and Resume are the automatic refresh setting.",
  ],
  telemetryCleanup: [
    "Telemetry cleanup",
    "Deletes the host's logs and traces after 4 working days, and its metrics after a month.",
  ],
  positionPriceCapture: [
    "Position price capture",
    "Records option leg prices for confirmed positions during regular market hours.",
  ],
};

/** What each interval is shown and typed in. */
const units: Record<JobId, [seconds: number, short: string, name: string]> = {
  orderTracking: [1, "s", "seconds"],
  tokenRefresh: [60, "min", "minutes"],
  telemetryCleanup: [3600, "h", "hours"],
  positionPriceCapture: [60, "min", "minutes"],
};

const needs: Record<JobNeed, string> = {
  connection: "Waiting for a Schwab connection.",
  appCredentials:
    "Waiting for the app key and secret: Schwab renews a token only with them. Add them under Schwab in the sidebar.",
  signIn: "Waiting for a new sign-in: this token cannot be renewed. Connect under Schwab in the sidebar.",
  marketClosed: "Waiting for regular option market hours.",
  marketHours: "Waiting for Schwab to report option market hours.",
};

const triggers: Record<JobTrigger, string> = {
  scheduled: "Scheduled",
  manual: "Manual",
  onDemand: "On demand",
};

/** The outcome is always written out; its color only repeats it. */
const tones: Record<JobOutcome, Tone> = { succeeded: "pos", failed: "neg", skipped: "muted" };

export function Jobs({ desk }: { desk: Desk }) {
  const board = desk.jobs;
  useEffect(() => {
    board.open();
    return () => board.close();
  }, [board]);
  return (
    <div className="grid items-start gap-gutter @3xl:grid-cols-[minmax(300px,38%)_minmax(0,1fr)]">
      <div className="flex flex-col gap-gutter @3xl:sticky @3xl:top-0 @3xl:max-h-[100cqh] @3xl:overflow-y-auto">
        {board.actionError && (
          <Callout tone="neg" role="alert">
            {board.actionError}
          </Callout>
        )}
        {board.readError && (
          <Callout tone="warn" role="alert">
            {board.readError} What is shown may be old.
          </Callout>
        )}
        {board.jobs === null && !board.readError && <p className="text-muted">Loading jobs…</p>}
        {board.jobs?.map((job) => (
          <JobCard key={job.id} desk={desk} job={job} />
        ))}
      </div>
      <History key={board.selected} desk={desk} />
    </div>
  );
}

function schedule(job: Job): string {
  const [seconds, short] = units[job.id];
  return `Every ${job.intervalSeconds.value / seconds} ${short}`;
}

function nextRun(job: Job): string {
  if (job.running) return "Running now";
  if (!job.enabled) return "None while paused";
  if (job.waitingFor) return "None while waiting";
  return time(job.nextRunAt);
}

function JobCard({ desk, job }: { desk: Desk; job: Job }) {
  const board = desk.jobs;
  const [, does] = names[job.id];
  const name = job.name;
  const [editing, setEditing] = useState(false);
  const [renaming, setRenaming] = useState(false);
  const [draft, setDraft] = useState("");
  const last = job.lastRun;
  const toggle = () => {
    // Pausing order tracking stops more than a schedule, so it is asked first.
    if (job.enabled && job.id === "orderTracking") desk.ask({ kind: "pauseTracking" });
    else void board.setSchedule(job.id, { enabled: !job.enabled });
  };
  return (
    <Card label={name} data-job={job.id}>
      <CardHeader title={name}>
        <Badge tone={job.enabled && !job.waitingFor ? "pos" : "warn"}>
          {job.running
            ? "Running"
            : !job.enabled
              ? "Paused"
              : job.waitingFor
                ? "Waiting"
                : "Active"}
        </Badge>
      </CardHeader>
      <div className="flex flex-col gap-2 px-3 pb-3">
        <p className="text-sm text-secondary">{does}</p>
        {job.waitingFor && <p className="text-warn">{needs[job.waitingFor]}</p>}
        <Facts
          facts={[
            ["Schedule", schedule(job)],
            [
              "Last result",
              last ? (
                <>
                  <span className={toneText[tones[last.outcome]]}>{title(last.outcome)}</span>
                  {` · ${time(last.lastStartedAt)} · ${last.summary}`}
                </>
              ) : (
                "Not run yet"
              ),
            ],
            ["Next run", nextRun(job)],
          ]}
        />
        <div className="flex flex-wrap gap-2">
          <Button
            disabled={board.busy || job.running || job.waitingFor !== null}
            onClick={() => {
              board.select(job.id);
              void board.runNow(job.id);
            }}
          >
            Run now
          </Button>
          <Button disabled={board.busy} onClick={toggle}>
            {job.enabled ? "Pause" : "Resume"}
          </Button>
          {job.intervalSeconds.min !== job.intervalSeconds.max && (
            <Button aria-expanded={editing} onClick={() => setEditing(!editing)}>
              Edit schedule
            </Button>
          )}
          <Button aria-expanded={renaming} onClick={() => { setDraft(name); setRenaming(!renaming); }}>
            Rename
          </Button>
          <Button
            className="ml-auto"
            variant="soft"
            aria-pressed={board.selected === job.id}
            onClick={() => board.select(job.id)}
          >
            History
          </Button>
        </div>
        {editing && <ScheduleForm desk={desk} job={job} close={() => setEditing(false)} />}
        {renaming && <form className="flex flex-wrap items-end gap-2" onSubmit={(event) => {
          event.preventDefault();
          void board.rename(job.jobId, draft).then((saved) => { if (saved) setRenaming(false); });
        }}>
          <Field label="Job name"><Input required maxLength={120} value={draft} onChange={(event) => setDraft(event.target.value)} /></Field>
          <Button type="submit" disabled={board.busy || !draft.trim()}>Save name</Button>
        </form>}
        <details className="text-xs text-muted">
          <summary className="cursor-pointer">Job identifier</summary>
          <code className="wrap-anywhere">{job.jobId}</code>
        </details>
      </div>
    </Card>
  );
}

function ScheduleForm({ desk, job, close }: { desk: Desk; job: Job; close: () => void }) {
  // Starts from the schedule as it was when opened; polls do not overwrite typing.
  const [unit, , unitName] = units[job.id];
  const { value, min, max } = job.intervalSeconds;
  const [interval, setInterval] = useState(() => String(value / unit));
  const [error, setError] = useState<string | null>(null);
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const typed = parseQuantity(interval);
    if (typed === null) {
      setError("Enter a whole number.");
      return;
    }
    setError(null);
    // The host holds the bounds and says why it refuses.
    if (await desk.jobs.setSchedule(job.id, { intervalSeconds: typed * unit })) close();
  };
  return (
    <form
      className="flex flex-col gap-3 border-t border-line pt-3"
      aria-label="Schedule"
      onSubmit={(event) => void save(event)}
    >
      <div className="grid grid-cols-2 gap-3">
        <Field label={`Interval (${unitName})`} hint={`${min / unit} to ${max / unit}`}>
          <Input
            inputMode="numeric"
            value={interval}
            onChange={(event) => setInterval(event.target.value)}
          />
        </Field>
      </div>
      {error && (
        <Callout tone="neg" role="alert">
          {error}
        </Callout>
      )}
      <div className="flex gap-2">
        <Button disabled={desk.jobs.busy}>Save</Button>
        <Button
          type="button"
          onClick={() => {
            desk.jobs.dismissError();
            close();
          }}
        >
          Cancel
        </Button>
      </div>
    </form>
  );
}

function History({ desk }: { desk: Desk }) {
  const { runs, selected } = desk.jobs;
  const [open, setOpen] = useState<ReadonlySet<number>>(() => new Set());
  const toggle = (id: number) => {
    const next = new Set(open);
    if (!next.delete(id)) next.add(id);
    setOpen(next);
  };
  return (
    <Card label="History" className="overflow-clip">
      <div className="sticky top-0 z-1 border-b border-line bg-surface">
        <CardHeader title={`History · ${desk.jobs.jobs?.find((job) => job.id === selected)?.name ?? names[selected][0]}`} />
      </div>
      {runs === null ? (
        <Empty>{desk.jobs.readError ? UNKNOWN : "Loading history…"}</Empty>
      ) : runs.length === 0 ? (
        <Empty>No runs recorded.</Empty>
      ) : (
        <ul className="divide-y divide-line">
          {runs.map((run) => (
            <Run key={run.id} run={run} open={open.has(run.id)} toggle={() => toggle(run.id)} />
          ))}
        </ul>
      )}
    </Card>
  );
}

function Run({ run, open, toggle }: { run: JobRun; open: boolean; toggle: () => void }) {
  return (
    <li data-run>
      <button
        className="grid w-full grid-cols-[76px_minmax(0,1fr)_auto] gap-x-3 gap-y-0.5 px-3 py-2 text-left hover:bg-hover focus-visible:-outline-offset-2 aria-expanded:bg-raised"
        aria-expanded={open}
        onClick={toggle}
      >
        <span className={cx("font-semibold", toneText[tones[run.outcome]])}>
          {title(run.outcome)}
        </span>
        <span>
          {time(run.startedAt)}
          {run.runs > 1 && (
            <span className="text-xs text-muted">
              {` ×${run.runs}, latest ${time(run.lastStartedAt)}`}
            </span>
          )}
        </span>
        <span className="text-right text-xs text-muted">
          {triggers[run.trigger]} · {elapsed(run.durationMs)}
        </span>
        <span className="col-start-2 wrap-anywhere text-secondary">{run.summary}</span>
      </button>
      {open && <p className="bg-raised px-3 pb-1 text-xs text-muted">{run.runId}</p>}
      {open &&
        (run.steps.length === 0 ? (
          <p className="bg-raised pr-3 pb-2 pl-[100px] text-muted">No steps.</p>
        ) : (
          <ol className="bg-raised pr-3 pb-2 pl-[100px]">
            {run.steps.map((step, index) => (
              <li key={index} className="flex gap-3">
                <span className="shrink-0 text-muted">{clockTime(step.at)}</span>
                <span className={cx(step.error && "text-neg")}>
                  {step.error && <strong>Error: </strong>}
                  {step.message}
                </span>
              </li>
            ))}
          </ol>
        ))}
    </li>
  );
}
