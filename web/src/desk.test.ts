import { describe, expect, it } from "vitest";

import { HostError } from "./api";
import { routes, type ErrorCode } from "./api.gen";
import {
  analysis,
  analyze,
  contract,
  flush,
  MemoryStorage,
  order,
  ready,
  tokenStatus,
  workspace,
  type Workspace,
} from "./testing";

const submits = ({ api }: Workspace) => api.sent("POST", routes.ORDER_SUBMIT);

const refusal = (status: number, code: ErrorCode | null) => () => {
  throw new HostError("Refused.", status, code);
};

const marked = (storage: MemoryStorage) => storage.dump().includes("griddle.sending.");

async function reviewing(storage = new MemoryStorage()) {
  const setup = await ready(storage);
  await setup.desk.review();
  expect(setup.desk.ticket.kind).toBe("review");
  return setup;
}

describe("review and submit", () => {
  for (const status of ["working", "filled"] as const) {
    it(`starts a paper ticket after a ${status} live result`, async () => {
      const setup = await ready();
      const live = {
        mode: "live", role: "adjustment", strategyId: "strat_previous", positionId: "pos_previous",
      } as const;
      setup.desk.setTrade(live);
      setup.api.on("POST", routes.ORDER_SUBMIT, () => ({
        order: order({
          tradeMode: "live", status, submissionState: "accepted",
          brokerOrderId: "71", cancelable: status === "working",
        }),
        positionId: live.positionId,
      }));
      await setup.desk.review();
      await setup.desk.submit();
      setup.desk.editAfterResult();
      if (status === "working") {
        expect(setup.desk.confirmation?.kind).toBe("leaveOrder");
        setup.desk.confirm();
      }
      expect(setup.desk.trade).toEqual({
        mode: "paper", role: null, strategyId: null, positionId: null,
      });
      expect(setup.desk.reviewReason).toBe("Select a strategy for the new paper position.");
      setup.desk.setTrade({ ...setup.desk.trade, strategyId: "strat_fixture" });
      await setup.desk.review();
      expect(setup.api.sent("POST", routes.ORDER_PREVIEW)[1]).toMatchObject({
        trade: { mode: "paper", role: null, strategyId: "strat_fixture", positionId: null },
      });
    });
  }

  it("clearing the legs discards the trade assignment", async () => {
    const { desk } = await ready();
    desk.setTrade({ mode: "live", role: "closing", strategyId: "strat_previous", positionId: "pos_previous" });
    desk.clearLegs();
    expect(desk.trade).toMatchObject({ mode: "paper", role: null, strategyId: null, positionId: null });
  });

  it("submits only a reviewed preview, once, with its idempotency key", async () => {
    const setup = await ready();
    await setup.desk.submit();
    expect(submits(setup)).toEqual([]);

    await setup.desk.review();
    const ticket = setup.desk.ticket;
    if (ticket.kind !== "review") throw new Error("not in review");
    const first = setup.desk.submit();
    const second = setup.desk.submit();
    await Promise.all([first, second]);

    expect(submits(setup)).toEqual([
      { previewId: "preview-1", idempotencyKey: ticket.idempotencyKey },
    ]);
    expect(setup.desk.ticket.kind).toBe("result");
    expect(marked(setup.storage)).toBe(false);
  });

  it("marks the submission before it is sent and locks the builder", async () => {
    const setup = await reviewing();
    let during = false;
    setup.api.on("POST", routes.ORDER_SUBMIT, () => {
      during = marked(setup.storage) && setup.desk.builderLocked;
      setup.desk.clearLegs();
      return { order: order() };
    });
    await setup.desk.submit();
    expect(during).toBe(true);
    expect(setup.desk.legs).toHaveLength(1);
  });

  for (const [name, failure] of [
    ["a lost response", refusal(0, null)],
    ["a server error", refusal(500, "internal")],
    ["a conflict", refusal(409, "conflict")],
    ["a timeout status", refusal(408, "invalidRequest")],
    ["an unstructured refusal", refusal(400, null)],
  ] as const) {
    it(`treats ${name} as unknown and never sends it again`, async () => {
      const setup = await reviewing();
      setup.api.on("POST", routes.ORDER_SUBMIT, failure);
      await setup.desk.submit();
      for (let step = 0; step < 20; step += 1) {
        setup.time.monotonic += 5_000;
        setup.desk.tick();
        await flush();
      }
      await setup.desk.review();
      await setup.desk.submit();
      expect(setup.desk.ticket.kind).toBe("unknown");
      expect(submits(setup)).toHaveLength(1);

      // A reload must not offer a fresh ticket until the user has checked.
      const reloaded = workspace(setup.storage);
      expect(reloaded.desk.ticket.kind).toBe("unknown");
      reloaded.desk.ask({ kind: "reconciled" });
      reloaded.desk.confirm();
      expect(reloaded.desk.ticket.kind).toBe("editing");
      expect(marked(setup.storage)).toBe(false);
    });
  }

  it("returns to editing when the host refuses the request", async () => {
    const setup = await reviewing();
    setup.api.on("POST", routes.ORDER_SUBMIT, refusal(409, "previewExpired"));
    await setup.desk.submit();
    expect(setup.desk.ticket.kind).toBe("editing");
    expect(setup.desk.ticketNote).toBe("Refused.");
    expect(marked(setup.storage)).toBe(false);
  });

  it("returns to editing when the token changed under the preview", async () => {
    const setup = await reviewing();
    setup.api.on("POST", routes.ORDER_SUBMIT, refusal(409, "previewStale"));
    await setup.desk.submit();
    expect(setup.desk.ticket.kind).toBe("editing");
    expect(marked(setup.storage)).toBe(false);
  });

  it("keeps an unresolved result locked until its status settles", async () => {
    const setup = await reviewing();
    setup.api.on("POST", routes.ORDER_SUBMIT, () => ({
      order: order({ submissionState: "unknown" }),
    }));
    setup.api.on("GET", routes.ORDER_HISTORY, () => ({
      orders: [order({ submissionState: "accepted" })],
    }));
    await setup.desk.submit();
    setup.desk.editAfterResult();
    expect(setup.desk.ticket.kind).toBe("result");
    expect(marked(setup.storage)).toBe(true);

    await setup.desk.poll();
    await flush();
    expect(marked(setup.storage)).toBe(false);
    setup.desk.editAfterResult();
    expect(setup.desk.ticket.kind).toBe("editing");
  });

  const edits: [string, (setup: Workspace) => void][] = [
    ["quantity", ({ desk }) => desk.setQuantity("2")],
    ["limit", ({ desk }) => desk.setLimit("9.00")],
    ["price effect", ({ desk }) => desk.setPriceEffect("credit")],
    ["time in force", ({ desk }) => desk.setTimeInForce("gtc")],
    ["leg side", ({ desk }) => desk.flipSide(0)],
    ["strike", ({ desk }) => desk.moveStrike(0, contract(6005, "call"))],
    ["new leg", ({ desk }) => desk.addLeg(contract(6005, "call"), "sellToOpen")],
    ["removed leg", ({ desk }) => desk.removeLeg(0)],
  ];
  for (const [name, edit] of edits) {
    it(`leaves review when the ${name} changes`, async () => {
      const setup = await reviewing();
      edit(setup);
      expect(setup.desk.ticket.kind).toBe("editing");
      await setup.desk.submit();
      expect(submits(setup)).toEqual([]);
    });
  }

  const staleness: [string, (setup: Workspace) => void | Promise<void>][] = [
    ["the review window passes", ({ time }) => void (time.monotonic += 30_000)],
    ["the wall clock passes it", ({ time }) => void (time.wall += 30_000)],
    [
      "quotes go stale",
      async ({ desk, state }) => {
        state.feed = "stale";
        await desk.poll();
        await flush();
      },
    ],
    [
      "the trade mode changes",
      ({ desk }) => {
        desk.setTrade({ ...desk.trade, mode: "live" });
      },
    ],
    [
      "the host stops answering",
      async ({ api, desk }) => {
        api.on("GET", routes.HEALTH, refusal(0, null));
        await desk.poll();
      },
    ],
    [
      "the token changes",
      async ({ desk, state }) => {
        state.token = tokenStatus({ connectionId: "second" });
        await desk.poll();
      },
    ],
  ];
  for (const [name, happen] of staleness) {
    it(`leaves review when ${name}`, async () => {
      const setup = await reviewing();
      await happen(setup);
      await setup.desk.submit();
      expect(setup.desk.ticket.kind).toBe("editing");
      expect(submits(setup)).toEqual([]);
    });
  }

  it("drops a preview that arrives after an edit, even one since undone", async () => {
    const setup = await ready();
    let release: (value: unknown) => void = () => {};
    setup.api.on("POST", routes.ORDER_PREVIEW, () => new Promise((done) => (release = done)));
    const pending = setup.desk.review();
    setup.desk.setQuantity("3");
    setup.desk.setQuantity("1");
    release({
      previewId: "late",
      createdAt: setup.time.wall,
      reviewExpiresAt: setup.time.wall + 30_000,
      trade: setup.desk.trade,
      schwabStrategyType: "NONE",
    });
    await pending;
    expect(setup.desk.ticket.kind).toBe("editing");
  });

  it("follows the host midpoint until the limit is typed", async () => {
    const setup = await ready();
    expect(setup.desk.limitText).toBe("1050.00");
    setup.desk.setLimit("10.12345");
    await analyze(setup);
    expect(setup.desk.limitText).toBe("10.12345");
    expect(setup.desk.reviewReason).toBe("Enter a valid limit for the selected direction and unit.");
  });

  it("submits a 955 dollar spread limit to review as 9.55 premium points", async () => {
    const { desk, api } = await ready();
    desk.setLimit("955");
    desk.setLimitUnit("points");
    expect(desk.limitText).toBe("9.55");
    desk.setLimitUnit("cash");
    expect(desk.limitText).toBe("955.00");
    await desk.review();
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toMatchObject([
      { ticket: { quantity: 1, limit: { effect: "debit", price: 95_500 } } },
    ]);
  });

  it("uses the host's spread direction for a typed cash amount until explicitly overridden", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    const credit = { effect: "credit", price: 95_500 } as const;
    const debit = { effect: "debit", price: 95_500 } as const;
    const price = (mid: typeof credit | typeof debit) => ({
      ...analysis, market: { natural: mid, mid, passive: mid, bid: mid, ask: mid },
    });
    api.on("POST", routes.ANALYZE, () => price(credit));
    await analyze(setup);
    desk.setLimit("955");
    expect(desk.orderLimit).toEqual(credit);
    api.on("POST", routes.ANALYZE, () => price(debit));
    await analyze(setup);
    expect(desk.limitText).toBe("955");
    expect(desk.orderLimit).toEqual(debit);
    desk.setPriceEffect("credit");
    expect(desk.orderLimit).toEqual(credit);
  });

  it("does not guess a direction for a priced spread when the package quotes are unavailable", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    api.on("POST", routes.ANALYZE, () => ({ ...analysis, market: null }));
    await analyze(setup);
    desk.setLimit("955");
    await desk.review();
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toEqual([]);
    desk.setPriceEffect("credit");
    await desk.review();
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toMatchObject([
      { ticket: { limit: { effect: "credit", price: 95_500 } } },
    ]);
  });

  it("reviews a Day market order without sending the limit draft", async () => {
    const { desk, api } = await ready();
    desk.setLimit("955");
    desk.setTimeInForce("gtc");
    desk.setOrderExecution("market");
    desk.setTimeInForce("gtc");
    await desk.review();
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toMatchObject([
      { ticket: { execution: "market", limit: null, timeInForce: "day" } },
    ]);
  });

  it("returns to a limit ticket after submitting a market order and choosing New order", async () => {
    const { desk, api } = await ready();
    desk.setOrderExecution("market");
    api.on("POST", routes.ORDER_SUBMIT, () => ({ order: order({ status: "filled" }) }));
    await desk.review();
    await desk.submit();
    desk.editAfterResult();
    desk.setTrade({ ...desk.trade, strategyId: "strat_fixture" });
    await desk.review();
    expect(api.sent("POST", routes.ORDER_PREVIEW)[1]).toMatchObject({
      ticket: { limit: { effect: "debit", price: 105_000 }, timeInForce: "day" },
    });
  });

  for (const [name, remove] of [
    ["clearing the ticket", ({ desk }: Workspace) => desk.clearLegs()],
    ["removing the last leg", ({ desk }: Workspace) => desk.removeLeg(0)],
  ] as const) {
    it(`returns to Limit after ${name}`, async () => {
      const setup = await ready();
      setup.desk.setOrderExecution("market");
      remove(setup);
      expect(setup.desk.orderExecution).toBe("limit");
    });
  }
});

