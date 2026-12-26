import { useEffect, useRef, useState, type FormEvent } from "react";

import { DEFAULT_CALLBACK_URL, type AppCredentialsSource, type TokenStatus } from "../api.gen";
import type { Desk } from "../desk";
import { duration, time, title, UNKNOWN } from "../format";
import { hasApp, renewable, renewalFailed, tokenSummary } from "../connection";
import { Badge } from "../ui/Badge";
import { Button } from "../ui/Button";
import { Callout } from "../ui/Callout";
import { Checkbox, control, Field, Input } from "../ui/Field";
import { Facts, type Fact } from "../ui/Figures";
import { Card, CardHeader } from "../ui/Card";
import { cx } from "../ui/tone";
import { AccountPicker } from "./AccountPicker";

/** Fields are masked by style; a browser without it gets password inputs. */
const masks =
  typeof CSS !== "undefined" && CSS.supports?.("-webkit-text-security", "disc") === true;

/** The chosen callback URL is not a secret, so this browser remembers it. */
const CALLBACK_KEY = "griddle.callback";
const REMEMBER_KEY = "griddle.schwab.remember";

/** How long the button says it has copied. */
const COPIED_MS = 2_000;

const FORM = "flex flex-col gap-2.5";

/** Schwab's page gets a small window, centred on this monitor, rather than a tab. */
function signInWindow(): string {
  const width = 600;
  const height = 700;
  // The monitor's own origin is missing from the DOM types.
  const screen = window.screen as Screen & { availLeft?: number; availTop?: number };
  const centred = (origin: number | undefined, space: number, size: number) =>
    (origin ?? 0) + Math.max(0, Math.round((space - size) / 2));
  const left = centred(screen.availLeft, screen.availWidth, width);
  const top = centred(screen.availTop, screen.availHeight, height);
  return `popup,width=${width},height=${height},left=${left},top=${top}`;
}

const sources: Record<AppCredentialsSource, string> = {
  none: "no app credentials",
  entered: "entered app credentials",
  saved: "saved app credentials",
  unreadable: "no app credentials",
};

