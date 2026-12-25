import { useEffect, useRef, useState, type FormEvent } from "react";

import { DEFAULT_CALLBACK_URL, type AppCredentialsSource, type TokenStatus } from "../api.gen";
import type { Desk } from "../desk";
import { duration, time, title, UNKNOWN } from "../format";
import { renewable, tokenSummary } from "./Header";

/** Fields are masked by style; a browser without it gets password inputs. */
const masks =
  typeof CSS !== "undefined" && CSS.supports?.("-webkit-text-security", "disc") === true;

/** The chosen callback URL is not a secret, so this browser remembers it. */
const CALLBACK_KEY = "griddle.callback";

const sources: Record<AppCredentialsSource, string> = {
  none: "no app credentials",
  entered: "entered app credentials",
  saved: "saved app credentials",
  unreadable: "no app credentials",
};

export function TokenModal({ desk, close }: { desk: Desk; close: () => void }) {
  const token = useRef<HTMLTextAreaElement>(null);
  const appKey = useRef<HTMLInputElement>(null);
  const appSecret = useRef<HTMLInputElement>(null);
  const remember = useRef<HTMLInputElement>(null);
  const callback = useRef<HTMLInputElement>(null);
  const redirect = useRef<HTMLInputElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [confirming, setConfirming] = useState(false);
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);

  // The values are read once and the fields cleared before anything is sent.
  const take = (field: HTMLInputElement | HTMLTextAreaElement | null) => {
    const value = field?.value.trim() ?? "";
    if (field) field.value = "";
    return value === "" ? null : value;
  };

  const takeApp = () => ({
    appKey: take(appKey.current),
    appSecret: take(appSecret.current),
    remember: remember.current?.checked ?? false,
  });

  const run = async (change: () => Promise<string | null>) => {
    setBusy(true);
    setError(null);
    const failure = await change();
    if (open.current) {
      setBusy(false);
      setError(failure);
    }
  };

  const signIn = (event: FormEvent) => {
    event.preventDefault();
    const callbackUrl = callback.current?.value.trim() ?? "";
    const request = { ...takeApp(), callbackUrl };
    // Opened now, while the click still allows it, and cut off from this page.
    const tab = window.open("about:blank", "_blank");
    if (tab) tab.opener = null;
    void run(async () => {
      const started = await desk.signIn(request);
      if ("error" in started) {
        tab?.close();
        return started.error;
      }
      window.localStorage.setItem(CALLBACK_KEY, callbackUrl);
      tab?.location.replace(started.url);
      return null;
    });
  };

  const finish = (event: FormEvent) => {
    event.preventDefault();
    const address = take(redirect.current);
    if (address === null) setError("Paste the address of the page Schwab sent you to.");
    else void run(() => desk.completeSignIn(address));
  };

  const renew = () => {
    const { appKey: key, appSecret: secret, remember: keep } = takeApp();
    if (key === null || secret === null) setError("Enter the app key and app secret.");
    else void run(() => desk.addApp({ appKey: key, appSecret: secret, remember: keep }));
  };

  const connect = (event: FormEvent) => {
    event.preventDefault();
    const pasted = take(token.current);
    const app = takeApp();
    if (pasted === null) {
      setError("Paste the token JSON.");
      return;
    }
    void run(() => desk.setToken({ token: pasted, ...app }));
  };

  const hidden = {
    autoComplete: "off",
    autoCorrect: "off",
    spellCheck: false,
    type: masks ? "text" : "password",
    className: "input secret",
  } as const;
  const status = desk.tokenUnknown ? null : desk.token;
  const now = desk.now();
  const signInLeft = status ? renewable(status, now) : null;
  const saved = desk.token?.savedCredentials === true;
  const pending = desk.token?.signInExpiresAt != null;
  return (
    <div className="backdrop">
      <div className="dialog account-dialog" role="dialog" aria-modal="true" aria-label="Schwab connection">
        <div className="side-title">
          <strong>Schwab connection</strong>
          <button className="button" onClick={close}>
            Close
          </button>
        </div>
        <Status token={status} now={now} />
        {status && signInLeft !== null && (
          <p className="warnings">
            {status.accessExpiresAt !== null && status.accessExpiresAt > now
              ? "Schwab rejected the access token."
              : "The access token expired."}{" "}
            The sign-in lasts {duration(signInLeft)} more, until{" "}
            {time(status.refreshExpiresAt, "day")}.{" "}
            {status.appCredentials === "entered" || status.appCredentials === "saved"
              ? "Schwab refused to renew it: check the app key and secret, then Renew."
              : "Add the app key and secret below and Renew."}
          </p>
        )}
        {error && (
          <p className="neg" role="alert">
            {error}
          </p>
        )}
        {!error && desk.token?.signInError && (
          <p className="neg" role="alert">
            {desk.token.signInError}
          </p>
        )}
        <form onSubmit={signIn} autoComplete="off">
          <label>
            App key
            <input ref={appKey} {...hidden} />
          </label>
          <label>
            App secret
            <input ref={appSecret} {...hidden} />
          </label>
          <label className="check">
            <input ref={remember} type="checkbox" />
            Remember on this computer (encrypted)
          </label>
          {desk.token?.appCredentials === "unreadable" && (
            <p className="warn small">
              The saved app credentials cannot be read. Enter them again, or forget them.
            </p>
          )}
          {saved && (
            <>
              <p className="muted small">Saved credentials are used when these are empty.</p>
              <button
                type="button"
                className="button"
                disabled={busy}
                onClick={() => void run(() => desk.forgetCredentials())}
              >
                Forget saved credentials
              </button>
            </>
          )}
          {signInLeft !== null && (
            <button type="button" className="button" disabled={busy} onClick={renew}>
              Renew
            </button>
          )}
          <label>
            Callback URL
            <input
              ref={callback}
              className="input"
              autoComplete="off"
              spellCheck={false}
              defaultValue={window.localStorage.getItem(CALLBACK_KEY) ?? DEFAULT_CALLBACK_URL}
            />
          </label>
          <p className="muted small">
            Register exactly this on your Schwab app. Your browser will warn about the certificate
            of the page Schwab returns to, which Griddle made itself: continue to it.
          </p>
          <button className="button primary" disabled={busy} autoFocus>
            Connect with Schwab
          </button>
        </form>
        {pending && (
          <form onSubmit={finish} autoComplete="off">
            <p role="status">Waiting for Schwab. Finish signing in on its page.</p>
            {desk.signInPage && (
              <p className="small">
                No new tab?{" "}
                <a href={desk.signInPage} target="_blank" rel="noopener noreferrer">
                  Open Schwab's sign-in page
                </a>
              </p>
            )}
            <label>
              If that page cannot connect, paste its address
              <input ref={redirect} {...hidden} />
            </label>
            <button className="button" disabled={busy}>
              Finish sign-in
            </button>
          </form>
        )}
        <form onSubmit={connect} autoComplete="off">
          <label>
            Or paste token JSON
            <textarea
              ref={token}
              className="input secret"
              rows={3}
              autoComplete="off"
              autoCorrect="off"
              spellCheck={false}
            />
          </label>
          {!masks && <p className="warn small">This browser shows the pasted token as text.</p>}
          <p className="muted small">
            The token stays in the host's memory and is lost when the host stops. Without an app key
            and secret it cannot be refreshed.
          </p>
          <button className="button" disabled={busy}>
            Connect token
          </button>
        </form>
        {desk.token?.connected &&
          (confirming ? (
            <div className="warnings">
              <p>
                Griddle will forget the token. Schwab is not told and accepts it until it expires.
              </p>
              <div className="actions">
                <button className="button" autoFocus onClick={() => setConfirming(false)}>
                  Back
                </button>
                <button
                  className="button"
                  disabled={busy}
                  onClick={() => {
                    setConfirming(false);
                    void run(() => desk.invalidateToken());
                  }}
                >
                  Forget token
                </button>
              </div>
            </div>
          ) : (
            <button className="button" disabled={busy} onClick={() => setConfirming(true)}>
              Invalidate token…
            </button>
          ))}
      </div>
    </div>
  );
}