describe("cancel", () => {
  async function working(over = {}) {
    const open = order({ status: "working", submissionState: "accepted", cancelable: true, ...over });
    const setup = await reviewing();
    setup.api.on("POST", routes.ORDER_SUBMIT, () => ({ order: open }));
    setup.api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [open] }));
    await setup.desk.submit();
    await flush();
    return { setup, open };
  }
  const cancels = ({ api }: Workspace) => api.sent("POST", routes.CANCEL_ORDER);

  it("cancels only after confirmation and only when the host allows it", async () => {
    const { setup, open } = await working();
    setup.desk.ask({ kind: "cancel", orderId: open.orderId });
    setup.desk.dismissConfirmation();
    setup.desk.confirm();
    expect(cancels(setup)).toEqual([]);

    const { setup: refused } = await working({ cancelable: false });
    refused.desk.ask({ kind: "cancel", orderId: open.orderId });
    refused.desk.confirm();
    expect(cancels(refused)).toEqual([]);
  });

  it("shows the canceled order and follows its status", async () => {
    const { setup, open } = await working();
    const canceling = { ...open, status: "pendingCancel", cancelable: false };
    setup.api.on("POST", routes.CANCEL_ORDER, () => ({
      cancellationState: "pending",
      order: canceling,
    }));
    setup.api.on("GET", routes.ORDER_HISTORY, () => ({
      orders: [{ ...canceling, status: "canceled" }],
    }));
    setup.desk.ask({ kind: "cancel", orderId: open.orderId });
    setup.desk.confirm();
    await flush();
    expect(cancels(setup)).toEqual([{ orderId: open.orderId }]);
    expect(setup.desk.notice?.tone).toBe("info");
    expect(setup.desk.ticket).toMatchObject({ kind: "result", order: { status: "canceled" } });
  });

  it("reports an unknown outcome without retrying, and allows the user to", async () => {
    const { setup, open } = await working();
    setup.api.on("POST", routes.CANCEL_ORDER, refusal(503, "brokerUnavailable"));
    setup.desk.ask({ kind: "cancel", orderId: open.orderId });
    setup.desk.confirm();
    await flush();
    expect(setup.desk.notice?.text).toContain("Cancel status unknown");
    expect(setup.desk.notice?.tone).toBe("warn");
    expect(cancels(setup)).toHaveLength(1);
    expect(setup.desk.canCancel(open)).toBe(true);
  });

  it("asks before leaving an order that is still open", async () => {
    const { setup, open } = await working();
    setup.desk.editAfterResult();
    expect(setup.desk.ticket.kind).toBe("result");
    expect(setup.desk.confirmation).toEqual({ kind: "leaveOrder", orderId: open.orderId });
    setup.desk.dismissConfirmation();
    expect(setup.desk.ticket.kind).toBe("result");
    setup.desk.editAfterResult();
    setup.desk.confirm();
    expect(setup.desk.ticket.kind).toBe("editing");
    expect(submits(setup)).toHaveLength(1);
  });

  it("withdraws that question once the order is no longer open", async () => {
    const { setup, open } = await working();
    setup.desk.editAfterResult();
    setup.api.on("GET", routes.ORDER_HISTORY, () => ({
      orders: [{ ...open, status: "filled", cancelable: false }],
    }));
    await setup.desk.poll();
    await flush();
    expect(setup.desk.confirmation).toBeNull();
    expect(setup.desk.ticket).toMatchObject({ kind: "result", order: { status: "filled" } });
  });

  it("shows why the host refused", async () => {
    const { setup, open } = await working();
    setup.api.on("POST", routes.CANCEL_ORDER, refusal(404, "notFound"));
    setup.desk.ask({ kind: "cancel", orderId: open.orderId });
    setup.desk.confirm();
    await flush();
    expect(setup.desk.notice).toEqual({ text: "Refused.", tone: "neg" });
  });
});

