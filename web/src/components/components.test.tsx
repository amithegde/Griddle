// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeAll, beforeEach, describe, expect, it, vi } from "vitest";

import { HostError } from "../api";
import {
  routes,
  type AnalyzeRequest,
  type AnalyzeResponse,
  type BatchPreviewRequest,
  type CurveKind,
  type Job,
  type JobId,
  type JobRun,
  type OrderPreviewRequest,
  type PayoffCurve,
} from "../api.gen";
import {
  analysis,
  analyze,
  contract,
  expiration,
  flush,
  heldPosition,
  NOW,
  order,
  position,
  quote,
  ready,
  tokenStatus,
  workspace,
} from "../testing";
import { MirrorBars } from "../charts/MirrorBars";
import { restoreTheme } from "../theme";
import { Field, Input } from "../ui/Field";
import { App } from "./App";
import { tokenSummary } from "../connection";
import { openHome } from "../pages";
import { Settings } from "./Settings";
import { SchwabSettings } from "./SchwabSettings";

beforeAll(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  // Synthetic pointers are never active, so capturing one would throw.
  Element.prototype.setPointerCapture = () => {};
});

const mounted: (() => void)[] = [];
beforeEach(() => window.history.replaceState(null, "", "/#/builder"));
afterEach(() => {
  for (const unmount of mounted.splice(0)) act(unmount);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.localStorage.clear();
});

function render(node: ReactNode): HTMLElement {
  const host = document.body.appendChild(document.createElement("div"));
  const root = createRoot(host);
  act(() => root.render(node));
  mounted.push(() => {
    root.unmount();
    host.remove();
  });
  return host;
}

function button(host: HTMLElement, name: string): HTMLButtonElement {
  const found = [...host.querySelectorAll("button")].find((b) => b.textContent === name);
  if (!found) throw new Error(`No button ${name}`);
  return found;
}

const click = async (host: HTMLElement, name: string) => {
  await act(async () => {
    button(host, name).click();
    await flush();
  });
};

const account = (host: HTMLElement) =>
  host.querySelector<HTMLButtonElement>('[aria-label^="Schwab connection:"]')!;

/** The tone of each line of the token's status. */
const toneOf = (host: HTMLElement) =>
  [...host.querySelectorAll('[aria-label="Token status"] dd')].map((dd) => dd.getAttribute("data-tone"));

const TOKEN = '{"tokenDictionary":{"accessToken":"fake-access-value"}}';

function field(host: HTMLElement, label: string): HTMLInputElement {
  const found = [...host.querySelectorAll("label")].find((l) => l.textContent?.startsWith(label));
  const input = found?.control as HTMLInputElement | null | undefined;
  if (!input) throw new Error(`No field ${label}`);
  return input;
}

function fillApp(host: HTMLElement) {
  const key = field(host, "App key");
  const secret = field(host, "App secret");
  key.value = "fake-key";
  secret.value = "fake-secret";
  return [key, secret];
}

function paste(host: HTMLElement) {
  const token = field(host, "Import token");
  token.value = TOKEN;
  return [token, ...fillApp(host)];
}

/** Stands in for the window a browser opens. */
function openedTab() {
  const tab = { opener: window as Window | null, location: { replace: vi.fn() }, close: vi.fn() };
  const open = vi.spyOn(window, "open").mockReturnValue(tab as unknown as Window);
  return { tab, open };
}

const SCHWAB = "https://schwab.invalid/authorize?client_id=fake-key";

describe("secret settings", () => {
  const action = async (host: HTMLElement, name: string) => {
    const control = host.querySelector<HTMLButtonElement>(`button[aria-label="${name}"]`);
    if (!control) throw new Error(`No button ${name}`);
    await act(async () => { control.click(); await flush(); });
  };

  it("sends a masked API key once, clears the field, and removes the key only on confirmation", async () => {
    window.history.replaceState(null, "", "/#/settings/secrets");
    const { api, desk, storage } = workspace();
    const secret = "synthetic-openai-key";
    api.on("GET", routes.SECRETS, () => [
      { provider: "openAi", state: "missing" },
      { provider: "anthropic", state: "unreadable" },
    ]);
    api.on("POST", routes.SECRETS, () => ({ provider: "openAi", state: "saved" }));
    const remove = `${routes.SECRETS}?provider=openAi`;
    api.on("DELETE", remove, () => ({ provider: "openAi", state: "missing" }));
    const host = render(<Settings desk={desk} />);
    await act(flush);

    await action(host, "Add key for OpenAI");
    const input = field(host, "OpenAI API key");
    expect(input.type).toBe("password");
    expect(input.value).toBe("");
    input.value = secret;
    await click(host, "Save key");
    expect(input.value).toBe("");
    expect(host.innerHTML).not.toContain(secret);
    expect(storage.dump() + JSON.stringify(window.localStorage)).not.toContain(secret);
    expect(api.sent("POST", routes.SECRETS)).toEqual([{ provider: "openAi", value: secret }]);

    await action(host, "Replace key for OpenAI");
    expect(field(host, "OpenAI API key").value).toBe("");
    field(host, "OpenAI API key").value = "synthetic-discarded-key";
    await click(host, "Cancel");
    expect(api.sent("POST", routes.SECRETS)).toHaveLength(1);
    await action(host, "Remove key for OpenAI");
    expect(api.sent("DELETE", remove)).toHaveLength(0);
    await click(host, "Remove key");
    expect(api.sent("DELETE", remove)).toHaveLength(1);
    expect(host.querySelector('button[aria-label="Add key for OpenAI"]')).not.toBeNull();
    expect(host.textContent).toContain("Unreadable");
  });

  it("clears the key before sending and keeps the field empty after a refusal", async () => {
    window.history.replaceState(null, "", "/#/settings/secrets");
    const { api, desk } = workspace();
    api.on("GET", routes.SECRETS, () => [{ provider: "openAi", state: "saved" }]);
    const host = render(<Settings desk={desk} />);
    await act(flush);
    await action(host, "Replace key for OpenAI");
    const input = field(host, "OpenAI API key");
    input.value = "synthetic-refused-key ";
    let valueAtSend = input.value;
    api.on("POST", routes.SECRETS, () => {
      valueAtSend = input.value;
      throw new HostError("Remove leading or trailing whitespace from the API key", 400, "invalidRequest");
    });
    await click(host, "Save key");
    expect(valueAtSend).toBe("");
    expect(field(host, "OpenAI API key").value).toBe("");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("whitespace");
    expect(host.querySelector("[data-badge]")?.textContent).toBe("Saved");
  });

  it.each([false, true])("refreshes status after a lost removal response, with failed refresh %s", async (failRefresh) => {
    window.history.replaceState(null, "", "/#/settings/secrets");
    const { api, desk } = workspace();
    let removed = false;
    let failRead = failRefresh;
    api.on("GET", routes.SECRETS, () => {
      if (removed && failRead) throw new HostError("Could not read key status.");
      return [{ provider: "openAi", state: removed ? "missing" : "saved" }];
    });
    api.on("DELETE", `${routes.SECRETS}?provider=openAi`, () => {
      removed = true;
      throw new HostError("The local host did not respond.");
    });
    const host = render(<Settings desk={desk} />);
    await act(flush);
    await action(host, "Remove key for OpenAI");
    await click(host, "Remove key");
    if (failRefresh) {
      expect(host.querySelector("[data-badge]")).toBeNull();
      expect(host.querySelector('[role="alert"]')?.textContent).toBe("Could not read key status.");
      failRead = false;
      await click(host, "Retry");
    }
    expect(host.querySelector("[data-badge]")?.textContent).toBe("Not saved");
  });
});

function expectNoSecrets(storage: { dump(): string }) {
  for (const secret of ["fake-access-value", "fake-key", "fake-secret", "fake-code"]) {
    expect(document.body.innerHTML).not.toContain(secret);
    expect(storage.dump() + JSON.stringify(window.localStorage)).not.toContain(secret);
  }
}

describe("sign in with Schwab", () => {
  it("opens Schwab's page from the click, without an opener, and keeps no secret", async () => {
    const { api, desk, storage } = workspace();
    const { tab, open } = openedTab();
    // A second monitor, to the right of the first.
    vi.stubGlobal("screen", { availLeft: 1920, availTop: 0, availWidth: 1920, availHeight: 1040 });
    let openedBeforeReply = false;
    api.on("POST", routes.SIGN_IN, () => {
      openedBeforeReply = open.mock.calls.length === 1 && tab.opener === null;
      return { authorizeUrl: SCHWAB, expiresAt: NOW + 300_000 };
    });
    const host = render(<SchwabSettings desk={desk} />);
    const fields = fillApp(host);
    field(host, "Remember").checked = true;
    await click(host, "Connect with Schwab");

    expect(openedBeforeReply).toBe(true);
    expect(open).toHaveBeenCalledWith(
      "about:blank",
      "_blank",
      "popup,width=600,height=700,left=2580,top=170",
    );
    expect(tab.location.replace).toHaveBeenCalledWith(SCHWAB);
    expect(api.sent("POST", routes.SIGN_IN)).toEqual([
      {
        appKey: "fake-key",
        appSecret: "fake-secret",
        remember: true,
        callbackUrl: "https://127.0.0.1:8182",
      },
    ]);
    expect(fields.map((input) => input.value)).toEqual(["", ""]);
    expect(window.localStorage.getItem("griddle.callback")).toBe("https://127.0.0.1:8182");
    expect(storage.dump() + JSON.stringify(window.localStorage)).not.toContain("fake-");
    expect(document.body.innerHTML).not.toContain("fake-");
  });

  it("uses saved app credentials and only asks for replacements on request", async () => {
    const { api, desk, state } = workspace();
    const { tab } = openedTab();
    state.token = tokenStatus({ connected: false, savedCredentials: true, appCredentials: "saved" });
    await desk.poll();
    api.on("POST", routes.SIGN_IN, () => ({ authorizeUrl: SCHWAB, expiresAt: NOW + 300_000 }));
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).toContain("App key and secret are saved on this computer.");
    for (const name of ["App key", "App secret"]) {
      expect(() => field(host, name)).toThrow(`No field ${name}`);
    }
    await click(host, "Connect with Schwab");
    expect(tab.location.replace).toHaveBeenCalledWith(SCHWAB);
    expect(api.sent("POST", routes.SIGN_IN)).toEqual([{
      appKey: null, appSecret: null, remember: false, callbackUrl: "https://127.0.0.1:8182",
    }]);

    act(() => field(host, "Remember this connection").click());
    await click(host, "Connect with Schwab");
    expect(api.sent("POST", routes.SIGN_IN)[1]).toMatchObject({
      appKey: null, appSecret: null, remember: true,
    });

    await click(host, "Change app credentials");
    const fields = fillApp(host);
    await click(host, "Connect with Schwab");
    expect(api.sent("POST", routes.SIGN_IN)[2]).toEqual({
      appKey: "fake-key", appSecret: "fake-secret", remember: true, callbackUrl: "https://127.0.0.1:8182",
    });
    expect(fields.map((input) => input.value)).toEqual(["", ""]);
  });

  it("links to Schwab's page only while that attempt is pending", async () => {
    const { api, desk, state } = workspace();
    vi.spyOn(window, "open").mockReturnValue(null);
    const pending = (signInExpiresAt: number | null) =>
      tokenStatus({ connected: false, validUntil: null, signInExpiresAt });
    api.on("POST", routes.SIGN_IN, () => {
      state.token = pending(NOW + 300_000);
      return { authorizeUrl: SCHWAB, expiresAt: NOW + 300_000 };
    });
    await desk.poll();
    const host = render(<App desk={desk} />);
    const show = () => act(() => account(host).click());
    const link = () => host.querySelector<HTMLAnchorElement>('[aria-label="Schwab connection"] a');
    const poll = async (signInExpiresAt: number | null) => {
      state.token = pending(signInExpiresAt);
      await act(async () => {
        await desk.poll();
        await flush();
      });
    };
    show();
    await click(host, "Connect with Schwab");
    expect(link()!.href).toBe(SCHWAB);
    expect(link()!.rel).toBe("noopener noreferrer");
    // Saved credentials are the host's: the page sends none.
    expect(api.sent("POST", routes.SIGN_IN)).toMatchObject([{ appKey: null, appSecret: null }]);

    // Leaving Settings does not end the sign-in attempt.
    await navigate(() => host.querySelector<HTMLAnchorElement>('nav[aria-label="Settings tabs"] a[href="#/settings/general"]')!.click());
    show();
    expect(link()!.href).toBe(SCHWAB);

    // Another attempt took over, and then none is pending.
    await poll(NOW + 400_000);
    expect(host.textContent).toContain("Waiting for Schwab.");
    expect(link()).toBeNull();
    await poll(null);
    expect(link()).toBeNull();
  });

  it("closes the blank window and says why when the host will not start", async () => {
    const { api, desk } = workspace();
    const { tab } = openedTab();
    api.on("POST", routes.SIGN_IN, () => {
      throw new HostError("The callback port is in use.", 409, "conflict");
    });
    const host = render(<SchwabSettings desk={desk} />);
    await click(host, "Connect with Schwab");
    expect(tab.close).toHaveBeenCalledOnce();
    expect(tab.location.replace).not.toHaveBeenCalled();
    expect(host.querySelector('[role="alert"]')?.textContent).toBe("The callback port is in use.");
  });

  it("finishes from the pasted address and then updates by itself", async () => {
    const { api, desk, storage, state } = workspace();
    state.token = tokenStatus({ connected: false, validUntil: null, signInExpiresAt: NOW + 1 });
    api.on("POST", routes.SIGN_IN_REDIRECT, () => {
      return (state.token = tokenStatus({ connectionId: "signed-in" }));
    });
    await desk.poll();
    const host = render(<App desk={desk} />);
    act(() => account(host).click());
    expect(host.textContent).toContain("Waiting for Schwab.");

    const address = field(host, "If that page cannot connect");
    address.value = "https://127.0.0.1:8182/?code=fake-code";
    await click(host, "Finish sign-in");
    expect(api.sent("POST", routes.SIGN_IN_REDIRECT)).toEqual([
      { redirectUrl: "https://127.0.0.1:8182/?code=fake-code" },
    ]);
    expect(host.textContent).not.toContain("Waiting for Schwab.");
    expectNoSecrets(storage);

    // A sign-in that completes on the host shows without any click.
    state.token = tokenStatus({ connectionId: "failed", signInError: "It expired." });
    await act(async () => {
      await desk.poll();
    });
    expect(host.textContent).toContain("It expired.");
  });

  it("colours what works and says the entered app key is still held", () => {
    const { desk } = workspace();
    desk.applyToken(tokenStatus({ refreshAvailable: true, appCredentials: "entered" }));
    const host = render(<SchwabSettings desk={desk} />);
    const tones = () => toneOf(host);
    expect(tones()).toEqual(["pos", null, "pos", null, "pos", "pos", null]);
    expect(host.textContent).toContain("held in the host's memory.");
  });

  it("shows no green for access that a renewal could not restore", () => {
    const { desk } = workspace();
    const unanswered = tokenStatus({
      refreshAvailable: true,
      appCredentials: "entered",
      lastRefresh: { at: NOW, outcome: "failed" },
    });
    desk.applyToken(unanswered);
    const host = render(<SchwabSettings desk={desk} />);
    const tones = toneOf(host);
    expect(tones).toEqual(["warn", null, "warn", null, "pos", "warn", "neg"]);
    expect(tokenSummary(unanswered, NOW)[1]).toBe("warn");
  });

  it("warns once a refresh ahead is refused while access still works", () => {
    const { desk } = workspace();
    const refused = tokenStatus({
      validUntil: NOW + 604_800_000,
      warnAt: NOW + 518_400_000,
      refreshAvailable: true,
      appCredentials: "entered",
      autoRefresh: true,
      lastRefresh: { at: NOW, outcome: "rejected" },
    });
    desk.applyToken(refused);
    const host = render(<SchwabSettings desk={desk} />);
    const tones = toneOf(host);
    expect(tones).toEqual(["warn", null, "warn", null, "pos", "warn", "neg"]);
    expect(tokenSummary(refused, NOW)).toEqual(["Sign-in 7d 0h", "warn"]);
  });

  it("forgets saved credentials", async () => {
    const { api, desk } = workspace();
    desk.applyToken(tokenStatus({ savedCredentials: true, appCredentials: "saved" }));
    api.on("DELETE", routes.SCHWAB_CREDENTIALS, () => tokenStatus());
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).toContain("App key and secret are saved on this computer.");
    await click(host, "Forget saved credentials");
    expect(api.sent("DELETE", routes.SCHWAB_CREDENTIALS)).toHaveLength(1);
    expect(host.textContent).not.toContain("Forget saved credentials");
    expect(field(host, "App key").value).toBe("");
    expect(field(host, "App secret").value).toBe("");
  });

  it("asks for credentials when the saved pair is unreadable", () => {
    const { desk } = workspace();
    desk.applyToken(tokenStatus({ savedCredentials: true, appCredentials: "unreadable" }));
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).toContain("The saved app credentials cannot be read.");
    expect(field(host, "App key").value).toBe("");
    expect(field(host, "App secret").value).toBe("");
  });

  it("identifies the credentials held in memory when a pair is also saved", () => {
    const { desk } = workspace();
    desk.applyToken(tokenStatus({ savedCredentials: true, appCredentials: "entered" }));
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).toContain("The last entered app key and secret are held in the host's memory.");
    expect(host.textContent).toContain("Connect with Schwab reuses them.");
    expect(host.textContent).toContain("App key and secret are saved on this computer.");
    expect(() => field(host, "App key")).toThrow("No field App key");
  });
});

