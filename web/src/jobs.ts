// What the Jobs page shows, read from the host while the page is open, and the
// changes it asks the host to make.
import { HostError, type Api } from "./api";
import {
  routes,
  type JobHistoryResponse,
  type JobId,
  type JobRun,
  type JobScheduleRequest,
  type JobsResponse,
  type RenameJobRequest,
  type RunJobRequest,
} from "./api.gen";

const POLL_MS = 3_000;

export class JobsBoard {
  jobs: JobsResponse["jobs"] | null = null;
  /** The job whose history is shown. */
  selected: JobId = "orderTracking";
  /** Null until the selected job's history has been read. */
  runs: JobRun[] | null = null;
  /** Why the last read failed; what is shown may be old. */
  readError: string | null = null;
  /** Why the last change was refused. */
  actionError: string | null = null;
  /** A change is on its way to the host. */
  busy = false;
  private watching = false;
  private reading = false;
  private lastRead: number | null = null;
  // Reads begun before a change or another selection are dropped.
  private generation = 0;

  constructor(
    private readonly api: Api,
    private readonly changed: () => void,
  ) {}

  open(): void {
    this.watching = true;
    this.actionError = null;
    void this.read();
  }

  close(): void {
    this.watching = false;
    this.lastRead = null;
  }

  /** Called several times a second, with a monotonic time. */
  tick(now: number): void {
    if (!this.watching) return;
    if (this.lastRead === null) this.lastRead = now;
    else if (now - this.lastRead >= POLL_MS) {
      this.lastRead = now;
      void this.read();
    }
  }

  async read(): Promise<void> {
    if (this.reading) return;
    this.reading = true;
    const generation = this.generation;
    const job = this.selected;
    try {
      const [listed, history] = await Promise.all([
        this.api.get<JobsResponse>(routes.JOBS),
        this.api.get<JobHistoryResponse>(routes.JOB_HISTORY, { job }),
      ]);
      if (generation === this.generation) {
        this.jobs = listed.jobs;
        this.runs = history.runs;
        this.readError = null;
      }
    } catch (error) {
      if (generation === this.generation) this.readError = message(error);
    }
    this.reading = false;
    this.changed();
    if (generation !== this.generation) await this.read();
  }

  /** Forgets a refusal the user has walked away from. */
  dismissError(): void {
    this.actionError = null;
    this.changed();
  }

  select(job: JobId): void {
    if (job === this.selected) return;
    this.selected = job;
    this.runs = null;
    this.generation += 1;
    this.changed();
    void this.read();
  }

  runNow(job: JobId): Promise<boolean> {
    const request: RunJobRequest = { job };
    return this.change(routes.RUN_JOB, request);
  }

  rename(job: string, name: string): Promise<boolean> {
    const request: RenameJobRequest = { job, name };
    return this.change(routes.RENAME_JOB, request);
  }

  /** Changes what is given and keeps the rest. */
  setSchedule(
    job: JobId,
    change: Partial<Omit<JobScheduleRequest, "job">>,
  ): Promise<boolean> {
    const request: JobScheduleRequest = {
      job,
      enabled: null,
      intervalSeconds: null,
      ...change,
    };
    return this.change(routes.JOB_SCHEDULE, request);
  }

  /** Whether the host took the change. */
  private async change(route: string, request: unknown): Promise<boolean> {
    if (this.busy) return false;
    this.busy = true;
    this.actionError = null;
    this.changed();
    let taken = true;
    try {
      const listed = await this.api.post<JobsResponse>(route, request);
      this.generation += 1;
      this.jobs = listed.jobs;
    } catch (error) {
      this.actionError = message(error);
      taken = false;
    }
    this.busy = false;
    this.changed();
    void this.read();
    return taken;
  }
}

function message(error: unknown): string {
  return error instanceof HostError ? error.message : "The local host did not respond.";
}