describe("token changes", () => {
  it("discards market data read with the earlier token", async () => {
    const setup = await ready();
    setup.desk.applyToken(tokenStatus({ connectionId: "second" }));
    expect(setup.desk.chain).toEqual([]);
    expect(setup.desk.underlying).toBeNull();
  });

  it("closes a question asked about the earlier account", async () => {
    const setup = await ready();
    setup.desk.ask({ kind: "cancel", orderId: "order-1" });
    setup.desk.applyToken(tokenStatus({ connectionId: "second" }));
    expect(setup.desk.confirmation).toBeNull();
  });

  it("stays online and reviewable when only the token status fails", async () => {
    const setup = await reviewing();
    setup.api.on("GET", routes.TOKEN, refusal(502, "brokerUnavailable"));
    await setup.desk.poll();
    await flush();
    expect(setup.desk.health).not.toBeNull();
    expect(setup.desk.connectionError).toBeNull();
    expect(setup.desk.tokenUnknown).toBe(true);
    expect(setup.desk.ticket.kind).toBe("review");

    setup.api.on("GET", routes.TOKEN, () => setup.state.token);
    await setup.desk.poll();
    expect(setup.desk.tokenUnknown).toBe(false);
  });

  it("does not let an earlier status read undo an invalidation", async () => {
    const setup = await ready();
    let release: (value: unknown) => void = () => {};
    setup.api.on("GET", routes.TOKEN, () => new Promise((done) => (release = done)));
    const poll = setup.desk.poll();
    await flush();
    const gone = tokenStatus({ connectionId: "gone", connected: false, validUntil: null });
    setup.api.on("DELETE", routes.TOKEN, () => gone);
    setup.api.on("GET", routes.EXPIRATIONS, refusal(401, "brokerAuthRequired"));
    await setup.desk.invalidateToken();
    release(tokenStatus());
    await poll;
    expect(setup.desk.token?.connected).toBe(false);
  });
});