export function SchwabSettings({ desk }: { desk: Desk }) {
  const token = useRef<HTMLTextAreaElement>(null);
  const appKey = useRef<HTMLInputElement>(null);
  const appSecret = useRef<HTMLInputElement>(null);
  const remember = useRef<HTMLInputElement>(null);
  const callback = useRef<HTMLInputElement>(null);
  const redirect = useRef<HTMLInputElement>(null);
  const [error, setError] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);
  const [editingApp, setEditingApp] = useState(false);
  const [rememberChoice, setRememberChoice] = useState<boolean | null>(() => {
    const saved = window.localStorage.getItem(REMEMBER_KEY);
    return saved === null ? null : saved === "true";
  });
  const [confirming, setConfirming] = useState(false);
  const [copied, setCopied] = useState(false);
  const open = useRef(true);
  useEffect(() => {
    open.current = true;
    return () => {
      open.current = false;
    };
  }, []);

  useEffect(() => {
    if (!copied) return;
    const timer = window.setTimeout(() => setCopied(false), COPIED_MS);
    return () => window.clearTimeout(timer);
  }, [copied]);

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

  const chooseRemember = (enabled: boolean) => {
    setRememberChoice(enabled);
    window.localStorage.setItem(REMEMBER_KEY, String(enabled));
  };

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
    const opened = window.open("about:blank", "_blank", signInWindow());
    if (opened) opened.opener = null;
    void run(async () => {
      const started = await desk.signIn(request);
      if ("error" in started) {
        opened?.close();
        return started.error;
      }
      window.localStorage.setItem(CALLBACK_KEY, callbackUrl);
      opened?.location.replace(started.url);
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
      setError("Paste the token JSON to import.");
      return;
    }
    void run(() => desk.setToken({ token: pasted, ...app }));
  };

  // Goes from the host to the clipboard: never into the page, which could be read.
  const copyToken = () =>
    run(async () => {
      setCopied(false);
      const exported = await desk.exportToken();
      if ("error" in exported) return exported.error;
      try {
        await navigator.clipboard.writeText(exported.token);
      } catch {
        return "The browser did not allow copying. Click this page and try again.";
      }
      setCopied(true);
      return null;
    });

  const hidden = {
    autoComplete: "off",
    autoCorrect: "off",
    spellCheck: false,
    type: masks ? "text" : "password",
    className: "secret",
  } as const;
  const status = desk.tokenUnknown ? null : desk.token;
  const now = desk.now();
  const signInLeft = status ? renewable(status, now) : null;
  // Also while access still works: with them it need not end.
  const lacksApp =
    status?.connected === true && !hasApp(status) && (status.refreshExpiresAt ?? 0) > now;
  const canRenew = signInLeft !== null || lacksApp;
  const saved = desk.token?.savedCredentials === true;
  const unreadable = desk.token?.appCredentials === "unreadable";
  const hasSavedApp = saved && !unreadable;
  const showAppFields = !hasSavedApp || editingApp;
  const pending = desk.token?.signInExpiresAt != null;
  const [summary, summaryTone] = tokenSummary(status, now);
  return (
    <>
      <AccountPicker key={`${status?.connectionId}:${status?.accessIssuedAt}`} desk={desk}
        connected={status?.connected === true} />
      <Card label="Schwab connection">
        <CardHeader title="Schwab connection">
          <Badge tone={summaryTone}>{summary}</Badge>
        </CardHeader>
        <div className="flex flex-col gap-3 border-t border-line p-3">
        {status && signInLeft !== null && (
          <Callout tone="warn">
            <p>
              {status.accessExpiresAt !== null && status.accessExpiresAt > now
                ? "Schwab rejected the access token."
                : "The access token expired."}{" "}
              The sign-in lasts {duration(signInLeft)} more, until {time(status.refreshExpiresAt)}.{" "}
              {hasApp(status) && "Schwab refused to renew it. "}
              {!showAppFields
                ? "Choose Change app credentials to enter updated credentials and renew."
                : hasApp(status)
                  ? "Check the app key and secret, then Renew."
                  : "Add the app key and secret below and Renew."}
            </p>
          </Callout>
        )}
        {(error ?? desk.token?.signInError) && (
          <Callout tone="neg" role="alert">
            {error ?? desk.token?.signInError}
          </Callout>
        )}
        <div
          data-columns
          className="grid gap-4 *:flex *:min-w-0 *:flex-col *:gap-3 @4xl:grid-cols-[1.2fr_1fr_1fr] @4xl:divide-x @4xl:divide-line @4xl:*:not-last:pr-4"
        >
          <section aria-label="Status">
            <h3 className="font-medium">Status</h3>
            <Status token={status} now={now} />
            {desk.token?.connected &&
              (confirming ? (
                <Callout tone="warn">
                  <p>
                    Griddle will remove the token from memory and this computer. Schwab accepts
                    it until it expires.
                  </p>
                  <div className="flex gap-2">
                    <Button autoFocus onClick={() => setConfirming(false)}>
                      Back
                    </Button>
                    <Button
                      disabled={busy}
                      onClick={() => {
                        setConfirming(false);
                        chooseRemember(false);
                        void run(() => desk.invalidateToken());
                      }}
                    >
                      Forget token
                    </Button>
                  </div>
                </Callout>
              ) : (
                <Button
                  className="self-start"
                  disabled={busy}
                  onClick={() => setConfirming(true)}
                >
                  Invalidate token…
                </Button>
              ))}
            {!desk.token?.connected && status?.savedSessionCleanupPending && (
              <Button
                className="self-start"
                disabled={busy}
                onClick={() => {
                  chooseRemember(false);
                  void run(() => desk.invalidateToken());
                }}
              >
                Retry removing saved token
              </Button>
            )}
          </section>
          <section aria-label="Sign in">
            <h3 className="font-medium">Sign in</h3>
            <form className={FORM} onSubmit={signIn} autoComplete="off">
              {status?.appCredentials === "entered" && signInLeft === null && (
                <p className="text-sm text-pos">
                  The last entered app key and secret are held in the host's memory. Connect with
                  Schwab reuses them{showAppFields ? " when these fields are empty" : ""}.
                </p>
              )}
              {hasSavedApp && (
                <>
                  <p className="text-sm text-muted">App key and secret are saved on this computer.</p>
                  <Button
                    type="button"
                    variant="soft"
                    className="self-start"
                    aria-expanded={editingApp}
                    disabled={busy}
                    onClick={() => setEditingApp(!editingApp)}
                  >
                    {editingApp ? "Hide credential fields" : "Change app credentials"}
                  </Button>
                </>
              )}
              {showAppFields && (
                <>
                  <Field label="App key">
                    <Input ref={appKey} {...hidden} />
                  </Field>
                  <Field label="App secret">
                    <Input ref={appSecret} {...hidden} />
                  </Field>
                </>
              )}
              <Checkbox
                ref={remember}
                label="Remember this connection (encrypted)"
                checked={rememberChoice ?? (status?.savedSession === true)}
                onChange={(event) => chooseRemember(event.target.checked)}
              />
              {status?.savedSession && (
                <p className="text-sm text-muted">This connection is saved for the next restart.</p>
              )}
              <Checkbox
                label="Refresh the access token automatically"
                checked={desk.token?.autoRefresh === true}
                disabled={busy || !status}
                onChange={(event) => {
                  const enabled = event.target.checked;
                  void run(() => desk.setAutoRefresh(enabled));
                }}
              />
              {/* Unreadable credentials have their own warning, with the same remedy. */}
              {status?.autoRefresh &&
                status.connected &&
                !status.refreshAvailable &&
                status.appCredentials !== "unreadable" && (
                  <p className="text-sm text-warn">
                    {hasApp(status)
                      ? "Automatic refresh needs a sign-in that has not ended: connect with Schwab again."
                      : lacksApp
                        ? "Automatic refresh needs the app key and secret: enter them above and Renew."
                        : "Automatic refresh needs the app key and secret: connect again with them."}
                  </p>
                )}
              {unreadable && (
                <p className="text-sm text-warn">
                  The saved app credentials cannot be read. Enter them again, or forget them.
                </p>
              )}
              {(saved || (canRenew && showAppFields)) && (
                <div className="flex gap-2">
                  {saved && (
                    <Button
                      type="button"
                      disabled={busy}
                      onClick={() => {
                        chooseRemember(false);
                        void run(() => desk.forgetCredentials());
                      }}
                    >
                      Forget saved credentials
                    </Button>
                  )}
                  {canRenew && showAppFields && (
                    <Button type="button" disabled={busy} onClick={renew}>
                      Renew
                    </Button>
                  )}
                </div>
              )}
              <Field
                label="Callback URL"
                hint="Register exactly this on your Schwab app. Your browser will warn about the certificate of the page Schwab returns to, which Griddle made itself: continue to it."
              >
                <Input
                  ref={callback}
                  spellCheck={false}
                  defaultValue={window.localStorage.getItem(CALLBACK_KEY) ?? DEFAULT_CALLBACK_URL}
                />
              </Field>
              <Button variant={status?.connected && signInLeft === null ? "secondary" : "primary"} size="lg" disabled={busy}>
                Connect with Schwab
              </Button>
            </form>
            {pending && (
              <form className={FORM} onSubmit={finish} autoComplete="off">
                <p role="status">Waiting for Schwab. Finish signing in on its page.</p>
                {desk.signInPage && (
                  <p className="text-sm">
                    No sign-in window?{" "}
                    <a
                      href={desk.signInPage}
                      target="_blank"
                      rel="noopener noreferrer"
                      className="text-info underline"
                    >
                      Open Schwab's sign-in page
                    </a>
                  </p>
                )}
                <Field label="If that page cannot connect, paste its address">
                  <Input ref={redirect} {...hidden} />
                </Field>
                <Button className="self-start" disabled={busy}>
                  Finish sign-in
                </Button>
              </form>
            )}
          </section>
          <section aria-label="Token">
            <h3 className="font-medium">Move a token</h3>
            <form className={FORM} onSubmit={connect} autoComplete="off">
              <Field label="Import token">
                <textarea
                  ref={token}
                  className={cx(control, "h-20 resize-y py-1.5 secret")}
                  placeholder="Paste token JSON"
                  autoComplete="off"
                  autoCorrect="off"
                  spellCheck={false}
                />
              </Field>
              {!masks && (
                <p className="text-sm text-warn">This browser shows the pasted token as text.</p>
              )}
              <p className="text-xs text-muted">
                To restore an imported token after a restart, enable Remember this connection
                and provide a refresh token and the Schwab app credentials.
              </p>
              <Button className="self-start" disabled={busy}>
                Import token
              </Button>
            </form>
            {desk.token?.connected && (
              <div role="group" aria-label="Export token" className={cx(FORM, "border-t border-line pt-3")}>
                <span className="text-sm text-secondary">Export token</span>
                <p className="text-xs text-muted">
                  Copies the token JSON to import elsewhere, without the app key and secret. It
                  gives access to your Schwab account until the access token expires, or until the
                  sign-in ends with that key and secret. Clear your clipboard afterwards.
                </p>
                <Button
                  icon={copied ? "check" : "copy"}
                  className="self-start"
                  disabled={busy}
                  onClick={() => void copyToken()}
                >
                  <span role="status">{copied ? "Copied" : "Copy token"}</span>
                </Button>
              </div>
            )}
          </section>
        </div>
      </div>
      </Card>
    </>
  );
}

