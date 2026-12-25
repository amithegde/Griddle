import { useEffect, useState, type FormEvent } from "react";

import type { Job, JobId, JobOutcome, JobRun, JobSetting, JobTrigger } from "../api.gen";
import type { Desk } from "../desk";
import { clockTime, elapsed, parseQuantity, time, title, UNKNOWN } from "../format";

const names: Record<JobId, [name: string, does: string]> = {
  orderTracking: [
    "Order tracking",
    "Reconciles sends with unknown outcome and reads open orders.",
  ],
  tokenRefresh: [
    "Token refresh",
    "Renews the Schwab access token before it expires. Pause and Resume are the automatic refresh setting.",
  ],
};

const triggers: Record<JobTrigger, string> = {
  scheduled: "Scheduled",
  manual: "Manual",
  onDemand: "On demand",
};

/** The outcome is always written out; its color only repeats it. */
const tones: Record<JobOutcome, string> = { succeeded: "pos", failed: "neg", skipped: "muted" };

export function Jobs({ desk }: { desk: Desk }) {
  const board = desk.jobs;
  useEffect(() => {
    board.open();
    return () => board.close();
  }, [board]);
  return (
    <main className="jobs" aria-label="Jobs">
      <div className="job-list">
        {board.actionError && (
          <p className="neg" role="alert">
            {board.actionError}
          </p>
        )}
        {board.readError && (
          <p className="warn" role="alert">
            {board.readError} What is shown may be old.
          </p>
        )}
        {board.jobs === null && !board.readError && <p className="muted">Loading jobs…</p>}
        {board.jobs?.map((job) => (
          <JobCard key={job.id} desk={desk} job={job} />
        ))}
      </div>
      <History key={board.selected} desk={desk} />
    </main>
  );
}

function schedule(job: Job): string {
  const every = `Every ${job.intervalSeconds.value} s`;
  return job.leadMinutes
    ? `${every}, renewing ${job.leadMinutes.value} min before expiry`
    : every;
}

function nextRun(job: Job): string {
  if (job.running) return "Running now";
  if (!job.enabled) return "None while paused";
  return time(job.nextRunAt);
}

function JobCard({ desk, job }: { desk: Desk; job: Job }) {
  const board = desk.jobs;
  const [name, does] = names[job.id];
  const [editing, setEditing] = useState(false);
  const last = job.lastRun;
  const toggle = () => {
    // Pausing order tracking stops more than a schedule, so it is asked first.
    if (job.enabled && job.id === "orderTracking") desk.ask({ kind: "pauseTracking" });
    else void board.setSchedule(job.id, { enabled: !job.enabled });
  };
  return (
    <section className="panel job" aria-label={name}>
      <div className="side-title">
        <strong>{name}</strong>
        <span className={`badge ${job.enabled ? "pos" : "warn"}`}>
          {job.running ? "Running" : job.enabled ? "Active" : "Paused"}
        </span>
      </div>
      <p className="secondary">{does}</p>
      <dl className="job-facts">
        <div>
          <dt>Schedule</dt>
          <dd>{schedule(job)}</dd>
        </div>
        <div>
          <dt>Last result</dt>
          <dd>
            {last ? (
              <>
                <span className={tones[last.outcome]}>{title(last.outcome)}</span>
                {` · ${time(last.lastStartedAt)} · ${last.summary}`}
              </>
            ) : (
              "Not run yet"
            )}
          </dd>
        </div>
        <div>
          <dt>Next run</dt>
          <dd>{nextRun(job)}</dd>
        </div>
      </dl>
      <div className="actions">
        <button
          className="button"
          disabled={board.busy || job.running}
          onClick={() => {
            board.select(job.id);
            void board.runNow(job.id);
          }}
        >
          Run now
        </button>
        <button className="button" disabled={board.busy} onClick={toggle}>
          {job.enabled ? "Pause" : "Resume"}
        </button>
        <button className="button" aria-expanded={editing} onClick={() => setEditing(!editing)}>
          Edit schedule
        </button>
        <span className="spacer" />
        <button
          className="button"
          aria-pressed={board.selected === job.id}
          onClick={() => board.select(job.id)}
        >
          History
        </button>
      </div>
      {editing && <ScheduleForm desk={desk} job={job} close={() => setEditing(false)} />}
    </section>
  );
}