const EXPIRED = tokenStatus({
  accessExpiresAt: NOW - 1,
  refreshExpiresAt: NOW + 3 * 86_400_000,
  validUntil: null,
  warnAt: null,
});

describe("an expired access token", () => {
  it("shows red and promises no reuse once a renewal is refused", () => {
    const { desk } = workspace();
    desk.applyToken({
      ...EXPIRED,
      refreshAvailable: true,
      appCredentials: "entered",
      savedCredentials: true,
      lastRefresh: { at: NOW, outcome: "rejected" },
    });
    const host = render(<SchwabSettings desk={desk} />);
    const tones = () => toneOf(host);
    expect(tones()).toEqual(["neg", null, "neg", null, "pos", "neg", "neg"]);
    expect(host.textContent).not.toContain("held in the host's memory. Connect");
    expect(host.textContent).not.toContain("are used when these are empty");

    const gone = workspace().desk;
    gone.applyToken(tokenStatus({ connected: false, validUntil: null }));
    const other = render(<SchwabSettings desk={gone} />);
    const rows = toneOf(other);
    expect(rows).toEqual(["neg", null, null, null, null, null, null]);
  });

  it("says how long the sign-in remains and that the app key renews it", async () => {
    const { api, desk, storage } = workspace();
    desk.applyToken(EXPIRED);
    api.on("POST", routes.TOKEN_APP, () =>
      tokenStatus({ refreshAvailable: true, appCredentials: "entered" }),
    );
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).toContain("The access token expired. The sign-in lasts 3d 0h more");
    expect(host.textContent).toContain("Add the app key and secret below and Renew.");

    await click(host, "Renew");
    expect(api.sent("POST", routes.TOKEN_APP)).toEqual([]);
    expect(host.textContent).toContain("Enter the app key and app secret.");
    fillApp(host);
    await click(host, "Renew");
    expect(api.sent("POST", routes.TOKEN_APP)).toEqual([
      { appKey: "fake-key", appSecret: "fake-secret", remember: false },
    ]);
    expect(host.textContent).not.toContain("The access token expired.");
    expectNoSecrets(storage);
  });
});

describe("header token", () => {
  it("separates an expired access token from an ended sign-in", () => {
    expect(tokenSummary(EXPIRED, NOW)).toEqual([
      "Access token expired · sign-in 3d 0h · add app key and secret to renew",
      "neg",
    ]);
    expect(tokenSummary({ ...EXPIRED, accessExpiresAt: NOW + 60_000 }, NOW)[0]).toMatch(
      /^Access token rejected · sign-in 3d 0h/,
    );
    expect(tokenSummary({ ...EXPIRED, appCredentials: "entered" }, NOW)[0]).toBe(
      "Renewal refused · check app key and secret",
    );
    expect(tokenSummary({ ...EXPIRED, refreshExpiresAt: NOW }, NOW)[0]).toBe("Sign-in expired");
    const none = { ...EXPIRED, refreshIssuedAt: null, refreshExpiresAt: null };
    expect(tokenSummary(none, NOW)[0]).toBe("Access token expired");
    // With app credentials the header counts the sign-in, not the access token.
    const refreshing = tokenStatus({
      accessExpiresAt: NOW - 1,
      validUntil: NOW + 3 * 86_400_000,
      warnAt: NOW + 2 * 86_400_000,
      refreshAvailable: true,
      appCredentials: "saved",
    });
    expect(tokenSummary(refreshing, NOW)).toEqual(["Sign-in 3d 0h", "pos"]);
  });

  it("puts lost access at the top of every page and opens the way to fix it", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    const alert = () =>
      host.querySelector<HTMLButtonElement>('header [role="status"] button')?.textContent;
    const shown = (over: Parameters<typeof tokenStatus>[0]) => {
      act(() => desk.applyToken(tokenStatus(over)));
      return alert();
    };
    expect(alert()).toBeUndefined();
    const over = { accessExpiresAt: NOW - 1, validUntil: null, warnAt: null };
    expect(shown({ ...over, refreshExpiresAt: NOW })).toBe("Sign-in expired");
    expect(shown({ ...over, refreshExpiresAt: NOW + 1, appCredentials: "saved" })).toBe(
      "Renewal refused",
    );
    // The host renews an expired access token by itself, so nothing is lost.
    const renewed = { refreshAvailable: true, appCredentials: "saved" as const };
    expect(shown({ ...renewed, accessExpiresAt: NOW - 1, validUntil: NOW + 1 })).toBeUndefined();
    // The banner says this one.
    expect(shown({ connected: false, validUntil: null })).toBeUndefined();
    expect(shown({ ...over, refreshExpiresAt: NOW + 1 })).toBe("Access token expired");
    await visit("#/jobs");
    expect(alert()).toBe("Access token expired");
    await click(host.querySelector("header")!, "Access token expired");
    expect(host.querySelector('[aria-label="Schwab connection"]')).not.toBeNull();
  });
});


describe("Schwab token settings", () => {
  it("sends what was pasted once and keeps none of it", async () => {
    const { api, desk, storage, state } = workspace();
    api.on("POST", routes.TOKEN, () => (state.token = tokenStatus({ connectionId: "pasted" })));
    const host = render(<SchwabSettings desk={desk} />);
    const fields = paste(host);
    expect(fields.map((input) => input.getAttribute("autocomplete"))).toEqual([
      "off",
      "off",
      "off",
    ]);

    await click(host, "Import token");

    expect(api.sent("POST", routes.TOKEN)).toEqual([
      { token: TOKEN, appKey: "fake-key", appSecret: "fake-secret", remember: false },
    ]);
    expect(fields.map((input) => input.value)).toEqual(["", "", ""]);
    expect(desk.token?.connectionId).toBe("pasted");
    for (const secret of ["fake-access-value", "fake-key", "fake-secret"]) {
      expect(document.body.innerHTML).not.toContain(secret);
      expect(storage.dump() + JSON.stringify(window.localStorage)).not.toContain(secret);
    }
  });

  it("clears the fields and shows the host's message when refused", async () => {
    const { api, desk } = workspace();
    api.on("POST", routes.TOKEN, () => {
      throw new HostError("The token JSON was not recognized.", 422, "invalidRequest");
    });
    const host = render(<SchwabSettings desk={desk} />);
    const fields = paste(host);
    await click(host, "Import token");
    expect(fields.map((input) => input.value)).toEqual(["", "", ""]);
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      "The token JSON was not recognized.",
    );
  });

  it("copies the token only when asked and shows none of it", async () => {
    const { api, desk, storage } = workspace();
    desk.applyToken(tokenStatus());
    const writeText = vi.fn<(text: string) => Promise<void>>().mockResolvedValue();
    vi.stubGlobal("navigator", { clipboard: { writeText } });
    api.on("POST", routes.TOKEN_EXPORT, () => ({ token: TOKEN }));
    const host = render(<SchwabSettings desk={desk} />);
    expect(api.sent("POST", routes.TOKEN_EXPORT)).toEqual([]);

    await click(host, "Copy token");
    expect(writeText).toHaveBeenCalledExactlyOnceWith(TOKEN);
    expect(button(host, "Copied")).toBeTruthy();
    expectNoSecrets(storage);

    writeText.mockRejectedValue(new Error(TOKEN));
    await click(host, "Copied");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("did not allow copying");
    expect(button(host, "Copy token")).toBeTruthy();
    expectNoSecrets(storage);
  });

  it("offers no export without a token", () => {
    const { desk } = workspace();
    desk.applyToken(tokenStatus({ connected: false, validUntil: null }));
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).not.toContain("Copy token");
  });

  it("invalidates only after a confirmation that names the limit of it", async () => {
    const { api, desk, state } = workspace();
    desk.applyToken(tokenStatus());
    api.on(
      "DELETE",
      routes.TOKEN,
      () =>
        (state.token = tokenStatus({ connectionId: "gone", connected: false, validUntil: null })),
    );
    const host = render(<SchwabSettings desk={desk} />);
    await click(host, "Invalidate token…");
    expect(api.sent("DELETE", routes.TOKEN)).toEqual([]);
    expect(host.textContent).toContain("accepts it until it expires");
    await click(host, "Forget token");
    expect(api.sent("DELETE", routes.TOKEN)).toHaveLength(1);
    expect(desk.token?.connected).toBe(false);
  });

  it("says validity ends at access expiry without app credentials", () => {
    const { desk } = workspace();
    desk.applyToken(tokenStatus());
    const host = render(<SchwabSettings desk={desk} />);
    expect(host.textContent).toContain("Validity ends at access expiry.");
  });
});

describe("header token", () => {
  it("counts down, warns near expiry and names the missing states", () => {
    expect(tokenSummary(null, NOW)).toEqual(["Token –", "muted"]);
    expect(tokenSummary(tokenStatus(), NOW)).toEqual(["Token 30:00", "pos"]);
    expect(tokenSummary(tokenStatus(), NOW + 1_500_000)).toEqual(["Token 5:00", "warn"]);
    expect(tokenSummary(tokenStatus({ refreshIssuedAt: null, refreshExpiresAt: null }), NOW + 1_800_000)).toEqual([
      "Access token expired",
      "neg",
    ]);
    expect(tokenSummary(tokenStatus({ connected: false }), NOW)).toEqual([
      "Not connected",
      "neg",
    ]);
  });
});