describe("builder", () => {
  it("keeps spot, leg quotes and the review when only the listed expiry changes", async () => {
    const setup = await reviewing();
    const legSymbol = setup.desk.legs[0]!.order.symbol;
    expect(setup.desk.selectedLeg).toBeNull();
    setup.desk.selectExpiry({ date: "2026-07-15", root: "SPXW", settlement: "pm" });
    expect(setup.desk.spot).toBe(60_000_000);
    expect(setup.desk.quote(legSymbol)).toBeDefined();
    expect(setup.desk.ticket.kind).toBe("review");
    await flush();
    expect(setup.desk.ticket.kind).toBe("review");
  });

  it("shows an index by one name but asks the host with its own symbols", async () => {
    const setup = workspace();
    const { api, desk } = setup;
    const listed = { key: { date: "2026-07-08", root: "SPXW", settlement: "pm" }, settlementAt: null, daysToExpiration: 7 };
    api.on("GET", routes.EXPIRATIONS, () => ({ symbol: "$SPX", expirations: [listed] }));
    await desk.poll();
    await flush();
    desk.addLeg(contract(6000, "call"), "buyToOpen");
    desk.setSymbolInput("spxw");
    desk.loadSymbol();
    expect(desk.confirmation).toBeNull();
    expect(desk.symbolInput).toBe("SPX");
    desk.setSymbolInput("AAPL");
    desk.loadSymbol();
    desk.dismissConfirmation();
    expect(desk.symbolInput).toBe("SPX");
    expect(desk.legs).toHaveLength(1);
    expect(api.sent("GET", routes.OPTION_CHAIN).at(-1)).toMatchObject({
      symbol: "$SPX",
      root: "SPXW",
    });
  });

  it("keeps at most four legs and confirms before a symbol switch drops them", async () => {
    const setup = await ready();
    for (const strike of [5995, 6000, 6005]) {
      setup.desk.addLeg(contract(strike, "put"), "buyToOpen");
    }
    setup.desk.addLeg(contract(6005, "call"), "buyToOpen");
    expect(setup.desk.legs).toHaveLength(4);
    expect(setup.desk.notice?.text).toMatch("up to 4, so remove 1 first");

    setup.desk.setSymbolInput("AAPL");
    setup.desk.loadSymbol();
    expect(setup.desk.symbol).toBe("SPX");
    setup.desk.confirm();
    expect(setup.desk.symbol).toBe("AAPL");
    expect(setup.desk.legs).toEqual([]);
  });
});