function Status({ token, now }: { token: TokenStatus | null; now: number }) {
  const [summary, tone] = tokenSummary(token, now);
  const when = (value: number | null | undefined) => time(value, "day");
  const connected = token?.connected === true;
  const rows: [string, string][] = [
    ["Access token issued", when(token?.accessIssuedAt)],
    ["Access token expires", when(token?.accessExpiresAt)],
    ["Refresh grant issued", when(token?.refreshIssuedAt)],
    ["Refresh grant expires (7 days)", when(token?.refreshExpiresAt)],
    [
      "Automatic refresh",
      !connected
        ? UNKNOWN
        : token.refreshAvailable
          ? `Yes, with ${sources[token.appCredentials]}`
          : "No. Validity ends at access expiry.",
    ],
    [
      "Last refresh",
      token?.lastRefresh
        ? `${title(token.lastRefresh.outcome)} · ${when(token.lastRefresh.at)}`
        : UNKNOWN,
    ],
  ];
  return (
    <dl className="token-status">
      <div>
        <dt>Status</dt>
        <dd className={tone}>{summary}</dd>
      </div>
      {rows.map(([name, value]) => (
        <div key={name}>
          <dt>{name}</dt>
          <dd>{value}</dd>
        </div>
      ))}
    </dl>
  );
}