describe("workspace", () => {
  it("exposes cash and points and keeps Market on Day", async () => {
    const setup = await ready();
    const host = render(<App desk={setup.desk} />);
    expect(button(host, "Dollars").getAttribute("aria-pressed")).toBe("true");
    expect(field(host, "Limit per spread").value).toBe("1050.00");
    await click(host, "Points");
    expect(field(host, "Limit per spread").value).toBe("10.50");
    await click(host, "GTC");
    expect(button(host, "GTC").getAttribute("aria-pressed")).toBe("true");
    await click(host, "Market");
    expect(button(host, "Day").getAttribute("aria-pressed")).toBe("true");
    expect(button(host, "GTC").disabled).toBe(true);
    expect(() => field(host, "Limit per spread")).toThrow("No field Limit per spread");
  });

  it("shows the token as unknown, not expired, after one failed poll", async () => {
    const setup = await ready();
    const host = render(<App desk={setup.desk} />);
    setup.api.on("GET", routes.HEALTH, () => {
      throw new HostError("The local host did not respond.");
    });
    await act(async () => {
      await setup.desk.poll();
    });
    expect(account(host).getAttribute("aria-label")).toBe("Schwab connection: Token –");
    expect(account(host).querySelector("[data-beacon]")!.getAttribute("data-beacon")).toBe("muted");
  });

  it("repeats the order mode and warnings on review and shows an unknown outcome", async () => {
    const setup = await ready();
    setup.api.on("POST", routes.ORDER_SUBMIT, () => {
      throw new HostError("The local host did not respond.");
    });
    const host = render(<App desk={setup.desk} />);
    await click(host, "Review order");
    const side = host.querySelector<HTMLElement>("aside")!;
    expect(side.textContent).toContain("Order warnings");
    expect(side.textContent).toContain("Limit is below the market.");
    expect(side.querySelector('[aria-label="Order"] [data-badge]')?.textContent).toBe("Paper");
    expect(side.querySelector('[aria-label="Order"] h2')?.textContent).toBe("Review order");
    expect(document.activeElement).not.toBe(button(host, "Submit order"));

    expect(side.textContent).toContain("BTO1 · SPX 6000C 7/8/26");
    const pill = side.querySelector('[title="Buy to open"]')!;
    expect(pill.getAttribute("data-tone")).toBe("pos");
    await click(host, "Submit order");
    expect(side.textContent).toContain("Status unknown. Check your orders at Schwab before resubmitting.");
    expect(setup.api.sent("POST", routes.ORDER_SUBMIT)).toHaveLength(1);
  });

  it("leaves review on Escape and tells a first-time user to connect", async () => {
    const setup = await ready();
    const host = render(<App desk={setup.desk} />);
    await click(host, "Review order");
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(setup.desk.ticket.kind).toBe("editing");

    act(() => setup.desk.applyToken(tokenStatus({ connectionId: "none", connected: false })));
    expect(host.textContent).toContain("Sign in or import a token.");
  });
});

describe("builder", () => {
  // The chain lists 5995, 6000 and 6005; spot 6000 sits mid-line, 12px a strike.
  const line = (host: HTMLElement) => host.querySelector<HTMLElement>('[aria-label="Strike line"]')!;
  const menu = () => document.querySelector<HTMLElement>('[role="menu"]');
  const item = (name: string) =>
    [...menu()!.querySelectorAll<HTMLButtonElement>("button")].find(
      (b) => b.getAttribute("aria-label") === name || b.textContent!.startsWith(name),
    )!;
  const pointer = (target: Element, type: string, clientX: number, buttons = 1, pointerId = 1) =>
    act(() => {
      const event = new MouseEvent(type, { bubbles: true, clientX, button: 0, buttons });
      target.dispatchEvent(Object.assign(event, { pointerId }));
    });
  const tap = (target: Element, clientX: number) => {
    pointer(target, "pointerdown", clientX);
    pointer(target, "pointerup", clientX, 0);
  };
  const choose = (name: string) =>
    act(async () => {
      item(name).click();
      await flush();
    });
  const open = async () => {
    const setup = await ready();
    const host = render(<App desk={setup.desk} />);
    return { ...setup, host };
  };
  const chip = (host: HTMLElement, name: string) =>
    host.querySelector<HTMLButtonElement>(`[aria-label^="${name}"]`)!;

  it("adds the chosen contract at the clicked strike", async () => {
    const { host, desk } = await open();
    tap(line(host), 412);
    expect(menu()?.getAttribute("aria-label")).toBe("Add at 6005 · Jul 8");
    expect(document.activeElement).toBe(item("Buy Call"));
    await choose("Sell Put");
    expect(menu()).toBeNull();
    expect(desk.legs[1]?.order).toEqual({
      symbol: contract(6005, "put").symbol,
      quantity: 1,
      instruction: "sellToOpen",
    });
  });

  it("lights spot by its feed", async () => {
    const { host, desk } = await open();
    const light = () => line(host).querySelector("[data-spot]")?.getAttribute("data-spot");
    expect(light()).toBe("pos");
    act(() => {
      desk.underlying = quote("SPX", { feed: "stale" });
      desk.selectLeg(null);
    });
    expect(light()).toBe("warn");
  });

  it("opens a market review on stale quotes, with a warning and a disabled submit button", async () => {
    const { api, desk, host, state } = await open();
    const warning = "The estimate uses stale option quotes. Review again with live quotes to submit.";
    api.on<OrderPreviewRequest>("POST", routes.ORDER_PREVIEW, ({ trade, ticket }) => ({
      previewId: "preview-stale", createdAt: NOW, reviewExpiresAt: NOW + 30_000, trade, ticket,
      marketEstimate: { effect: "debit", price: 115_000 }, netDebitCents: 115_000,
      ...(state.feed === "stale" && { submitBlockedReason: warning }), warnings: [],
    }));
    await click(host, "Market");
    state.feed = "stale";
    await act(async () => { await desk.poll(); await flush(); });
    expect(button(host, "Review order").disabled).toBe(false);
    await click(host, "Review order");
    const ticket = host.querySelector('[aria-label="Order"]')!;
    expect(ticket.querySelector('[role="alert"]')?.textContent).toBe(warning);
    expect(ticket.textContent).toContain("11.50 points Debit");
    expect(button(host, "Submit order").disabled).toBe(true);

    state.feed = "live";
    await act(async () => { await desk.poll(); await flush(); await desk.submit(); });
    expect(button(host, "Submit order").disabled).toBe(true);
    expect(api.sent("POST", routes.ORDER_SUBMIT)).toEqual([]);
    await click(host, "Back");
    await click(host, "Review order");
    expect(button(host, "Submit order").disabled).toBe(false);
    await click(host, "Submit order");
    expect(api.sent("POST", routes.ORDER_SUBMIT)).toHaveLength(1);
  });

  /** What a chip covers from left to right, with the date that sticks out of it. */
  const covers = (element: HTMLElement): [number, number] => {
    const left = Number.parseFloat(element.style.left);
    const date = element.hasAttribute("data-leg") ? 8 : 0;
    return [left, left + Number.parseFloat(element.style.width) + date];
  };
  const above = (element: HTMLElement) => element.dataset.side === "above";
  /** The chips and the spot label that cover each other. */
  const overlaps = (host: HTMLElement) => {
    const boxes = [...line(host).querySelectorAll<HTMLElement>("[data-side]")];
    return boxes.flatMap((a, index) =>
      boxes
        .slice(index + 1)
        .filter((b) => {
          const [[fromA, toA], [fromB, toB]] = [covers(a), covers(b)];
          return above(a) === above(b) && fromA < toB && fromB < toA;
        })
        .map((b) => `${a.textContent} over ${b.textContent}`),
    );
  };

  it("moves what the position holds clear of the new order's legs", async () => {
    const { api, desk } = await ready();
    api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition()]);
    const host = render(<App desk={desk} />);
    await visit("#/builder?positionId=pos_fixture");
    await act(() => flush());
    const ghost = () => host.querySelector<HTMLElement>("[data-held]")!;
    const alone = ghost().style.left;
    act(() => desk.addLeg(contract(6005, "call"), "buyToOpen"));
    expect(ghost().style.left).not.toBe(alone);
    expect(overlaps(host)).toEqual([]);
    act(() => desk.clearLegs());
    expect(ghost().style.left).toBe(alone);
  });

  it("keeps the spot price and the legs around it clear of each other", async () => {
    const { host, desk } = await open();
    const label = () => line(host).querySelector<HTMLElement>("[data-spot-label]")!;
    const add = (...legs: [number, "call" | "put", "buyToOpen" | "sellToOpen"][]) =>
      act(async () => {
        for (const [strike, right, side] of legs) desk.addLeg(contract(strike, right), side);
        await flush();
      });
    // One leg, long and so above the line: the price has the other side.
    expect(label().textContent).toBe("SPX 6,000.00");
    expect(above(label())).toBe(false);
    expect(overlaps(host)).toEqual([]);

    // Spot is covered on both sides, and the neighbours are 12px apart.
    await add([6000, "put", "sellToOpen"]);
    expect(label().textContent).toBe("SPX 6,000.00");
    expect(overlaps(host)).toEqual([]);
    await add([5995, "put", "buyToOpen"], [6005, "call", "sellToOpen"]);
    expect(line(host).querySelectorAll("[data-leg]")).toHaveLength(4);
    expect(overlaps(host)).toEqual([]);
  });

  it("pans on a drag of 4px or more without opening the menu", async () => {
    const { host } = await open();
    const at = () => [...host.querySelectorAll("[data-tick]")].map((t) => t.getAttribute("transform"));
    pointer(line(host), "pointerdown", 400);
    pointer(line(host), "pointermove", 403);
    pointer(line(host), "pointerup", 403, 0);
    expect(menu()).not.toBeNull();
    act(() => {
      menu()!.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape", bubbles: true }));
    });
    expect(menu()).toBeNull();

    const before = at();
    pointer(line(host), "pointerdown", 400);
    pointer(line(host), "pointermove", 390);
    pointer(line(host), "pointerup", 390, 0);
    expect(menu()).toBeNull();
    expect(at()).not.toEqual(before);
  });

  it("changes a leg from its menu, which stays open for the quantity", async () => {
    const { host, desk } = await open();
    tap(chip(host, "Long 6000C"), 400);
    expect(menu()?.getAttribute("aria-label")).toBe("SPX 6000C 7/8/26");
    await choose("More contracts");
    expect(desk.legs[0]?.order.quantity).toBe(2);
    expect(menu()?.querySelector("output")?.textContent).toBe("2");
    await choose("Fewer contracts");
    expect(item("Fewer contracts").disabled).toBe(true);

    await choose("Switch to Sell");
    expect(menu()).toBeNull();
    expect(desk.legs[0]?.order.instruction).toBe("sellToOpen");
    tap(chip(host, "Short 6000C"), 400);
    await choose("Switch to Put");
    expect(desk.legs[0]?.order.symbol).toBe(contract(6000, "put").symbol);
    tap(chip(host, "Short 6000P"), 400);
    await choose("Change to close");
    expect(desk.legs[0]?.order.instruction).toBe("sellToClose");
    tap(chip(host, "Short 6000P"), 400);
    await choose("Exclude");
    expect(desk.legs[0]?.excluded).toBe(true);
    tap(chip(host, "Short 6000P"), 400);
    await choose("Change expiration");
    expect(menu()?.querySelector('button[title^="Wednesday,"]')).not.toBeNull();
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(menu()).toBeNull();
    tap(chip(host, "Short 6000P"), 400);
    await choose("Change expiration");
    const date = menu()?.querySelector<HTMLButtonElement>('button[title^="Wednesday,"]');
    act(() => date?.click());
    expect(menu()).toBeNull();
    expect(desk.selectedLeg).toBe(0);
    tap(chip(host, "Short 6000P"), 400);
    await choose("Remove");
    expect(desk.legs).toEqual([]);
    expect(menu()).toBeNull();
  });

  it("turns to the order of a leg opened or dragged on the strike line", async () => {
    const { host, desk } = await open();
    const [first] = desk.orders;
    await click(host, "Order");
    tap(line(host), 412);
    await choose("Sell Put");
    expect([desk.orders.length, desk.order === first]).toEqual([2, false]);
    expect(chip(host, "Short 6005P").getAttribute("aria-label")).toContain("order 2");

    tap(chip(host, "Long 6000C"), 400);
    expect([desk.order, desk.selectedLeg]).toEqual([first, 0]);
    await choose("Move to order 2");
    expect(desk.orders.map((each) => each.legs.length)).toEqual([2]);
    await act(async () => { desk.moveLeg(0, null); await flush(); });

    const other = chip(host, "Long 6000C");
    pointer(other, "pointerdown", 400);
    pointer(other, "pointermove", 388);
    pointer(other, "pointerup", 388, 0);
    expect(desk.orders.map((each) => each.legs.map((leg) => leg.contract.strike))).toEqual([
      [59_950_000], [60_050_000],
    ]);
  });

  it("drags a chip to a listed strike", async () => {
    const { host, desk } = await open();
    const leg = chip(host, "Long 6000C");
    pointer(leg, "pointerdown", 400);
    pointer(leg, "pointermove", 413);
    pointer(leg, "pointerup", 413, 0);
    expect(desk.legs[0]?.order.symbol).toBe(contract(6005, "call").symbol);
    expect(menu()).toBeNull();
  });

  it("keeps the other legs still while one is dragged past them", async () => {
    const { host, desk } = await open();
    await act(async () => {
      desk.addLeg(contract(5995, "call"), "buyToOpen");
      await flush();
      desk.selectLeg(0);
    });
    const other = () => chip(host, "Long 6000C");
    const moved = chip(host, "Long 5995C");
    const symbols = () => desk.legs.map((leg) => leg.order.symbol);
    const [there, from] = [other().style.left, moved.style.left];
    pointer(moved, "pointerdown", 380);
    const seen = [384, 388, 392, 396, 400, 404].map((at) => {
      pointer(moved, "pointermove", at);
      return [other().style.left, symbols()[0]];
    });
    expect(seen).toEqual(seen.map(() => [there, contract(6000, "call").symbol]));
    expect(symbols()[1]).toBe(contract(6005, "call").symbol);
    expect(moved.style.left).not.toBe(from);
    // It never took the contract it passed, so there was nothing to refuse.
    expect(desk.notice).toBeNull();
    expect(desk.selectedLeg).toBe(1);

    // Let go beside the other, it no longer covers it.
    pointer(moved, "pointerup", 404, 0);
    expect(symbols()).toEqual([contract(6000, "call").symbol, contract(6005, "call").symbol]);
    expect(overlaps(host)).toEqual([]);
  });

  /** Strikes from 5600 to 6400, so that legs can leave the 800px in view, and these legs. */
  const wide = async (...legs: [number, "call" | "put", "buyToOpen" | "sellToOpen"][]) => {
    const setup = workspace();
    const strikes = Array.from({ length: 161 }, (_, index) => 5600 + index * 5);
    setup.api.on("GET", routes.OPTION_CHAIN, () => ({
      symbol: "SPX",
      expiration,
      capturedAt: NOW,
      underlyingQuote: quote("SPX"),
      contracts: strikes.flatMap((strike) =>
        (["call", "put"] as const).map((right) => ({ contract: contract(strike, right), quote: null })),
      ),
    }));
    await setup.desk.poll();
    await flush();
    for (const [strike, right, side] of legs) setup.desk.addLeg(contract(strike, right), side);
    await flush();
    return { ...setup, host: render(<App desk={setup.desk} />) };
  };

  it("keeps a leg pinned at the edge still while another is dragged out of view", async () => {
    const { host, desk } = await wide([6100, "call", "sellToOpen"], [6300, "call", "sellToOpen"]);
    const pinned = () => chip(host, "Show Short 6300C").style.left;
    const before = pinned();
    pointer(chip(host, "Short 6100C"), "pointerdown", 640);
    pointer(line(host), "pointermove", 880);
    expect(desk.legs[0]?.order.symbol).toBe(contract(6200, "call").symbol);
    expect(chip(host, "Show Short 6200C")).not.toBeNull();
    expect(pinned()).toBe(before);
    expect(overlaps(host)).toEqual([]);
  });

  it("keeps a leg pinned at the edge clear of those in view, and scrolls to it", async () => {
    const { host } = await wide([5990, "put", "sellToOpen"], [6010, "call", "sellToOpen"]);
    pointer(line(host), "pointerdown", 600);
    pointer(line(host), "pointermove", 205);
    pointer(line(host), "pointerup", 205, 0);
    const pin = chip(host, "Show Short 5990P");
    expect(chip(host, "Short 6010C")).not.toBeNull();
    expect(overlaps(host)).toEqual([]);

    pin.focus();
    act(() => pin.click());
    expect(chip(host, "Short 5990P").dataset.leg).toBeDefined();
    // Its button is gone, so the keyboard goes on from the line.
    expect(document.activeElement).toBe(line(host));
  });

  it.each([
    ["is canceled", "pointercancel", 1],
    ["ended outside the window", "pointermove", 0],
  ])("lets go of a leg when the drag %s", async (_, type, buttons) => {
    const { host, desk } = await wide([6000, "call", "buyToOpen"], [6050, "call", "buyToOpen"]);
    const leg = chip(host, "Long 6000C");
    pointer(leg, "pointerdown", 400);
    pointer(leg, "pointermove", 508);
    expect(desk.legs[0]?.order.symbol).toBe(contract(6045, "call").symbol);
    expect(overlaps(host)).toHaveLength(1);
    pointer(leg, type, 508, buttons);
    expect(overlaps(host)).toEqual([]);
    pointer(leg, "pointermove", 640);
    expect(desk.legs[0]?.order.symbol).toBe(contract(6045, "call").symbol);
  });

  it("follows only the pointer that took the leg, whatever the wheel does", async () => {
    const { host, desk } = await wide([6000, "call", "buyToOpen"], [6050, "call", "sellToOpen"]);
    const symbols = () => desk.legs.map((leg) => leg.order.symbol);
    const wheel = () =>
      act(() => {
        const event = new WheelEvent("wheel", { deltaY: 120, bubbles: true, cancelable: true });
        line(host).dispatchEvent(event);
      });
    const place = () => chip(host, "Short 6050C").style.left;
    const before = place();
    const leg = chip(host, "Long 6000C");
    pointer(leg, "pointerdown", 400);
    pointer(leg, "pointermove", 424);
    wheel();
    expect(place()).toBe(before);
    // A second finger lands on the other leg and moves.
    pointer(chip(host, "Short 6050C"), "pointerdown", 520, 1, 2);
    pointer(line(host), "pointermove", 600, 1, 2);
    pointer(line(host), "pointerup", 600, 0, 2);
    expect(symbols()).toEqual([contract(6010, "call").symbol, contract(6050, "call").symbol]);
    pointer(leg, "pointermove", 448);
    pointer(leg, "pointerup", 448, 0);
    expect(symbols()).toEqual([contract(6020, "call").symbol, contract(6050, "call").symbol]);
    wheel();
    expect(place()).not.toBe(before);
  });

  it("does not select a leg for being dragged when none was selected", async () => {
    const { host, desk } = await open();
    act(() => desk.selectLeg(null));
    const leg = chip(host, "Long 6000C");
    pointer(leg, "pointerdown", 400);
    pointer(leg, "pointermove", 413);
    pointer(leg, "pointerup", 413, 0);
    expect(desk.legs[0]?.order.symbol).toBe(contract(6005, "call").symbol);
    expect(desk.selectedLeg).toBeNull();
  });

  it("disables a measure that has nothing to divide by", async () => {
    const setup = await ready();
    setup.api.on("POST", routes.ANALYZE, () => ({ ...analysis, maxLoss: { kind: "unbounded" } }));
    setup.desk.setScenario({ range: 2 });
    await analyze(setup);
    const host = render(<App desk={setup.desk} />);
    expect(button(host, "% of Max Risk").disabled).toBe(true);
    expect(button(host, "% of Max Risk").title).toBe("The maximum loss is unlimited.");
    expect(button(host, "Profit / Loss %").disabled).toBe(false);
  });
});