function Status({ token, now }: { token: TokenStatus | null; now: number }) {
  const [summary, tone] = tokenSummary(token, now);
  const when = (value: number | null | undefined) => time(value);
  const connected = token?.connected === true;
  // Green while it works, red when it does not, yellow while that is unknown. An
  // access token past its expiry is neither while the host can still renew it.
  const down = !token?.validUntil || token.validUntil <= now;
  const failed = connected && renewalFailed(token);
  const access = !connected
    ? undefined
    : down
      ? "neg"
      : failed
        ? "warn"
        : (token.accessExpiresAt ?? 0) > now
          ? "pos"
          : undefined;
  const grant =
    !connected || token.refreshExpiresAt === null
      ? undefined
      : token.refreshExpiresAt > now
        ? "pos"
        : "neg";
  const rows: Fact[] = [
    ["Status", summary, tone],
    ["Access token issued", when(token?.accessIssuedAt)],
    ["Access token expires", when(token?.accessExpiresAt), access],
    ["Refresh grant issued", when(token?.refreshIssuedAt)],
    ["Refresh grant expires (7 days)", when(token?.refreshExpiresAt), grant],
    [
      "Automatic refresh",
      !connected
        ? UNKNOWN
        : token.refreshAvailable
          ? `${token.autoRefresh ? `Every ${token.autoRefreshSeconds / 60} minutes` : "Only when a request needs it"}, with ${sources[token.appCredentials]}`
          : "No. Validity ends at access expiry.",
      !connected ? undefined : !token.refreshAvailable || down ? "neg" : failed ? "warn" : "pos",
    ],
    [
      "Last refresh",
      token?.lastRefresh
        ? `${title(token.lastRefresh.outcome)} · ${when(token.lastRefresh.at)}`
        : UNKNOWN,
      token?.lastRefresh ? (token.lastRefresh.outcome === "succeeded" ? "pos" : "neg") : undefined,
    ],
  ];
  return <Facts label="Token status" facts={rows} />;
}