describe("expiries", () => {
  it("are read again when the ET date changes, not the UTC one", async () => {
    const setup = workspace();
    const { api, desk, time } = setup;
    const listed = (date: string) => ({
      key: { date, root: "SPXW", settlement: "pm" },
      settlementAt: null,
      daysToExpiration: 0,
    });
    let dates = ["2026-07-01", "2026-07-02"];
    api.on("GET", routes.EXPIRATIONS, () => ({ symbol: "SPX", expirations: dates.map(listed) }));
    const read = () => api.sent("GET", routes.EXPIRATIONS).length;
    const pollAt = async (wall: number) => {
      time.wall = wall;
      await desk.poll();
      await flush();
    };

    // 19:59 and 20:01 ET on 1 July: the UTC date changes, the market's does not.
    await pollAt(Date.UTC(2026, 6, 1, 23, 59));
    await pollAt(Date.UTC(2026, 6, 2, 0, 1));
    expect(read()).toBe(1);
    expect(desk.activeExpiry?.date).toBe("2026-07-01");

    dates = ["2026-07-02", "2026-07-03"];
    await pollAt(Date.UTC(2026, 6, 2, 4, 1));
    expect(read()).toBe(2);
    expect(desk.expirations?.map((item) => item.key.date)).toEqual(dates);
    // The selected one has passed.
    expect(desk.activeExpiry?.date).toBe("2026-07-02");
    expect(api.sent("GET", routes.OPTION_CHAIN).at(-1)).toMatchObject({ date: "2026-07-02" });
  });
});