describe("the payoff chart", () => {
  const FRONT = NOW + 6 * 86_400_000;
  const curve = (kind: CurveKind, valuationAt: number, zero: number): PayoffCurve => ({
    kind,
    valuationAt,
    estimated: kind !== "frontExpiry",
    breakevens: [{ kind: "point", spot: zero * 10_000 }],
    points: [5900, zero, 6100].map((spot, index) => ({
      spot: spot * 10_000,
      profitLossCents: (index - 1) * 50_000,
    })),
  });
  /** A desk whose host values the asked date, and the dates it was asked for. */
  const modeled = async (dropped: CurveKind[] = [], over: Partial<AnalyzeResponse> = {}) => {
    const setup = workspace();
    const start = over.asOf ?? NOW;
    const asked: (number | null | undefined)[] = [];
    setup.api.on<AnalyzeRequest>("POST", routes.ANALYZE, ({ datePercent }) => {
      asked.push(datePercent);
      const at = start + ((FRONT - start) * (datePercent ?? 50)) / 100;
      return {
        ...analysis,
        frontExpiryAt: FRONT,
        ...over,
        curves: [
          curve("current", start, 5990),
          curve("projected", at, 6000 + (datePercent ?? 50) / 10),
          curve("later", at + ((FRONT - at) * 3) / 4, 6020),
          curve("frontExpiry", FRONT, 6030),
        ].filter((each) => !dropped.includes(each.kind)),
      };
    });
    await setup.desk.poll();
    await flush();
    setup.desk.addLeg(contract(6000, "call"), "buyToOpen");
    await analyze(setup);
    const host = render(<App desk={setup.desk} />);
    const chart = () => host.querySelector<HTMLElement>('[role="group"][aria-label="Payoff chart"]')!;
    const slider = host.querySelector<HTMLInputElement>('[aria-label="Valuation date"]')!;
    const slide = async (date: number | null) => {
      act(() => setup.desk.setScenario({ date }));
      await act(() => analyze(setup));
    };
    const names = () => [...chart().querySelectorAll("li")].map((li) => li.textContent);
    return { asked, chart, slider, slide, names };
  };

  it("starts now, over a later date and the expiration", async () => {
    const { asked, chart, slider, names } = await modeled();
    expect(asked.at(-1)).toBe(0);
    expect(slider.value).toBe("0");
    expect(slider.parentElement?.textContent).toContain("6d remaining");
    expect(names()).toEqual([
      "Now, Wed Jul 1 11:00 ET",
      "Sun Jul 5 23:00 ET (4d)",
      "Expiration (6d)",
    ]);
    // Its own breakeven, not the expiration's.
    expect(chart().textContent).toContain("6,000.00");
    expect(chart().textContent).not.toContain("6,030.00");
  });

  it("follows the date to the expiration, which it then shows alone", async () => {
    const { asked, chart, slider, slide, names } = await modeled();
    await slide(50);
    expect(asked.at(-1)).toBe(50);
    expect(names()[0]).toBe("Sat Jul 4 11:00 ET (3d)");
    expect(chart().textContent).toContain("6,005.00");
    await slide(100);
    expect(asked.at(-1)).toBe(100);
    expect(names()).toEqual([]);
    expect(chart().textContent).toContain("6,030.00");
    expect(slider.parentElement?.textContent).toContain("At expiration");
  });

  it("says when prices are the last quotes and when other legs outlive the expiry", async () => {
    const { slider, slide, names } = await modeled(["later"], {
      asOf: NOW - 86_400_000,
      estimated: true,
    });
    expect(names()).toEqual(["Last quotes, Tue Jun 30 11:00 ET", "First expiration (6d)"]);
    expect(slider.getAttribute("aria-valuetext")).toBe("Last quotes, Tue Jun 30 11:00 ET");
    await slide(100);
    expect(slider.parentElement?.textContent).toContain("At first expiration");
  });

  it("shows the expiration when no earlier date can be modeled", async () => {
    const { chart, slider, names } = await modeled(["current", "projected", "later"]);
    expect(names()).toEqual([]);
    expect(chart().textContent).toContain("6,030.00");
    expect([slider.value, slider.disabled]).toEqual(["100", true]);
  });
});

describe("the feed badge", () => {
  it("tells the quote time, or why there are no quotes, in its tooltip", async () => {
    const { api, desk } = await ready();
    const host = render(<App desk={desk} />);
    const badge = () => host.querySelector<HTMLElement>('[aria-label="Underlying"] [data-badge]')!;
    expect(badge().title).toBe("Quotes Wed Jul 01 11:00 ET");
    api.on("GET", routes.HEALTH, () => {
      throw new HostError("The host stopped.", 0, null);
    });
    await act(() => desk.poll());
    expect([badge().textContent, badge().title]).toEqual(["Offline", "The host stopped."]);
  });
});

describe("the sent order", () => {
  it("can be canceled from the ticket after a confirmation", async () => {
    const { api, desk } = await ready();
    const open = order({ status: "working", submissionState: "accepted", cancelable: true });
    api.on("POST", routes.ORDER_SUBMIT, () => ({ order: open }));
    api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [open] }));
    api.on("POST", routes.CANCEL_ORDER, () => {
      const canceled = { ...open, status: "pendingCancel", cancelable: false };
      api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [canceled] }));
      return { cancellationState: "pending", order: canceled };
    });
    const host = render(<App desk={desk} />);
    await click(host, "Review order");
    await click(host, "Submit order");
    await click(host, "Cancel order");
    expect(api.sent("POST", routes.CANCEL_ORDER)).toEqual([]);
    await click(host, "Confirm");
    expect(api.sent("POST", routes.CANCEL_ORDER)).toEqual([{ orderId: "order-1" }]);
    expect(button(host, "Cancel requested").disabled).toBe(true);
  });
});

describe("several orders", () => {
  const section = (host: HTMLElement, name: string) =>
    host.querySelector<HTMLElement>(`section[aria-label="${name}"]`)!;

  it("names the order blocking submission of a batch reviewed on stale quotes", async () => {
    const setup = await ready();
    const { api, desk, state } = setup;
    desk.setLimit("1050");
    const host = render(<App desk={desk} />);
    await click(host, "Order");
    act(() => {
      desk.addLeg(contract(6005, "put"), "buyToOpen");
      desk.setOrderExecution("market");
    });
    state.feed = "stale";
    await act(async () => { await desk.poll(); await flush(); await analyze(setup); });
    const warning = "The estimate uses stale option quotes. Review again with live quotes to submit.";
    api.on<BatchPreviewRequest>("POST", routes.BATCH_PREVIEW, ({ tickets, ...trade }) => ({
      batchId: "batch-stale", createdAt: NOW, reviewExpiresAt: NOW + 30_000, warnings: [],
      orders: tickets.map((ticket, index) => ({
        previewId: `preview-${index}`, ticket, trade, warnings: [],
        ...(ticket.execution === "market" && { submitBlockedReason: warning }),
      })),
    }));
    await click(host, "Review 2 orders");
    expect(section(host, "Order").querySelector('[role="alert"]')?.textContent).toBe(`Order 2: ${warning}`);
    expect(button(host, "Submit 2 orders").disabled).toBe(true);
    await act(() => desk.submit());
    expect(api.sent("POST", routes.BATCH_SUBMIT)).toEqual([]);
  });

  it("are edited one at a time, then reviewed and sent together", async () => {
    const setup = await ready();
    const { api, desk } = setup;
    const host = render(<App desk={desk} />);
    await click(host, "Order");
    act(() => desk.addLeg(contract(6005, "put"), "sellToOpen"));
    await act(() => analyze(setup));
    const ticket = host.querySelector('aside [aria-label="Order"]')!;
    const heading = () => ticket.querySelector("h2")?.textContent;
    expect(heading()).toBe("Order 2 of 2");
    expect(section(host, "Order 1").getAttribute("aria-current")).toBe("false");
    act(() => section(host, "Order 1").querySelector("button")!.click());
    expect(heading()).toBe("Order 1 of 2");
    expect(section(host, "Order 1").querySelector('[aria-label="Quantity of leg 1"]')).not.toBeNull();
    expect(ticket.textContent).toContain("debit of 2 orders$2,100");
    expect(ticket.textContent).not.toContain("Order role");

    await click(host, "Review 2 orders");
    expect(heading()).toBe("Review orders");
    expect(ticket.textContent).toContain("Orders fill separately.");
    expect(ticket.querySelectorAll("section")).toHaveLength(2);
    expect(section(ticket as HTMLElement, "Order 2").textContent).toContain("SPX 6005P 7/8/26");

    const working = order({ orderId: "a", status: "working", submissionState: "accepted", cancelable: true });
    api.on("POST", routes.BATCH_SUBMIT, () => ({
      positionId: "pos_new",
      orders: [{ kind: "sent", order: working }, { kind: "unsent", reason: "Held back." }],
    }));
    await click(host, "Submit 2 orders");
    expect(ticket.querySelector('[role="status"]')?.textContent).toBe("1 of 2 orders accepted");
    expect(ticket.querySelector('li[aria-label="Order 2"]')?.textContent).toContain("Held back.");
    expect(ticket.querySelector('a[href="#/builder?positionId=pos_new"]')).not.toBeNull();
    expect(desk.hasDraft("pos_new")).toBe(true);
    await click(host, "Cancel order");
    expect(host.querySelector('[role="dialog"]')?.textContent).toContain("Cancel SPX");
  });

  it("take a strategy that does not fit beside the current legs", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    act(() => {
      for (const strike of [5995, 6000, 6005]) desk.addLeg(contract(strike, "put"), "buyToOpen");
    });
    await click(host, "Add strategy");
    const spread = [...host.querySelectorAll<HTMLButtonElement>("[data-strategy]")]
      .find((each) => each.textContent?.startsWith("Bull Call Spread"))!;
    act(() => spread.click());
    expect(button(host, "Add to current legs").disabled).toBe(true);
    await click(host, "Add as order 2");
    expect(host.querySelector('[aria-label="Add a strategy"]')).toBeNull();
    expect(desk.orders.map((each) => each.legs.length)[0]).toBe(4);
    expect(desk.orders).toHaveLength(2);
  });
});

