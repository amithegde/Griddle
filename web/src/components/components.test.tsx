// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { HostError } from "../api";
import { routes } from "../api.gen";
import { flush, NOW, ready, tokenStatus, workspace } from "../testing";
import { App } from "./App";
import { tokenSummary } from "./Header";
import { TokenModal } from "./TokenModal";

beforeAll(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
});

const mounted: (() => void)[] = [];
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

const TOKEN = '{"tokenDictionary":{"accessToken":"fake-access-value"}}';

function field(host: HTMLElement, label: string): HTMLInputElement {
  const found = [...host.querySelectorAll("label")].find((l) => l.textContent?.startsWith(label));
  const input = found?.querySelector<HTMLInputElement>("input, textarea");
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
  const token = field(host, "Or paste token JSON");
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
    const show = () => act(() => host.querySelector<HTMLButtonElement>(".account")!.click());
    const link = () => host.querySelector<HTMLAnchorElement>(".account-dialog a");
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

    // Closing the dialog does not lose it.
    await click(host, "Close");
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
    act(() => host.querySelector<HTMLButtonElement>(".account")!.click());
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const tones = () => [...host.querySelectorAll(".token-status dd")].map((dd) => dd.className);
    expect(tones()).toEqual(["pos", "", "pos", "", "pos", "pos", ""]);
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const tones = [...host.querySelectorAll(".token-status dd")].map((dd) => dd.className);
    expect(tones).toEqual(["warn", "", "warn", "", "pos", "warn", "neg"]);
    expect(tokenSummary(unanswered, NOW)[1]).toBe("warn");
  });

  it("forgets saved credentials", async () => {
    const { api, desk } = workspace();
    desk.applyToken(tokenStatus({ savedCredentials: true, appCredentials: "saved" }));
    api.on("DELETE", routes.SCHWAB_CREDENTIALS, () => tokenStatus());
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    expect(host.textContent).toContain("Saved credentials are used when these are empty.");
    await click(host, "Forget saved credentials");
    expect(api.sent("DELETE", routes.SCHWAB_CREDENTIALS)).toHaveLength(1);
    expect(host.textContent).not.toContain("Forget saved credentials");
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const tones = () => [...host.querySelectorAll(".token-status dd")].map((dd) => dd.className);
    expect(tones()).toEqual(["neg", "", "neg", "", "pos", "neg", "neg"]);
    expect(host.textContent).not.toContain("held in the host's memory. Connect");
    expect(host.textContent).not.toContain("are used when these are empty");

    const gone = workspace().desk;
    gone.applyToken(tokenStatus({ connected: false, validUntil: null }));
    const other = render(<TokenModal desk={gone} close={() => {}} />);
    const rows = [...other.querySelectorAll(".token-status dd")].map((dd) => dd.className);
    expect(rows).toEqual(["neg", "", "", "", "", "", ""]);
  });

  it("says how long the sign-in remains and that the app key renews it", async () => {
    const { api, desk, storage } = workspace();
    desk.applyToken(EXPIRED);
    api.on("POST", routes.TOKEN_APP, () =>
      tokenStatus({ refreshAvailable: true, appCredentials: "entered" }),
    );
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
});


describe("token modal", () => {
  it("sends what was pasted once and keeps none of it", async () => {
    const { api, desk, storage, state } = workspace();
    api.on("POST", routes.TOKEN, () => (state.token = tokenStatus({ connectionId: "pasted" })));
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const fields = paste(host);
    expect(fields.map((input) => input.getAttribute("autocomplete"))).toEqual([
      "off",
      "off",
      "off",
    ]);

    await click(host, "Connect token");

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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const fields = paste(host);
    await click(host, "Connect token");
    expect(fields.map((input) => input.value)).toEqual(["", "", ""]);
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      "The token JSON was not recognized.",
    );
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
  it("shows the token as unknown, not expired, after one failed poll", async () => {
    const setup = await ready();
    const host = render(<App desk={setup.desk} />);
    setup.api.on("GET", routes.HEALTH, () => {
      throw new HostError("The local host did not respond.");
    });
    await act(async () => {
      await setup.desk.poll();
    });
    const account = host.querySelector(".account")!;
    expect(account.textContent).toBe("Token –");
  });

  it("repeats the order mode and warnings on review and shows an unknown outcome", async () => {
    const setup = await ready();
    setup.api.on("POST", routes.ORDER_SUBMIT, () => {
      throw new HostError("The local host did not respond.");
    });
    const host = render(<App desk={setup.desk} />);
    await click(host, "Review order");
    const side = host.querySelector<HTMLElement>(".side")!;
    expect(side.textContent).toContain("Order warnings");
    expect(side.textContent).toContain("Limit is below the market.");
    expect(side.querySelectorAll(".badge")[1]?.textContent).toBe("DRY RUN");
    expect(document.activeElement).not.toBe(button(host, "Submit order"));

    await click(host, "Submit order");
    expect(side.textContent).toContain("Status unknown. Check Open orders before resubmitting.");
    expect(setup.api.sent("POST", routes.ORDER_SUBMIT)).toHaveLength(1);
  });

  it("leaves review on Escape and tells a first-time user where to paste", async () => {
    const setup = await ready();
    const host = render(<App desk={setup.desk} />);
    await click(host, "Review order");
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(setup.desk.ticket.kind).toBe("editing");

    act(() => setup.desk.applyToken(tokenStatus({ connectionId: "none", connected: false })));
    expect(host.textContent).toContain("paste your token JSON using the user icon");
  });
});
