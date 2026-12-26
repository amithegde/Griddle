import { routes, type ApiError, type ErrorCode, type SessionResponse } from "./api.gen";

export const READ_TIMEOUT_MS = 5_000;
export const WRITE_TIMEOUT_MS = 15_000;
/** The host works through a batch order by order, and Schwab may take its time over each. */
export const BATCH_TIMEOUT_MS = 180_000;
const SESSION_KEY = "griddle.session";

export class HostError extends Error {
  readonly status: number | null;
  readonly code: ErrorCode | null;

  constructor(message: string, status: number | null = null, code: ErrorCode | null = null) {
    super(message);
    this.status = status;
    this.code = code;
  }

  /**
   * A structured client error refuses the request. A server or transport
   * failure can happen after the host has recorded a submission.
   */
  get rejected(): boolean {
    return (
      this.code !== null &&
      this.code !== "conflict" &&
      this.status !== null &&
      this.status >= 400 &&
      this.status < 500 &&
      this.status !== 408
    );
  }
}

export interface Api {
  get<T>(route: string, query?: Record<string, string | number>): Promise<T>;
  post<T>(route: string, body: unknown): Promise<T>;
  delete<T>(route: string): Promise<T>;
}

export class HttpApi implements Api {
  constructor(
    private readonly session: string,
    private readonly ended: () => void,
    private readonly send: typeof fetch = (input, init) => fetch(input, init),
  ) {}

  get<T>(route: string, query?: Record<string, string | number>): Promise<T> {
    const search = query
      ? `?${new URLSearchParams(Object.entries(query).map(([key, value]) => [key, String(value)]))}`
      : "";
    return this.request("GET", route + search, undefined, READ_TIMEOUT_MS);
  }

  post<T>(route: string, body: unknown): Promise<T> {
    const batch = route === routes.BATCH_PREVIEW || route === routes.BATCH_SUBMIT;
    return this.request("POST", route, JSON.stringify(body), batch ? BATCH_TIMEOUT_MS : WRITE_TIMEOUT_MS);
  }

  delete<T>(route: string): Promise<T> {
    return this.request("DELETE", route, undefined, WRITE_TIMEOUT_MS);
  }

  private async request<T>(
    method: string,
    path: string,
    body: string | undefined,
    timeout: number,
  ): Promise<T> {
    const headers: Record<string, string> = { authorization: `Bearer ${this.session}` };
    if (body !== undefined) headers["content-type"] = "application/json";
    let status: number;
    let text: string;
    try {
      const response = await this.send(path, {
        method,
        headers,
        body,
        credentials: "omit",
        cache: "no-store",
        redirect: "error",
        signal: AbortSignal.timeout(timeout),
      });
      status = response.status;
      text = await response.text();
    } catch {
      throw new HostError("The local host did not respond.");
    }
    if (status === 401) this.ended();
    if (status < 200 || status >= 300) {
      const error = parse<ApiError>(text);
      if (error?.code && typeof error.message === "string") {
        throw new HostError(error.message, status, error.code);
      }
      throw new HostError(`The local host returned HTTP ${status}.`, status);
    }
    if (status === 204) return undefined as T;
    const value = parse<T>(text);
    if (value === undefined) throw new HostError("The local host returned an invalid response.");
    return value;
  }
}

function parse<T>(text: string): T | undefined {
  try {
    return JSON.parse(text) as T;
  } catch {
    return undefined;
  }
}

/**
 * Trades a login code in the URL fragment for a session, or returns the one
 * already stored for this origin. The fragment is removed before any request.
 */
export async function signIn(
  location: Pick<Location, "hash" | "pathname">,
  history: Pick<History, "replaceState">,
  storage: Storage,
  send: typeof fetch = (input, init) => fetch(input, init),
): Promise<string | null> {
  const code = new URLSearchParams(location.hash.slice(1)).get("code");
  if (code !== null) {
    history.replaceState(null, "", location.pathname);
    try {
      const response = await send(routes.SESSION, {
        method: "POST",
        headers: { "content-type": "application/json" },
        body: JSON.stringify({ code }),
        credentials: "omit",
        cache: "no-store",
        redirect: "error",
        signal: AbortSignal.timeout(READ_TIMEOUT_MS),
      });
      if (response.ok) {
        const { sessionToken } = (await response.json()) as SessionResponse;
        storage.setItem(SESSION_KEY, sessionToken);
      }
    } catch {
      // A session stored earlier may still be valid.
    }
  }
  return storage.getItem(SESSION_KEY);
}

/** Removes this tab's session, leaving one a newer tab has stored. */
export function forgetSession(storage: Storage, session: string): void {
  if (storage.getItem(SESSION_KEY) === session) storage.removeItem(SESSION_KEY);
}