const key = (name: string) =>
  act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: name, cancelable: true })));

/** Waits for the page to change: jsdom says so in a later task, which one flush may not reach. */
async function navigate(go: () => void) {
  await act(async () => {
    const changed = new Promise((resolve) =>
      window.addEventListener("hashchange", resolve, { once: true }),
    );
    go();
    await changed;
  });
}

const visit = (hash: string) => navigate(() => (window.location.hash = hash));

describe("pages", () => {
  const home = (host: HTMLElement) =>
    host.querySelector<HTMLAnchorElement>('nav a[aria-label="Griddle home"]')!;
  const nav = (host: HTMLElement) =>
    [...host.querySelectorAll<HTMLAnchorElement>('nav[aria-label="Main"] a')].filter((link) => link !== home(host));
  const current = (host: HTMLElement) =>
    nav(host).find((link) => link.getAttribute("aria-current") === "page")?.getAttribute("aria-label");

  it("opens the page the fragment names, else Positions", async () => {
    window.history.replaceState(null, "", "/#/analytics");
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    expect(nav(host).map((link) => [link.getAttribute("aria-label"), link.getAttribute("href")])).toEqual([
      ["Positions", "#/positions"],
      ["Orders", "#/orders"],
      ["Builder", "#/builder"],
      ["Analytics", "#/analytics"],
      ["Jobs", "#/jobs"],
      ["Settings", "#/settings"],
    ]);
    expect(current(host)).toBe("Analytics");
    await act(() => flush());
    expect(host.querySelector('[aria-label="Position analytics"]')).not.toBeNull();
    await visit("#/unknown");
    expect(current(host)).toBe("Positions");
    await visit("#/builder");
    expect(current(host)).toBe("Builder");
    expect(host.querySelector('[aria-label="Underlying"]')).not.toBeNull();
    expect(host.querySelector("main")?.textContent).not.toContain("Not built yet");
  });

  it("goes to the default page from the logo, and lets the settings choose it", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    await navigate(() => home(host).click());
    expect(current(host)).toBe("Positions");

    await visit("#/settings");
    const choices = () => [
      ...host.querySelectorAll<HTMLButtonElement>('[role="group"][aria-label="Default page"] button'),
    ];
    const chosen = () =>
      choices().filter((each) => each.ariaPressed === "true").map((each) => each.textContent);
    expect(choices().map((each) => each.textContent)).toEqual([
      "Positions",
      "Orders",
      "Builder",
      "Strategies",
      "Analytics",
      "Jobs",
    ]);
    expect(chosen()).toEqual(["Positions"]);
    act(() => choices().find((choice) => choice.textContent === "Jobs")!.click());
    expect(chosen()).toEqual(["Jobs"]);
    // The choice does not leave the settings.
    expect(current(host)).toBe("Settings");
    expect(home(host).title).toBe("Go to Jobs");
    await navigate(() => home(host).click());
    expect(current(host)).toBe("Jobs");
  });

  it("starts on the default page unless the address names one", () => {
    const start = (hash: string, stored: string | null) => {
      if (stored) window.localStorage.setItem("griddle.home", stored);
      window.history.replaceState(null, "", `/${hash}`);
      openHome();
      return window.location.hash;
    };
    expect(start("", null)).toBe("#/positions");
    expect(start("", "strategies")).toBe("#/settings/strategies");
    expect(start("", "builder")).toBe("#/builder");
    expect(start("#/jobs", "builder")).toBe("#/jobs");
    // Only the listed pages count as a choice.
    expect(start("", "settings")).toBe("#/positions");
  });

  it("keeps the legs, the strike scroll and the ticket across a switch", async () => {
    const { api, desk } = await ready();
    const host = render(<App desk={desk} />);
    const ticks = () => [...host.querySelectorAll("[data-tick]")].map((t) => t.getAttribute("transform"));
    act(() => {
      host
        .querySelector('[aria-label="Strike line"]')!
        .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    });
    const scrolled = ticks();
    await click(host, "Review order");
    const calls = api.calls.length;

    await navigate(() => nav(host)[0]!.click());
    expect(current(host)).toBe("Positions");
    expect(button(host, "Create position")).toBeDefined();
    expect(host.querySelector('aside, [aria-label="Underlying"], [aria-label="Strike line"]')).toBeNull();
    expect(account(host)).not.toBeNull();
    expect(api.calls.slice(calls).map((call) => call.route)).toEqual([
      routes.TRACKED_POSITIONS, routes.STRATEGIES, routes.ORDER_HISTORY,
    ]);

    await visit("#/builder");
    expect(desk.legs).toHaveLength(1);
    expect(ticks()).toEqual(scrolled);
    expect(button(host, "Submit order")).toBeDefined();
  });

  it("opens the builder on a position from its row, and leaves it from the navigation", async () => {
    const { api, desk } = await ready();
    const held = heldPosition();
    api.on("GET", routes.TRACKED_POSITIONS, () => [held]);
    window.history.replaceState(null, "", "/#/positions");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    const row = host.querySelector(`[aria-label="${held.name}"]`)!;
    await navigate(() => row.querySelector<HTMLAnchorElement>('a[href^="#/builder?"]')!.click());
    await act(() => flush());
    expect(window.location.hash).toBe("#/builder?positionId=pos_fixture");
    expect(desk.trade).toEqual({
      mode: "paper", role: null, positionId: "pos_fixture", strategyId: "strat_fixture",
    });
    // The order drafted without a position is not part of this one.
    expect(desk.legs).toEqual([]);
    expect(host.querySelector('[aria-label="Position orders"] [data-order="order-open"]')?.textContent)
      .toContain(contract(6000, "call").symbol);

    await visit("#/orders");
    await navigate(() => host.querySelector<HTMLAnchorElement>('nav [aria-label="Builder"]')!.click());
    await act(() => flush());
    expect(window.location.hash).toBe("#/builder");
    expect(desk.trade.positionId).toBeNull();
    expect(desk.legs.map((leg) => leg.order.symbol)).toEqual([contract(6000, "call").symbol]);
    expect(host.querySelector('[aria-label="Position orders"]')).toBeNull();
  });

  it("builds a closing order from a position's row", async () => {
    const { api, desk } = await ready();
    api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition()]);
    window.history.replaceState(null, "", "/#/positions");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    await navigate(() => button(host, "Close all").click());
    expect(window.location.hash).toBe("#/builder?positionId=pos_fixture");
    expect(desk.legs.map((leg) => leg.order)).toEqual([
      { symbol: contract(6000, "call").symbol, quantity: 1, instruction: "sellToClose" },
    ]);
    // The host infers the role from the legs.
    expect(desk.trade.role).toBeNull();
  });

  it("reviews and submits a closing order from the position's quick ticket", async () => {
    const setup = await ready();
    const { api, desk } = setup;
    api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition()]);
    window.history.replaceState(null, "", "/#/positions");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    act(() => host.querySelector<HTMLButtonElement>('button[aria-label="Add order"]')!.click());
    const modal = host.querySelector<HTMLElement>('[role="dialog"]')!;
    await click(modal, "Closing");
    await act(() => analyze(setup));
    await click(modal, "Review order");
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toMatchObject([{
      trade: { positionId: "pos_fixture", role: "closing", mode: "paper" },
      ticket: { legs: [{ instruction: "sellToClose" }] },
    }]);
    expect(api.sent("POST", routes.ORDER_SUBMIT)).toEqual([]);
    await click(modal, "Submit order");
    expect(api.sent("POST", routes.ORDER_SUBMIT)).toHaveLength(1);
    expect(window.location.hash).toBe("#/positions");
  });

  for (const [purpose, label, amount, terms] of [
    ["Profit target", "Target per spread", "150", { limit: { effect: "credit", price: 15_000 } }],
    ["Stop loss", "Stop price (points)", "7.50", { execution: "stop", limit: null, stopPrice: 75_000 }],
  ] as const) {
    it(`reviews a live ${purpose.toLowerCase()} with its own price`, async () => {
      const setup = await ready();
      const { api, desk } = setup;
      api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition({ mode: "live" })]);
      api.on("POST", routes.ANALYZE, () => ({
        ...analysis,
        market: null,
        limitPricing: { cashMultiplier: 100, effects: ["credit"], directionWithoutQuotes: "credit" },
      }));
      window.history.replaceState(null, "", "/#/positions");
      const host = render(<App desk={desk} />);
      await act(() => flush());
      act(() => host.querySelector<HTMLButtonElement>('button[aria-label="Add order"]')!.click());
      const modal = host.querySelector<HTMLElement>('[role="dialog"]')!;
      await click(modal, purpose);
      await act(() => analyze(setup));
      const input = field(modal, label);
      const enterPrice = () => act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, amount);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
      enterPrice();
      if (purpose === "Profit target") {
        act(() => desk.setLegQuantity(0, 2));
        await act(() => analyze(setup));
        expect(input.value).toBe("");
        expect(button(modal, "Review order").disabled).toBe(true);
        enterPrice();
      } else await click(modal, "GTC");
      await click(modal, "Review order");
      expect(api.sent("POST", routes.ORDER_PREVIEW)).toMatchObject([{
        trade: { positionId: "pos_fixture", role: "closing", mode: "live" },
        ticket: { ...terms, legs: [{ instruction: "sellToClose" }] },
      }]);
      expect(api.sent("POST", routes.ORDER_SUBMIT)).toEqual([]);
      if (purpose === "Stop loss") {
        api.on("POST", routes.ORDER_SUBMIT, () => ({ order: order({ status: "rejected", submissionState: "rejected" }) }));
        await click(modal, "Submit live order");
        await click(modal, "New order");
        expect(field(modal, label).value).toBe(amount);
        expect(button(modal, "GTC").ariaPressed).toBe("true");
      }
    });
  }

  it("lets an unknown quick order be closed and found again in the Builder", async () => {
    const setup = await ready();
    const { api, desk } = setup;
    api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition({ mode: "live" })]);
    api.on("POST", routes.ORDER_SUBMIT, () => { throw new HostError("Timed out"); });
    window.history.replaceState(null, "", "/#/positions");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    act(() => host.querySelector<HTMLButtonElement>('button[aria-label="Add order"]')!.click());
    const modal = host.querySelector<HTMLElement>('[role="dialog"]')!;
    await click(modal, "Closing");
    await act(() => analyze(setup));
    await click(modal, "Review order");
    await click(modal, "Submit live order");
    expect(modal.querySelector('[role="alert"]')?.textContent).toContain("Status unknown");
    act(() => window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(host.querySelector('[role="dialog"]')).toBeNull();
    await visit("#/builder");
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("Status unknown");
    expect(api.sent("POST", routes.ORDER_SUBMIT)).toHaveLength(1);
  });

  it("shows the orders and settings of a closed position without offering edits", async () => {
    const { api, desk } = await ready();
    const closed = heldPosition({ name: "Finished close", state: "closed", contracts: [] });
    api.on("GET", routes.TRACKED_POSITIONS, () => [closed]);
    window.history.replaceState(null, "", "/#/positions?positionId=pos_fixture");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    const row = host.querySelector<HTMLElement>('[aria-label="Finished close"]')!;
    expect(row.querySelector('a[href^="#/builder?"], button[aria-label="Add order"]')).toBeNull();
    expect(row.querySelector('article[data-order="order-open"]')).not.toBeNull();
    await click(row, "Settings");
    expect(row.textContent).toContain("Strategy");
    expect(row.querySelector("select")).toBeNull();
    await visit("#/builder?positionId=pos_fixture");
    await act(() => flush());
    expect(host.textContent).toContain("This position is read-only because it is closed.");
    expect(host.querySelector('aside[aria-label="Position and order"]')).toBeNull();
  });

  it("filters the positions by state, mode and name", async () => {
    const { api, desk } = await ready();
    const closed = position({ positionId: "pos_closed", name: "Finished", state: "closed", mode: "live" });
    api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition({ name: "Held call" }), position({ positionId: "pos_waiting", name: "Waiting" }), closed]);
    window.history.replaceState(null, "", "/#/positions");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    const names = () => [...host.querySelectorAll("main h2")].map((title) => title.textContent);
    const press = (group: string, name: string) => act(() =>
      [...host.querySelectorAll<HTMLButtonElement>(`[role="group"][aria-label="${group}"] button`)]
        .find((each) => each.textContent!.startsWith(name))!.click());
    expect(names()).toEqual(["Held call", "Waiting"]);
    press("Show positions", "Closed");
    expect(names()).toEqual(["Finished"]);
    press("Trade mode", "Paper");
    expect(names()).toEqual([]);
    press("Show positions", "Active");
    const search = host.querySelector<HTMLInputElement>('[aria-label="Search positions"]')!;
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(search, "wait");
      search.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(names()).toEqual(["Waiting"]);
  });

  it("assigns an untracked live order from the Orders page", async () => {
    const { api, desk } = await ready();
    const positionId = "pos_later";
    let liveOrder = order({ tradeMode: "live", submissionState: "accepted", orderRole: "adjustment" });
    const later = position({ positionId, name: "Tracked later", mode: "live" });
    api.on("GET", routes.TRACKED_POSITIONS, () => [later]);
    api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [liveOrder] }));
    api.on("POST", routes.ASSIGN_ORDER, () => {
      liveOrder = { ...liveOrder, positionId };
      return later;
    });
    window.history.replaceState(null, "", "/#/orders");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    expect(button(host, "Import orders")).toBeDefined();
    await click(host, "Assign…");
    const target = Array.from(host.querySelectorAll("select")).find((select) =>
      select.labels?.[0]?.textContent?.startsWith("Assign to"),
    )!;
    act(() => {
      target.value = positionId;
      target.dispatchEvent(new Event("change", { bubbles: true }));
    });
    await click(host, "Assign order");
    expect(api.sent("POST", routes.ASSIGN_ORDER)).toEqual([
      { orderId: liveOrder.orderId, positionId, role: null },
    ]);
    expect(host.textContent).toContain("Order assigned.");
  });

  it("loads a bookmarked Builder position and refuses to fall through for a missing one", async () => {
    const { api, desk } = await ready();
    const saved = position({ positionId: "pos_saved", name: "Saved live position", mode: "live" });
    api.on("GET", routes.TRACKED_POSITIONS, () => [saved]);
    window.history.replaceState(null, "", "/#/builder?positionId=pos_saved");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    expect(desk.trade).toEqual({ positionId: "pos_saved", mode: "live", role: null, strategyId: "strat_fixture" });
    act(() => desk.addLeg(contract(6000, "call"), "buyToOpen"));
    act(() => desk.clearLegs());
    expect(desk.trade.positionId).toBe("pos_saved");
    expect(window.location.hash).toBe("#/builder?positionId=pos_saved");
    await visit("#/builder?positionId=pos_missing");
    await act(() => flush());
    expect(host.querySelector('[role="alert"]')?.textContent).toContain("could not be found");
    expect(() => button(host, "Review order")).toThrow();
  });

  it("moves the drafted legs to a position chosen in the ticket", async () => {
    const { api, desk } = await ready();
    api.on("GET", routes.TRACKED_POSITIONS, () => [position({ positionId: "pos_other", name: "Other" })]);
    const host = render(<App desk={desk} />);
    await act(() => flush());
    const choice = [...host.querySelectorAll("select")].find((each) => each.labels?.[0]?.textContent?.startsWith("Position"))!;
    await navigate(() => {
      choice.value = "pos_other";
      choice.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(window.location.hash).toBe("#/builder?positionId=pos_other");
    expect(desk.legs).toHaveLength(1);
    await visit("#/builder");
    await act(() => flush());
    expect(desk.legs).toEqual([]);
  });

  it("asks before the drafted legs replace a position's own draft", async () => {
    const { api, desk } = await ready();
    api.on("GET", routes.TRACKED_POSITIONS, () => [position({ positionId: "pos_other", name: "Other" })]);
    const host = render(<App desk={desk} />);
    await visit("#/builder?positionId=pos_other");
    await act(() => flush());
    act(() => desk.addLeg(contract(5990, "put"), "buyToOpen"));
    await visit("#/builder");
    await act(() => flush());
    const choice = [...host.querySelectorAll("select")].find((each) => each.labels?.[0]?.textContent?.startsWith("Position"))!;
    act(() => {
      choice.value = "pos_other";
      choice.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(host.textContent).toContain("Replace the legs already drafted for this position?");
    expect(window.location.hash).toBe("#/builder");
    await navigate(() => desk.confirm(""));
    await act(() => flush());
    expect(window.location.hash).toBe("#/builder?positionId=pos_other");
    expect(desk.legs.map((leg) => leg.order.symbol)).toEqual([contract(6000, "call").symbol]);
  });

  it("shows the working order's terms and requests cancellation from Orders", async () => {
    const { api, desk } = await ready();
    let working = order({
      tradeMode: "live", cancelable: true, submissionState: "accepted", status: "partiallyFilled",
      ticket: { ...order().ticket, quantity: 2, timeInForce: "gtc", limit: { effect: "debit", price: 48000 } },
      filledQuantity: 1, remainingQuantity: 1,
    });
    const imported = order({
      orderId: "imported-stop", tradeMode: "live", imported: true, status: "unknown",
      brokerOrderType: "STOP", brokerDuration: "DAY", brokerPrice: null, cancelable: false,
      ticket: { ...order().ticket, limit: { effect: "debit", price: 0 } },
    });
    api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [working, imported] }));
    api.on("POST", routes.CANCEL_ORDER, () => {
      working = { ...working, status: "pendingCancel", cancelable: false };
      return { cancellationState: "pending", order: working };
    });
    window.history.replaceState(null, "", "/#/orders");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    expect(host.textContent).toContain("Limit 4.80 debit · GTC");
    expect(host.textContent).toContain("1 of 2 filled");
    expect(host.textContent).toContain("Stop · Day");
    expect(host.textContent).not.toContain("Stop 0.00");
    expect(host.textContent).toContain("Manage this order at Schwab.");
    await click(host, "Cancel order");
    expect(api.sent("POST", routes.CANCEL_ORDER)).toHaveLength(0);
    await click(host, "Confirm");
    expect(api.sent("POST", routes.CANCEL_ORDER)).toEqual([{ orderId: working.orderId }]);
    expect(host.textContent).toContain("Cancel requested");
    expect(() => button(host, "Cancel order")).toThrow();
  });

  it("leaves the builder's keys alone on another page", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    act(() => desk.selectLeg(0));
    await click(host, "Review order");
    const expiry = desk.activeExpiry;
    const stepped = vi.spyOn(desk, "stepExpiry");
    for (const page of ["#/jobs", "#/analytics"]) {
      await visit(page);
      for (const name of ["c", "Delete", "[", "]", "/", "Escape"]) key(name);
    }
    expect(desk.view).toBe("builder");
    expect(desk.legs).toHaveLength(1);
    expect(desk.selectedLeg).toBe(0);
    expect(desk.activeExpiry).toBe(expiry);
    expect(stepped).not.toHaveBeenCalled();
    expect(desk.ticket.kind).toBe("review");

    // Dialogs still close.
    act(() => desk.ask({ kind: "reconciled" }));
    expect(host.querySelector('[role="dialog"]')).not.toBeNull();
    key("Escape");
    expect(desk.confirmation).toBeNull();

    // And they work again on the builder.
    await visit("#/builder");
    key("c");
    expect(desk.view).toBe("chain");
  });

  it("closes every dialog on Escape and on a press outside it, not inside", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    const dialog = () => host.querySelector<HTMLElement>('[role="dialog"]');
    const press = (target: Element) =>
      act(() => void target.dispatchEvent(new MouseEvent("pointerdown", { bubbles: true })));
    const openers = [
      () => button(host, "Add strategy").click(),
      () => desk.ask({ kind: "reconciled" }),
    ];
    for (const open of openers) {
      act(open);
      press(dialog()!);
      expect(dialog()).not.toBeNull();
      press(dialog()!.parentElement!);
      expect(dialog()).toBeNull();
      act(open);
      act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
      expect(dialog()).toBeNull();
    }
    expect(desk.confirmation).toBeNull();
  });

  it("drops the strategy dialog with the builder and keeps the banner and notices", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    expect(host.querySelector('[aria-label="Add a strategy"]')).not.toBeNull();
    await visit("#/positions");
    expect(host.querySelector('[aria-label="Add a strategy"]')).toBeNull();
    act(() => {
      desk.notice = { text: "A refused action.", tone: "warn" };
      desk.applyToken(tokenStatus({ connectionId: "none", connected: false }));
    });
    expect(host.querySelector("[data-callout]")?.textContent).toContain("Not connected to Schwab.");
    expect(host.querySelector('[data-toast="warn"]')?.textContent).toContain("A refused action.");
    await visit("#/builder");
    expect(host.querySelector('[aria-label="Add a strategy"]')).toBeNull();
  });
});

