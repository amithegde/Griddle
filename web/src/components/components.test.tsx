// @vitest-environment jsdom
import { act, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import { afterEach, beforeAll, describe, expect, it, vi } from "vitest";

import { HostError } from "../api";
import { routes, type Job, type JobId, type JobRun } from "../api.gen";
import {
  analysis,
  analyze,
  contract,
  flush,
  NOW,
  order,
  ready,
  tokenStatus,
  workspace,
} from "../testing";
import { App } from "./App";
import { tokenSummary } from "./Header";
import { TokenModal } from "./TokenModal";

beforeAll(() => {
  Object.assign(globalThis, { IS_REACT_ACT_ENVIRONMENT: true });
  // Synthetic pointers are never active, so capturing one would throw.
  Element.prototype.setPointerCapture = () => {};
});

const mounted: (() => void)[] = [];
afterEach(() => {
  for (const unmount of mounted.splice(0)) act(unmount);
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  window.localStorage.clear();
  window.history.replaceState(null, "", "/");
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
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const tones = [...host.querySelectorAll(".token-status dd")].map((dd) => dd.className);
    expect(tones).toEqual(["warn", "", "warn", "", "pos", "warn", "neg"]);
    expect(tokenSummary(refused, NOW)).toEqual(["Sign-in 7d 0h", "warn"]);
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

    expect(side.textContent).toContain("Buy to open 1 · SPX 6000C 7/8/26");
    await click(host, "Submit order");
    expect(side.textContent).toContain("Status unknown. Check your orders at Schwab before resubmitting.");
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

describe("builder", () => {
  // The chain lists 5995, 6000 and 6005; spot 6000 sits mid-line, 12px a strike.
  const line = (host: HTMLElement) => host.querySelector<HTMLElement>(".strike-line")!;
  const menu = () => document.querySelector<HTMLElement>('[role="menu"]');
  const item = (name: string) =>
    [...menu()!.querySelectorAll<HTMLButtonElement>("button")].find(
      (b) => b.getAttribute("aria-label") === name || b.textContent!.startsWith(name),
    )!;
  const pointer = (target: Element, type: string, clientX: number, buttons = 1) =>
    act(() => {
      target.dispatchEvent(
        new MouseEvent(type, { bubbles: true, clientX, button: 0, buttons }),
      );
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

  it("pans on a drag of 4px or more without opening the menu", async () => {
    const { host } = await open();
    const at = () => [...host.querySelectorAll<HTMLElement>(".tick")].map((t) => t.style.left);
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
    await choose("Exclude");
    expect(desk.legs[0]?.excluded).toBe(true);
    tap(chip(host, "Short 6000P"), 400);
    await choose("Change expiration");
    expect(host.textContent).toContain("Pick a date for 6000P");
    act(() => {
      window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" }));
    });
    expect(desk.pickingExpiry).toBe(false);
    tap(chip(host, "Short 6000P"), 400);
    await choose("Remove");
    expect(desk.legs).toEqual([]);
    expect(menu()).toBeNull();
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

describe("the feed badge", () => {
  it("tells the quote time, or why there are no quotes, in its tooltip", async () => {
    const { api, desk } = await ready();
    const host = render(<App desk={desk} />);
    const badge = () => host.querySelector<HTMLElement>(".symbol-bar .badge")!;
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

const key = (name: string) =>
  act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: name, cancelable: true })));

async function visit(hash: string) {
  await act(async () => {
    window.location.hash = hash;
    await flush();
  });
}

describe("pages", () => {
  const nav = (host: HTMLElement) => [...host.querySelectorAll<HTMLAnchorElement>(".header nav a")];
  const current = (host: HTMLElement) =>
    nav(host).find((link) => link.getAttribute("aria-current") === "page")?.textContent;

  it("opens the builder by default and the page the fragment names", async () => {
    window.history.replaceState(null, "", "/#/analytics");
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    expect(nav(host).map((link) => [link.textContent, link.getAttribute("href")])).toEqual([
      ["Positions", "#/positions"],
      ["Builder", "#/builder"],
      ["Analytics", "#/analytics"],
      ["Jobs", "#/jobs"],
    ]);
    expect(current(host)).toBe("Analytics");
    expect(host.querySelector(".placeholder")?.textContent).toBe(
      "Not built yet: this page will analyze held positions.",
    );
    await visit("#/unknown");
    expect(current(host)).toBe("Builder");
    expect(host.querySelector(".symbol-bar")).not.toBeNull();
    expect(host.querySelector(".placeholder")).toBeNull();
  });

  it("keeps the legs, the strike scroll and the ticket across a switch", async () => {
    const { api, desk } = await ready();
    const host = render(<App desk={desk} />);
    const ticks = () => [...host.querySelectorAll<HTMLElement>(".tick")].map((t) => t.style.left);
    act(() => {
      host
        .querySelector(".strike-line")!
        .dispatchEvent(new KeyboardEvent("keydown", { key: "ArrowRight", bubbles: true }));
    });
    const scrolled = ticks();
    await click(host, "Review order");
    const calls = api.calls.length;

    await act(async () => {
      nav(host)[0]!.click();
      await flush();
    });
    expect(current(host)).toBe("Positions");
    expect(host.querySelector(".placeholder")?.textContent).toBe(
      "Not built yet: this page will list held positions.",
    );
    expect(host.querySelector(".builder, .symbol-bar, .side")).toBeNull();
    expect(host.querySelector(".header .account")).not.toBeNull();
    expect(api.calls).toHaveLength(calls);

    await visit("#/builder");
    expect(desk.legs).toHaveLength(1);
    expect(ticks()).toEqual(scrolled);
    expect(button(host, "Submit order")).toBeDefined();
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
    act(() => host.querySelector<HTMLButtonElement>(".account")!.click());
    key("Escape");
    expect(host.querySelector(".account-dialog")).toBeNull();
    act(() => desk.ask({ kind: "reconciled" }));
    expect(host.querySelector('[role="dialog"]')).not.toBeNull();
    key("Escape");
    expect(desk.confirmation).toBeNull();

    // And they work again on the builder.
    await visit("#/builder");
    key("c");
    expect(desk.view).toBe("chain");
  });

  it("drops the strategy dialog with the builder and keeps the banner and notices", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, " Add strategy");
    expect(host.querySelector(".strategy-dialog")).not.toBeNull();
    await visit("#/positions");
    expect(host.querySelector(".strategy-dialog")).toBeNull();
    act(() => {
      desk.notice = "A refused action.";
      desk.applyToken(tokenStatus({ connectionId: "none", connected: false }));
    });
    expect(host.querySelector(".first-run")?.textContent).toContain("Not connected to Schwab.");
    expect(host.querySelector(".notice")?.textContent).toContain("A refused action.");
    await visit("#/builder");
    expect(host.querySelector(".strategy-dialog")).toBeNull();
  });
});

describe("automatic refresh", () => {
  const box = (host: HTMLElement) => field(host, "Refresh the access token automatically");
  const row = (host: HTMLElement) =>
    [...host.querySelectorAll(".token-status > div")].find(
      (each) => each.querySelector("dt")?.textContent === "Automatic refresh",
    )!.querySelector("dd")!.textContent;
  const refreshable = { refreshAvailable: true, appCredentials: "saved" as const };

  it("applies on the change itself and shows what the host then does", async () => {
    const { api, desk, state } = workspace();
    desk.applyToken(tokenStatus(refreshable));
    api.on<{ enabled: boolean }>("POST", routes.TOKEN_AUTO_REFRESH, ({ enabled }) => {
      return (state.token = tokenStatus({ ...refreshable, autoRefresh: enabled }));
    });
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
    expect(row(host)).toBe("5 minutes before expiry, with saved app credentials");
    expect(api.sent("POST", routes.SIGN_IN)).toEqual([]);
    await change();
    expect(api.sent("POST", routes.TOKEN_AUTO_REFRESH)).toEqual([
      { enabled: true },
      { enabled: false },
    ]);
    expect(box(host).checked).toBe(false);
  });

  it("shows the lead time the host is set to", () => {
    const { desk } = workspace();
    desk.applyToken(
      tokenStatus({ ...refreshable, autoRefresh: true, autoRefreshLeadMinutes: 12 }),
    );
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    expect(row(host)).toBe("12 minutes before expiry, with saved app credentials");
  });

  it("stays as the host has it when the change is refused", async () => {
    const { api, desk } = workspace();
    desk.applyToken(tokenStatus());
    api.on("POST", routes.TOKEN_AUTO_REFRESH, () => {
      throw new HostError("Host storage or processing failed", 500, "internal");
    });
    const host = render(<TokenModal desk={desk} close={() => {}} />);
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
      return render(<TokenModal desk={desk} close={() => {}} />);
    };
    const unkeyed = shown({ autoRefresh: true });
    expect(unkeyed.textContent).toContain("Automatic refresh needs the app key and secret");
    expect(row(unkeyed)).toBe("No. Validity ends at access expiry.");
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

  it("lays the dialog out in three columns under the warnings", () => {
    const { desk } = workspace();
    desk.applyToken({ ...EXPIRED, signInError: "It expired." });
    const host = render(<TokenModal desk={desk} close={() => {}} />);
    const columns = [...host.querySelectorAll(".account-columns > section")];
    expect(columns).toHaveLength(3);
    expect(columns[0]!.querySelector(".token-status")).not.toBeNull();
    expect(columns[0]!.textContent).toContain("Invalidate token");
    expect(columns[1]!.textContent).toContain("Refresh the access token automatically");
    expect(columns[1]!.textContent).toContain("Connect with Schwab");
    expect(columns[2]!.textContent).toContain("Or paste token JSON");
    const above = [...host.querySelectorAll('.account-dialog > .warnings, [role="alert"]')];
    expect(above).toHaveLength(2);
    expect(above.every((each) => each.closest(".account-columns") === null)).toBe(true);
  });
});

describe("the strategy dialog", () => {
  it("previews the chosen strategy and adds it", async () => {
    const { api, desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, " Add strategy");
    const item = (name: string) =>
      [...host.querySelectorAll<HTMLButtonElement>(".strategy-item")].find((each) =>
        each.firstChild?.textContent?.startsWith(name),
      )!;
    act(() => item("Long Straddle").click());
    const legs = [...host.querySelectorAll(".strategy-legs li")].map((each) => each.textContent);
    expect(legs).toEqual(["Buy 16000P7/8", "Buy 16000C7/8"]);
    const before = api.sent("POST", routes.ANALYZE).length;
    await act(() => new Promise((resolve) => setTimeout(resolve, 200)));
    expect(api.sent("POST", routes.ANALYZE)).toHaveLength(before + 1);
    expect(host.querySelector(".strategy-figures")?.textContent).toContain("Unlimited");

    // The typed letter is not the chain view's shortcut, and Escape only closes the dialog.
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "c" })));
    expect(desk.view).toBe("builder");
    await click(host, "Replace current legs");
    expect(host.querySelector(".strategy-dialog")).toBeNull();
    expect(desk.legs.map((leg) => leg.contract.right)).toEqual(["put", "call"]);
  });

  it("asks for a width only where the strategy has one, and centers once spot is known", async () => {
    const { desk } = await ready();
    const underlying = desk.underlying;
    desk.underlying = null;
    const host = render(<App desk={desk} />);
    await click(host, " Add strategy");
    const detail = () => host.querySelector(".strategy-detail")!.textContent;
    const choose = (name: string) =>
      act(() =>
        [...host.querySelectorAll<HTMLButtonElement>(".strategy-item")]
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
    expect(host.querySelectorAll(".strategy-legs li")).toHaveLength(2);
  });

  it("says so when the listed strikes cannot hold the strategy", async () => {
    const { desk } = await ready();
    const host = render(<App desk={desk} />);
    await click(host, " Add strategy");
    act(() =>
      [...host.querySelectorAll<HTMLButtonElement>(".strategy-item")]
        .find((each) => each.textContent?.startsWith("Iron Condor"))!
        .click(),
    );
    expect(host.querySelector(".strategy-detail")?.textContent).toContain("No listed strikes fit");
    expect(button(host, "Replace current legs").disabled).toBe(true);
    act(() => void window.dispatchEvent(new KeyboardEvent("keydown", { key: "Escape" })));
    expect(host.querySelector(".strategy-dialog")).toBeNull();
  });
});

describe("the jobs page", () => {
  const job = (over: Partial<Job> & Pick<Job, "id">): Job => ({
    enabled: true,
    running: false,
    intervalSeconds: { value: 15, min: 15, max: 900 },
    leadMinutes: null,
    nextRunAt: NOW + 15_000,
    lastRun: null,
    ...over,
  });
  const entry = (over: Partial<JobRun> = {}): JobRun => ({
    id: 1,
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
          intervalSeconds: { value: 30, min: 15, max: 120 },
          leadMinutes: { value: 5, min: 3, max: 25 },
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
    host.querySelector<HTMLElement>(`.job[aria-label="${name}"]`)!;
  const changes = (api: { sent: (method: "POST", route: string) => unknown[] }) =>
    api.sent("POST", routes.JOB_SCHEDULE);
  const unchanged = { enabled: null, intervalSeconds: null, leadMinutes: null };

  it("lists each job's state, schedule, last result and next run in words and ET", async () => {
    const { host } = await open();
    const tracking = card(host, "Order tracking").textContent;
    expect(tracking).toContain("Active");
    expect(tracking).toContain("Every 15 s");
    expect(tracking).toContain("Failed · Wed Jul 01 11:02 ET · Failed order reads: 1");
    expect(tracking).toContain("Wed Jul 01 11:00 ET");
    const token = card(host, "Token refresh").textContent;
    expect(token).toContain("Paused");
    expect(token).toContain("Every 30 s, renewing 5 min before expiry");
    expect(token).toContain("Not run yet");
    expect(token).toContain("None while paused");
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
    const history = host.querySelector(".job-history")!.textContent;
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
    enter("Interval (seconds)", "1.5");
    await click(token, "Save");
    expect(token.textContent).toContain("Enter whole numbers.");
    expect(changes(api)).toEqual([]);

    api.on("POST", routes.JOB_SCHEDULE, () => {
      throw new HostError("Token refresh checks every 15 to 120 seconds", 400, "invalidRequest");
    });
    enter("Interval (seconds)", "500");
    enter("Renew before expiry", "10");
    await click(token, "Save");
    expect(changes(api)).toEqual([
      { ...unchanged, job: "tokenRefresh", intervalSeconds: 500, leadMinutes: 10 },
    ]);
    expect(host.querySelector('[role="alert"]')?.textContent).toBe(
      "Token refresh checks every 15 to 120 seconds",
    );
    expect(token.querySelector("form")).not.toBeNull();
    await click(token, "Cancel");
    expect(host.querySelector('[role="alert"]')).toBeNull();
    expect(token.querySelector("form")).toBeNull();
  });

  it("expands an entry to its steps and marks errors in words", async () => {
    const { host } = await open();
    const row = host.querySelector<HTMLButtonElement>(".run")!;
    expect(row.textContent).toContain("Failed");
    expect(row.textContent).toContain("×9, latest Wed Jul 01 11:02 ET");
    expect(row.textContent).toContain("Scheduled · 1.3 s");
    expect(row.getAttribute("aria-expanded")).toBe("false");
    expect(host.querySelector(".run-steps")).toBeNull();
    act(() => row.click());
    expect(row.getAttribute("aria-expanded")).toBe("true");
    const steps = [...host.querySelectorAll(".run-steps li")].map((step) => step.textContent);
    expect(steps).toEqual([
      "11:02:00 ETChecked 1 of 2 open orders",
      "11:02:01 ETError: Failed reads: 1, Schwab answered HTTP 500",
    ]);
  });

  it("names an entry left by a failed on-demand read", async () => {
    const { host } = await open([entry({ trigger: "onDemand" })]);
    expect(host.querySelector(".run")!.textContent).toContain("On demand · 1.3 s");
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
    expect(host.querySelectorAll(".run")).toHaveLength(1);

    api.on("GET", routes.JOBS, () => {
      throw new HostError("The local host did not respond.");
    });
    await later();
    expect(host.querySelector('.jobs [role="alert"]')?.textContent).toBe(
      "The local host did not respond. What is shown may be old.",
    );
    expect(host.querySelectorAll(".job")).toHaveLength(2);

    await visit("#/builder");
    const before = reads();
    await later();
    await later();
    expect(reads()).toBe(before);
  });
});