function ScheduleForm({ desk, job, close }: { desk: Desk; job: Job; close: () => void }) {
  // Starts from the schedule as it was when opened; polls do not overwrite typing.
  const [seconds, setSeconds] = useState(() => String(job.intervalSeconds.value));
  const [lead, setLead] = useState(() => String(job.leadMinutes?.value ?? ""));
  const [error, setError] = useState<string | null>(null);
  const save = async (event: FormEvent) => {
    event.preventDefault();
    const intervalSeconds = parseQuantity(seconds);
    const leadMinutes = job.leadMinutes ? parseQuantity(lead) : null;
    if (intervalSeconds === null || (job.leadMinutes && leadMinutes === null)) {
      setError("Enter whole numbers.");
      return;
    }
    setError(null);
    // The host holds the bounds and says why it refuses.
    if (await desk.jobs.setSchedule(job.id, { intervalSeconds, leadMinutes })) close();
  };
  const field = (
    label: string,
    value: string,
    change: (value: string) => void,
    bounds: JobSetting,
  ) => (
    <label>
      {label}
      <input
        className="input"
        inputMode="numeric"
        autoComplete="off"
        value={value}
        onChange={(event) => change(event.target.value)}
      />
      <span className="muted small">
        {bounds.min} to {bounds.max}
      </span>
    </label>
  );
  return (
    <form className="job-schedule" aria-label="Schedule" onSubmit={(event) => void save(event)}>
      {field("Interval (seconds)", seconds, setSeconds, job.intervalSeconds)}
      {job.leadMinutes &&
        field("Renew before expiry (minutes)", lead, setLead, job.leadMinutes)}
      <div className="actions">
        <button className="button" disabled={desk.jobs.busy}>
          Save
        </button>
        <button
          type="button"
          className="button"
          onClick={() => {
            desk.jobs.dismissError();
            close();
          }}
        >
          Cancel
        </button>
      </div>
      {error && (
        <p className="neg" role="alert">
          {error}
        </p>
      )}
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
    <section className="panel job-history" aria-label="History">
      <div className="side-head">
        <strong>History · {names[selected][0]}</strong>
      </div>
      {runs === null ? (
        <p className="empty">{desk.jobs.readError ? UNKNOWN : "Loading history…"}</p>
      ) : runs.length === 0 ? (
        <p className="empty">No runs recorded.</p>
      ) : (
        <ul className="runs">
          {runs.map((run) => (
            <Run key={run.id} run={run} open={open.has(run.id)} toggle={() => toggle(run.id)} />
          ))}
        </ul>
      )}
    </section>
  );
}

function Run({ run, open, toggle }: { run: JobRun; open: boolean; toggle: () => void }) {
  return (
    <li>
      <button className="run" aria-expanded={open} onClick={toggle}>
        <span className={tones[run.outcome]}>{title(run.outcome)}</span>
        <span>
          {time(run.startedAt)}
          {run.runs > 1 && (
            <span className="muted small">
              {` ×${run.runs}, latest ${time(run.lastStartedAt)}`}
            </span>
          )}
        </span>
        <span className="run-summary">{run.summary}</span>
        <span className="muted small">
          {triggers[run.trigger]} · {elapsed(run.durationMs)}
        </span>
      </button>
      {open &&
        (run.steps.length === 0 ? (
          <p className="run-steps muted">No steps.</p>
        ) : (
          <ol className="run-steps">
            {run.steps.map((step, index) => (
              <li key={index}>
                <span className="muted">{clockTime(step.at)}</span>
                <span className={step.error ? "neg" : undefined}>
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