describe("the navigation", () => {
  const main = (host: HTMLElement) => host.querySelector<HTMLElement>('nav[aria-label="Main"]')!;
  const named = (host: HTMLElement, name: string) =>
    [...document.querySelectorAll<HTMLButtonElement>("button")].find(
      (each) => (each.getAttribute("aria-label") ?? each.textContent) === name && (host.contains(each) || each.closest('[role="menu"]')),
    )!;

  it("collapses to icons that keep their names, and remembers it", async () => {
    window.localStorage.setItem("griddle.nav", "wide");
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    expect(main(host).textContent).toContain("Builder");
    act(() => named(host, "Collapse navigation").click());
    expect(main(host).textContent).toBe("");
    expect(main(host).querySelector('[aria-current="page"]')!.getAttribute("aria-label")).toBe("Builder");
    expect(account(host).getAttribute("aria-label")).toBe("Schwab connection: Token 30:00");
    expect(account(host).querySelector('[data-beacon="pos"]')).not.toBeNull();
    expect(main(render(<App desk={desk} />)).dataset.wide).toBe("false");
    act(
      () =>
        void window.dispatchEvent(
          new KeyboardEvent("keydown", { key: "b", ctrlKey: true, cancelable: true }),
        ),
    );
    expect(main(host).dataset.wide).toBe("true");
  });

  it("switches the theme from the swatches, or from a menu when collapsed", async () => {
    window.localStorage.setItem("griddle.nav", "wide");
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    act(() => named(host, "Nebula").click());
    expect(document.documentElement.dataset.theme).toBe("nebula");
    expect(window.localStorage.getItem("griddle.theme")).toBe("nebula");
    expect(named(host, "Nebula").getAttribute("aria-pressed")).toBe("true");
    act(() => named(host, "Collapse navigation").click());
    act(() => named(host, "Theme").click());
    act(() => named(host, "Lavender").click());
    expect(document.documentElement.dataset.theme).toBe("lavender");
    expect(document.querySelector('[role="menu"]')).toBeNull();
    for (const removed of ["dusk", "ember", "blossom", "butter", "toString"]) {
      window.localStorage.setItem("griddle.theme", removed);
      restoreTheme(window.localStorage);
      expect(document.documentElement.dataset.theme).toBe("seafoam");
    }
  });

  it("opens the Schwab Settings tab from the connection shortcut", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    const behind = () => main(host).parentElement!.hasAttribute("inert");
    expect(behind()).toBe(false);
    act(() => account(host).click());
    expect(behind()).toBe(false);
    expect(window.location.hash).toBe("#/settings/schwab");
    expect(host.querySelector('[aria-label="Schwab connection"]')).not.toBeNull();
    await navigate(() => host.querySelector<HTMLAnchorElement>('nav[aria-label="Settings tabs"] a[href="#/settings/general"]')!.click());
    expect(window.location.hash).toBe("#/settings/general");
    await act(() => flush());
    expect(host.querySelector('[aria-label="Schwab connection"]')).toBeNull();
  });

  it("shows masked accounts and keeps the previous default if Schwab refuses the change", async () => {
    const { api, desk } = await ready();
    const accounts = [{ id: "first", lastFour: "1234" }, { id: "second", lastFour: "9876" }];
    api.on("GET", routes.SCHWAB_ACCOUNTS, () => ({ accounts, defaultId: "first", locked: false }));
    api.on("POST", routes.SCHWAB_ACCOUNTS, () => {
      throw new HostError("Account is no longer linked.", 400, "invalidRequest");
    });
    const host = render(<App desk={desk} />);
    await visit("#/settings/schwab");
    const choice = field(host, "Default account");
    expect(choice.value).toBe("first");
    expect(choice.textContent).toContain("Account ending in 9876");
    const choose = async () => {
      await act(async () => {
        choice.value = "second";
        choice.dispatchEvent(new Event("change", { bubbles: true }));
        await flush();
      });
    };
    await choose();
    expect(choice.value).toBe("first");
    expect(host.textContent).toContain("Account is no longer linked.");
    api.on("POST", routes.SCHWAB_ACCOUNTS, () => ({ accounts, defaultId: "second", locked: false }));
    await choose();
    expect(choice.value).toBe("second");
    expect(api.sent("POST", routes.SCHWAB_ACCOUNTS)).toEqual([{ accountId: "second" }, { accountId: "second" }]);
  });

  it("opens the strategy Settings URL and saves or clears its linked account", async () => {
    const { api, desk } = await ready();
    const accounts = [{ id: "first", lastFour: "1234" }, { id: "second", lastFour: "9876" }];
    let strategy: { strategyId: string; name: string; accountId?: string } = { strategyId: "s1", name: "Long options" };
    api.on("GET", routes.SCHWAB_ACCOUNTS, () => ({ accounts, defaultId: "first", locked: false }));
    api.on("GET", routes.STRATEGIES, () => [strategy]);
    api.on<{ account: { kind: "linked"; accountId: string } | { kind: "default" } }>("POST", routes.STRATEGY_ACCOUNT, ({ account: selection }) => {
      strategy = { strategyId: "s1", name: "Long options",
        ...(selection.kind === "linked" ? { accountId: selection.accountId } : {}) };
      return strategy;
    });
    window.history.replaceState(null, "", "/#/settings/strategies");
    const host = render(<App desk={desk} />);
    await act(() => flush());
    const tab = (name: string) => host.querySelector<HTMLAnchorElement>(`nav[aria-label="Settings tabs"] a[href="#/settings/${name}"]`)!;
    expect(tab("strategies").getAttribute("aria-current")).toBe("page");
    expect(button(host, "Create strategy")).toBeDefined();
    const choice = () => host.querySelector<HTMLSelectElement>('select[aria-label="Schwab account for Long options"]')!;
    expect(choice().options[0]?.textContent).toContain("1234");
    await visit("#/builder");
    act(() => desk.setTrade({ ...desk.trade, mode: "live", strategyId: "s1" }));
    await click(host, "Review order");
    expect(desk.ticket.kind).toBe("review");
    await visit("#/settings/strategies");
    const choose = async (id: string) => {
      await act(async () => {
        choice().value = id;
        choice().dispatchEvent(new Event("change", { bubbles: true }));
        await flush();
      });
    };
    await choose("second");
    expect(choice().value).toBe("second");
    expect(desk.ticket.kind).toBe("editing");
    await navigate(() => tab("schwab").click());
    expect(window.location.hash).toBe("#/settings/schwab");
    await navigate(() => tab("strategies").click());
    expect(choice().value).toBe("second");
    await choose("");
    expect(choice().value).toBe("");
    expect(api.sent("POST", routes.STRATEGY_ACCOUNT)).toEqual([
      { strategyId: "s1", account: { kind: "linked", accountId: "second" } },
      { strategyId: "s1", account: { kind: "default" } },
    ]);
    await visit("#/strategies");
    expect(tab("strategies").getAttribute("aria-current")).toBe("page");
  });

  it.each([null, "pos_fixture"])("handles a default change during a Live review for %s", async (positionId) => {
    const setup = await ready();
    const { api, desk } = setup;
    const accounts = [{ id: "first", lastFour: "1234" }, { id: "second", lastFour: "9876" }];
    api.on("GET", routes.SCHWAB_ACCOUNTS, () => ({ accounts, defaultId: "first", locked: false }));
    api.on("POST", routes.SCHWAB_ACCOUNTS, () => ({ accounts, defaultId: "second", locked: false }));
    act(() => desk.setTrade({ mode: "live" }));
    if (positionId) {
      const tracked = position({ positionId, mode: "live" });
      api.on("GET", routes.TRACKED_POSITIONS, () => [tracked]);
      act(() => void desk.moveDraftTo(tracked));
      await act(() => analyze(setup));
      window.history.replaceState(null, "", `/#/builder?positionId=${positionId}`);
    }
    const host = render(<App desk={desk} />);
    await click(host, "Review order");
    expect(host.textContent).toContain("Schwab account ending in 1234");
    await visit("#/settings/schwab");
    await act(async () => {
      const choice = field(host, "Default account");
      choice.value = "second";
      choice.dispatchEvent(new Event("change", { bubbles: true }));
      await flush();
    });
    await visit(positionId ? `#/builder?positionId=${positionId}` : "#/builder");
    const submit = [...host.querySelectorAll("button")].some((each) => each.textContent === "Submit live order");
    expect(submit).toBe(positionId !== null);
  });
});

it("names a field without its hint, which describes it", () => {
  const host = render(
    <Field label="Callback URL" hint="Register it.">
      <Input />
    </Field>,
  );
  const input = host.querySelector("input")!;
  expect(input.labels![0]!.textContent).toBe("Callback URL");
  expect(document.getElementById(input.getAttribute("aria-describedby")!)!.textContent).toBe("Register it.");
});

describe("the chain's charts", () => {
  it("draw what is reported and say when nothing is", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    const chart = (name: string) => host.querySelector(`section[aria-label="${name}"]`)!;
    expect(chart("Open interest by strike").textContent).toContain("Not reported for these strikes");
    act(() => {
      for (const row of desk.chain) {
        if (row.call) {
          row.call.quote = quote(row.call.contract.symbol, {
            openInterest: 1_200,
            impliedVolatility: 0.2,
          });
        }
      }
      desk.setMeasure("percent");
    });
    const oi = chart("Open interest by strike").querySelector<HTMLElement>('[role="group"]')!;
    expect(chart("Implied volatility by strike").querySelector("svg path")).not.toBeNull();
    act(
      () => void oi.dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true })),
    );
    // A side with no value reads as unknown, not zero.
    expect(oi.querySelector('[role="status"]')!.textContent).toBe("6,0051,200Calls–Puts");
  });

  it("draw a bar for the only strike in range", () => {
    const host = render(
      <MirrorBars
        label="Open interest"
        bars={[{ x: 100, up: 5, down: 3 }]}
        up={{ name: "Calls", color: "call" }}
        down={{ name: "Puts", color: "put" }}
        domain={[99.5, 100.5]}
        formatX={String}
        formatY={String}
      />,
    );
    const paths = [...host.querySelectorAll("svg path")].map((each) => each.getAttribute("d")!);
    expect(paths).toHaveLength(2);
    expect(paths.join()).not.toMatch(/NaN|Infinity/);
  });

  it("say when an expiry lists nothing instead of loading forever", async () => {
    const { api, desk } = workspace();
    api.on("GET", routes.OPTION_CHAIN, () => ({
      symbol: "SPX",
      expiration: { date: "2026-03-20", settlement: "pm", root: "SPX" },
      capturedAt: NOW,
      underlyingQuote: quote("SPX"),
      contracts: [],
    }));
    await desk.poll();
    await flush();
    const host = render(<App desk={desk} />);
    const card = host.querySelector('section[aria-label="Open interest by strike"]')!;
    expect(card.textContent).toContain("No listed contracts.");
  });
});

describe("automatic refresh", () => {
  const box = (host: HTMLElement) => field(host, "Refresh the access token automatically");
  const row = (host: HTMLElement) =>
    [...host.querySelectorAll('[aria-label="Token status"] > div')].find(
      (each) => each.querySelector("dt")?.textContent === "Automatic refresh",
    )!.querySelector("dd")!.textContent;
  const refreshable = { refreshAvailable: true, appCredentials: "saved" as const };

  it("applies on the change itself and shows what the host then does", async () => {
    const { api, desk, state } = workspace();
    desk.applyToken(tokenStatus(refreshable));
    api.on<{ enabled: boolean }>("POST", routes.TOKEN_AUTO_REFRESH, ({ enabled }) => {
      return (state.token = tokenStatus({ ...refreshable, autoRefresh: enabled }));
    });
    const host = render(<SchwabSettings desk={desk} />);
    expect(box(host).checked).toBe(false);
    expect(row(host)).toBe("Only when a request needs it, with saved app credentials");
    const change = () =>
      act(async () => {
        box(host).click();
        await flush();
      });
    await change();
    expect(api.sent("POST", routes.TOKEN_AUTO_REFRESH)).toEqual([{ enabled: true }]);
    expect(box(host).checked).toBe(true);
    expect(row(host)).toBe("Every 25 minutes, with saved app credentials");
    expect(api.sent("POST", routes.SIGN_IN)).toEqual([]);
    await change();
    expect(api.sent("POST", routes.TOKEN_AUTO_REFRESH)).toEqual([
      { enabled: true },
      { enabled: false },
    ]);
    expect(box(host).checked).toBe(false);
  });

  it("shows the interval the host is set to", () => {
    const { desk } = workspace();
    desk.applyToken(
      tokenStatus({ ...refreshable, autoRefresh: true, autoRefreshSeconds: 720 }),
    );
    const host = render(<SchwabSettings desk={desk} />);
    expect(row(host)).toBe("Every 12 minutes, with saved app credentials");
  });

  it("stays as the host has it when the change is refused", async () => {
    const { api, desk } = workspace();
    desk.applyToken(tokenStatus());
    api.on("POST", routes.TOKEN_AUTO_REFRESH, () => {
      throw new HostError("Host storage or processing failed", 500, "internal");
    });
    const host = render(<SchwabSettings desk={desk} />);
    await act(async () => {
      box(host).click();
      await flush();
    });
    expect(box(host).checked).toBe(false);
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      "Host storage or processing failed",
    );
  });

  it("says what is missing when it is on and the token cannot be refreshed", () => {
    const shown = (over: Parameters<typeof tokenStatus>[0]) => {
      const { desk } = workspace();
      desk.applyToken(tokenStatus(over));
      return render(<SchwabSettings desk={desk} />);
    };
    const unkeyed = shown({ autoRefresh: true, refreshExpiresAt: null });
    expect(unkeyed.textContent).toContain("Automatic refresh needs the app key and secret");
    expect(row(unkeyed)).toBe("No. Validity ends at access expiry.");
    // Without a sign-in to renew from, the key and secret alone would not do.
    expect(unkeyed.textContent).toContain("connect again with them");
    expect(unkeyed.textContent).not.toContain("Renew");
    const keyless = shown({ autoRefresh: true });
    expect(keyless.textContent).toContain("enter them above and Renew");
    expect(button(keyless, "Renew").disabled).toBe(false);
    const over = shown({ autoRefresh: true, appCredentials: "saved" });
    expect(over.textContent).toContain("needs a sign-in that has not ended");
    const unread = shown({ autoRefresh: true, appCredentials: "unreadable" });
    expect(unread.textContent).toContain("The saved app credentials cannot be read");
    expect(unread.textContent).not.toContain("Automatic refresh needs");
    for (const quiet of [
      { autoRefresh: false },
      { autoRefresh: true, ...refreshable },
      { autoRefresh: true, connected: false, validUntil: null },
    ]) {
      expect(shown(quiet).textContent).not.toContain("Automatic refresh needs");
    }
  });

  it("keeps connection information, sign-in, and token transfer on the Schwab tab", () => {
    const { desk } = workspace();
    desk.applyToken({ ...EXPIRED, signInError: "It expired." });
    const host = render(<SchwabSettings desk={desk} />);
    const columns = [...host.querySelectorAll("[data-columns] > section")];
    expect(columns).toHaveLength(3);
    expect(columns[0]!.querySelector('[aria-label="Token status"]')).not.toBeNull();
    expect(columns[0]!.textContent).toContain("Invalidate token");
    expect(columns[1]!.textContent).toContain("Refresh the access token automatically");
    expect(columns[1]!.textContent).toContain("Connect with Schwab");
    expect(columns[2]!.textContent).toContain("Import token");
    const above = [...host.querySelectorAll('[aria-label="Schwab connection"] [data-callout]')];
    expect(above).toHaveLength(2);
    expect(above.every((each) => each.closest("[data-columns]") === null)).toBe(true);
  });
});

describe("the strategy dialog", () => {
  it("previews the chosen strategy and adds it", async () => {
    const { api, desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    const item = (name: string) =>
      [...host.querySelectorAll<HTMLButtonElement>("[data-strategy]")].find((each) =>
        each.firstChild?.textContent?.startsWith(name),
      )!;
    act(() => item("Long Straddle").click());
    const legs = [...host.querySelectorAll('[aria-label="Resulting legs"] li')].map((each) => each.textContent);
    expect(legs).toEqual(["Buy 16000Put7/8", "Buy 16000Call7/8"]);
    const before = api.sent("POST", routes.ANALYZE).length;
    await act(() => new Promise((resolve) => setTimeout(resolve, 200)));
    expect(api.sent("POST", routes.ANALYZE)).toHaveLength(before + 1);
    expect(host.querySelector('[aria-label="Strategy"]')?.textContent).toContain("Unlimited");

    // The typed letter is not the chain view's shortcut, and Escape only closes the dialog.
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "c" })));
    expect(desk.view).toBe("builder");
    await click(host, "Replace current legs");
    expect(host.querySelector('[aria-label="Add a strategy"]')).toBeNull();
    expect(desk.legs.map((leg) => leg.contract.right)).toEqual(["put", "call"]);
  });

  it("chooses with the arrows from the search and from the list", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    const search = host.querySelector<HTMLInputElement>('[aria-label="Find a strategy"]')!;
    const chosen = () =>
      host.querySelector('[data-strategy][aria-pressed="true"]')?.firstChild?.textContent;
    const press = (target: Element, name: string) =>
      act(() => void target.dispatchEvent(new KeyboardEvent("keydown", { key: name, bubbles: true })));
    press(search, "ArrowUp");
    expect(chosen()).toBe("Long Call");
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(search, "doub");
      search.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(chosen()).toBeUndefined();
    const picked = ["ArrowDown", "ArrowDown", "ArrowDown", "ArrowUp"].map((name) => {
      press(search, name);
      return chosen();
    });
    expect(picked).toEqual(["Double Calendar", "Double Diagonal", "Double Diagonal", "Double Calendar"]);
    expect(host.querySelector('[aria-label="Strategy"] h2')?.textContent).toContain("Double Calendar");

    // In the list the focus goes along. The outlook keeps its own arrows.
    const [first, second] = host.querySelectorAll<HTMLElement>("[data-strategy]");
    act(() => first!.focus());
    press(first!, "ArrowDown");
    expect(document.activeElement).toBe(second);
    press(host.querySelector('[aria-label="Outlook"]')!, "ArrowUp");
    expect(chosen()).toBe("Double Diagonal");
  });

  it("asks for a width only where the strategy has one, and centers once spot is known", async () => {
    const { desk } = await ready();
    const underlying = desk.underlying;
    desk.underlying = null;
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    const detail = () => host.querySelector('[aria-label="Strategy"]')!.textContent;
    const choose = (name: string) =>
      act(() =>
        [...host.querySelectorAll<HTMLButtonElement>("[data-strategy]")]
          .find((each) => each.textContent?.startsWith(name))!
          .click(),
      );
    expect(detail()).toContain("Enter a center price.");
    desk.underlying = underlying;
    choose("Bull Call Spread");
    const width = field(host, "Strike width");
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(width, "");
      width.dispatchEvent(new Event("input", { bubbles: true }));
    });
    expect(detail()).toContain("Enter a strike width.");
    choose("Long Straddle");
    expect(host.querySelectorAll('[aria-label="Resulting legs"] li')).toHaveLength(2);
  });

  it("previews and adds a spread at the typed delta, then allows choosing a different reference leg", async () => {
    const { desk, api } = await ready();
    api.on("GET", routes.OPTION_CHAIN, () => ({
      symbol: "SPX",
      expiration,
      capturedAt: NOW,
      underlyingQuote: quote("SPX"),
      contracts: [[5980, -0.12], [5990, -0.27], [6000, -0.39], [6010, -0.52]].map(([strike, delta]) => {
        const put = contract(strike!, "put");
        return { contract: put, quote: quote(put.symbol, { delta, feed: "unknown" }) };
      }),
    }));
    await desk.poll();
    await flush();
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    act(() =>
      [...host.querySelectorAll<HTMLButtonElement>("[data-strategy]")]
        .find((each) => each.textContent?.startsWith("Bull Put Spread"))!
        .click(),
    );
    const legs = () => [...host.querySelectorAll('[aria-label="Resulting legs"] li')].map(
      (row) => [row.querySelector("strong")?.textContent, row.querySelector("[data-badge]")?.textContent],
    );
    const enter = (label: string, value: string) => {
      const input = field(host, label);
      act(() => {
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, value);
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    };
    enter("Strike width", "10");
    await click(host, "Delta");
    enter("Delta target", "101");
    expect(button(host, "Replace current legs").disabled).toBe(true);
    expect(legs()).toEqual([]);
    enter("Delta target", "28.5");
    expect(legs()).toEqual([["5980", "Put"], ["5990", "Put"]]);
    const match = field(host, "Match delta on");
    act(() => {
      match.value = "0";
      match.dispatchEvent(new Event("change", { bubbles: true }));
    });
    expect(legs()).toEqual([["5990", "Put"], ["6000", "Put"]]);
    await click(host, "Center price");
    expect(field(host, "Strike width").value).toBe("10");
    await click(host, "Delta");
    expect(field(host, "Delta target").value).toBe("28.5");
    await click(host, "Replace current legs");
    expect(desk.legs.map((leg) => leg.contract.symbol)).toEqual([
      contract(5990, "put").symbol,
      contract(6000, "put").symbol,
    ]);
  });

  it("reads fresh deltas for a cached expiration and holds the preview until refreshed", async () => {
    const { desk, api } = workspace();
    const later = { ...expiration, key: { ...expiration.key, date: "2026-07-15" } };
    api.on("GET", routes.EXPIRATIONS, () => ({ symbol: "SPX", expirations: [expiration, later] }));
    let deltas = [0.3, 0.5];
    let reject = false;
    api.on<{ date: string }>("GET", routes.OPTION_CHAIN, ({ date }) => {
      if (reject) throw new Error("down");
      const expiry = date === later.key.date ? later : expiration;
      return {
        symbol: "SPX",
        expiration: expiry,
        capturedAt: NOW,
        underlyingQuote: quote("SPX"),
        contracts: [6000, 6010].map((strike, index) => {
          const call = { ...contract(strike, "call"), expiration: expiry };
          return { contract: call, quote: quote(call.symbol, { delta: deltas[index], feed: "unknown" }) };
        }),
      };
    });
    await desk.poll();
    await flush();
    desk.wantChains([later.key]);
    await flush();
    expect(desk.chainFor(later.key)[0]?.call?.quote?.delta).toBe(0.3);

    deltas = [0.5, 0.3];
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    const expirySelect = host.querySelector<HTMLSelectElement>('select[aria-label="Expiration"]')!;
    await act(async () => {
      expirySelect.value = "2026-07-15 SPXW pm";
      expirySelect.dispatchEvent(new Event("change", { bubbles: true }));
      await flush();
    });
    await click(host, "Delta");
    const picked = () => host.querySelector('[aria-label="Resulting legs"] strong')?.textContent;
    expect(picked()).toBe("6010");

    deltas = [0.3, 0.5];
    await act(async () => {
      desk.selectExpiry(later.key);
      await desk.poll();
      await flush();
    });
    expect(desk.chainFor(later.key)[0]?.call?.quote?.delta).toBe(0.3);
    expect(picked()).toBe("6010");
    await click(host, "Refresh deltas");
    expect(picked()).toBe("6000");

    reject = true;
    await click(host, "Refresh deltas");
    expect(picked()).toBeUndefined();
    expect(button(host, "Add to builder").disabled).toBe(true);
    await click(host, "Center price");
    expect(picked()).toBe("6000");
  });

  it("says so when the listed strikes cannot hold the strategy", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, "Add strategy");
    act(() =>
      [...host.querySelectorAll<HTMLButtonElement>("[data-strategy]")]
        .find((each) => each.textContent?.startsWith("Iron Condor"))!
        .click(),
    );
    expect(host.querySelector('[aria-label="Strategy"]')?.textContent).toContain("No listed strikes fit");
    expect(button(host, "Replace current legs").disabled).toBe(true);
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(host.querySelector('[aria-label="Add a strategy"]')).toBeNull();
  });
});

describe("the jobs page", () => {
  const job = (over: Partial<Job> & Pick<Job, "id">): Job => ({
    jobId: `job_${over.id}`,
    name: { orderTracking: "Order tracking", tokenRefresh: "Token refresh", telemetryCleanup: "Telemetry cleanup", positionPriceCapture: "Position price capture" }[over.id],
    enabled: true,
    running: false,
    intervalSeconds: { value: 15, min: 15, max: 900 },
    waitingFor: null,
    nextRunAt: NOW + 15_000,
    lastRun: null,
    ...over,
  });
  const entry = (over: Partial<JobRun> = {}): JobRun => ({
    id: 1,
    runId: "run_example",
    runIds: ["run_example"],
    trigger: "scheduled",
    outcome: "failed",
    summary: "Failed order reads: 1",
    startedAt: NOW,
    lastStartedAt: NOW + 120_000,
    runs: 9,
    durationMs: 1_250,
    steps: [
      { at: NOW + 120_000, error: false, message: "Checked 1 of 2 open orders" },
      { at: NOW + 121_000, error: true, message: "Failed reads: 1, Schwab answered HTTP 500" },
    ],
    ...over,
  });

  async function open(runs: JobRun[] = [entry()]) {
    const setup = await ready();
    const state = {
      jobs: [
        job({ id: "orderTracking", lastRun: entry() }),
        job({
          id: "tokenRefresh",
          enabled: false,
          intervalSeconds: { value: 1_500, min: 300, max: 1_500 },
          nextRunAt: null,
        }),
        job({
          id: "telemetryCleanup",
          intervalSeconds: { value: 21_600, min: 3_600, max: 86_400 },
        }),
        job({
          id: "positionPriceCapture",
          intervalSeconds: { value: 180, min: 180, max: 180 },
          waitingFor: "marketClosed",
          nextRunAt: null,
        }),
      ],
      runs,
    };
    const listed = () => ({ jobs: state.jobs });
    setup.api.on("GET", routes.JOBS, listed);
    setup.api.on<{ job: JobId }>("GET", routes.JOB_HISTORY, (query) => ({
      runs: query.job === "orderTracking" ? state.runs : [],
    }));
    setup.api.on("POST", routes.JOB_SCHEDULE, listed);
    setup.api.on("POST", routes.RUN_JOB, listed);
    window.history.replaceState(null, "", "/#/jobs");
    const host = render(<App desk={setup.desk} />);
    await act(flush);
    return { ...setup, host, jobsState: state };
  }

  const card = (host: HTMLElement, name: string) =>
    host.querySelector<HTMLElement>(`[data-job][aria-label="${name}"]`)!;
  const changes = (api: { sent: (method: "POST", route: string) => unknown[] }) =>
    api.sent("POST", routes.JOB_SCHEDULE);
  const unchanged = { enabled: null, intervalSeconds: null };

  it("lists each job's state, schedule, last result and next run in words and ET", async () => {
    const { host } = await open();
    const tracking = card(host, "Order tracking").textContent;
    expect(tracking).toContain("Active");
    expect(tracking).toContain("Every 15 s");
    expect(tracking).toContain("Failed · Wed Jul 01 11:02 ET · Failed order reads: 1");
    expect(tracking).toContain("Wed Jul 01 11:00 ET");
    const token = card(host, "Token refresh").textContent;
    expect(token).toContain("Paused");
    expect(token).toContain("Every 25 min");
    expect(token).toContain("Not run yet");
    expect(token).toContain("None while paused");
    const capture = card(host, "Position price capture");
    expect(capture.textContent).toContain("Every 3 min");
    expect(capture.textContent).toContain("Waiting for regular option market hours");
    expect(button(capture, "Run now").disabled).toBe(true);
    expect([...capture.querySelectorAll("button")].map((control) => control.textContent)).not.toContain("Edit schedule");
  });

  it("shows and takes the telemetry cleanup interval in hours", async () => {
    const { api, host } = await open();
    const cleanup = card(host, "Telemetry cleanup");
    expect(cleanup.textContent).toContain("Every 6 h");
    await click(cleanup, "Edit schedule");
    const input = field(cleanup, "Interval (hours)");
    expect(input.value).toBe("6");
    expect(cleanup.textContent).toContain("1 to 24");
    act(() => {
      Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(input, "12");
      input.dispatchEvent(new Event("input", { bubbles: true }));
    });
    await click(cleanup, "Save");
    expect(changes(api)).toEqual([
      { ...unchanged, job: "telemetryCleanup", intervalSeconds: 43_200 },
    ]);
  });

  it("says what a job waits for instead of a next run", async () => {
    const { host, desk, jobsState } = await open();
    const shown = async (over: Partial<Job>) => {
      jobsState.jobs[1] = { ...jobsState.jobs[1]!, ...over };
      await act(() => desk.jobs.read());
      return card(host, "Token refresh");
    };
    const waiting = await shown({ enabled: true, waitingFor: "appCredentials" });
    expect(waiting.textContent).toContain("Waiting for the app key and secret");
    expect(waiting.textContent).toContain("None while waiting");
    expect(waiting.textContent).not.toContain("Active");
    expect(button(waiting, "Run now").disabled).toBe(true);
    expect((await shown({ waitingFor: "connection" })).textContent).toContain(
      "Waiting for a Schwab connection",
    );
    expect((await shown({ waitingFor: "signIn" })).textContent).toContain("Waiting for a new sign-in");
    const paused = await shown({ enabled: false });
    expect(paused.textContent).toContain("None while paused");
    const able = await shown({ enabled: true, waitingFor: null });
    expect(able.textContent).toContain("Active");
    expect(button(able, "Run now").disabled).toBe(false);
  });

  it("asks before pausing order tracking and not before resuming a job", async () => {
    const { api, host } = await open();
    const tracking = card(host, "Order tracking");
    await click(tracking, "Pause");
    const dialog = () => host.querySelector('[role="dialog"]');
    expect(dialog()?.textContent).toContain(
      "Order status and fills, and reconciliation of sends with unknown outcome, then update only when something lists orders.",
    );
    await click(host, "Back");
    expect(changes(api)).toEqual([]);
    await click(tracking, "Pause");
    await click(host, "Confirm");
    expect(dialog()).toBeNull();
    expect(changes(api)).toEqual([{ ...unchanged, job: "orderTracking", enabled: false }]);
    await click(card(host, "Token refresh"), "Resume");
    expect(dialog()).toBeNull();
    expect(changes(api)[1]).toEqual({ ...unchanged, job: "tokenRefresh", enabled: true });
  });

  it("runs a job now and shows that job's history", async () => {
    const { api, host } = await open();
    await click(card(host, "Token refresh"), "Run now");
    expect(api.sent("POST", routes.RUN_JOB)).toEqual([{ job: "tokenRefresh" }]);
    const history = host.querySelector('[aria-label="History"]')!.textContent;
    expect(history).toContain("History · Token refresh");
    expect(history).toContain("No runs recorded.");
  });

  it("sends an edited schedule and shows why the host refuses one", async () => {
    const { api, host } = await open();
    const token = card(host, "Token refresh");
    await click(token, "Edit schedule");
    const enter = (label: string, value: string) =>
      act(() => {
        const input = field(token, label);
        Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, "value")!.set!.call(
          input,
          value,
        );
        input.dispatchEvent(new Event("input", { bubbles: true }));
      });
    expect(field(token, "Interval (minutes)").value).toBe("25");
    enter("Interval (minutes)", "1.5");
    await click(token, "Save");
    expect(token.textContent).toContain("Enter a whole number.");
    expect(changes(api)).toEqual([]);

    api.on("POST", routes.JOB_SCHEDULE, () => {
      throw new HostError("Token refresh runs every 5 to 25 whole minutes", 400, "invalidRequest");
    });
    enter("Interval (minutes)", "26");
    await click(token, "Save");
    expect(changes(api)).toEqual([
      { ...unchanged, job: "tokenRefresh", intervalSeconds: 1_560 },
    ]);
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      "Token refresh runs every 5 to 25 whole minutes",
    );
    expect(token.querySelector("form")).not.toBeNull();
    await click(token, "Cancel");
    expect(host.querySelector('[role="alert"]')).toBeNull();
    expect(token.querySelector("form")).toBeNull();
  });

  it("expands an entry to its steps and marks errors in words", async () => {
    const { host } = await open();
    const row = host.querySelector<HTMLButtonElement>("[data-run] button")!;
    expect(row.textContent).toContain("Failed");
    expect(row.textContent).toContain("×9, latest Wed Jul 01 11:02 ET");
    expect(row.textContent).toContain("Scheduled · 1.3 s");
    expect(row.getAttribute("aria-expanded")).toBe("false");
    expect(host.querySelector("[data-run] ol")).toBeNull();
    act(() => row.click());
    expect(row.getAttribute("aria-expanded")).toBe("true");
    const steps = [...host.querySelectorAll("[data-run] ol li")].map((step) => step.textContent);
    expect(steps).toEqual([
      "11:02:00 ETChecked 1 of 2 open orders",
      "11:02:01 ETError: Failed reads: 1, Schwab answered HTTP 500",
    ]);
  });

  it("names an entry left by a failed on-demand read", async () => {
    const { host } = await open([entry({ trigger: "onDemand" })]);
    expect(host.querySelector("[data-run]")!.textContent).toContain("On demand · 1.3 s");
  });

  it("reads again while open, says when it cannot, and stops on leaving", async () => {
    const { api, desk, host, time, jobsState } = await open([]);
    const reads = () => api.sent("GET", routes.JOBS).length;
    const later = async () => {
      time.monotonic += 3_000;
      await act(async () => {
        desk.tick();
        await flush();
      });
    };
    await later();
    jobsState.runs = [entry({ runs: 1 })];
    await later();
    expect(host.querySelectorAll("[data-run]")).toHaveLength(1);

    api.on("GET", routes.JOBS, () => {
      throw new HostError("The local host did not respond.");
    });
    await later();
    expect(host.querySelector('main [role="alert"]')?.textContent).toBe(
      "The local host did not respond. What is shown may be old.",
    );
    expect(host.querySelectorAll("[data-job]")).toHaveLength(4);

    await visit("#/builder");
    const before = reads();
    await later();
    await later();
    expect(reads()).toBe(before);
  });
});
