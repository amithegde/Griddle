import { describe, expect, it } from "vitest";

import { routes, type AnalyzePositionResponse } from "./api.gen";
import {
  analysis,
  analyze,
  contract,
  expiration,
  flush,
  heldPosition,
  order,
  position,
  ready,
  type Workspace,
} from "./testing";

const call = contract(6000, "call");

/** The builder on a position that holds one long 6000 call. */
async function holding(): Promise<Workspace> {
  const setup = await ready();
  setup.api.on("GET", routes.TRACKED_POSITIONS, () => [heldPosition()]);
  setup.desk.openDraft(heldPosition());
  await flush();
  return setup;
}

const orders = ({ desk }: Workspace) => desk.legs.map((leg) => leg.order);

describe("drafts", () => {
  it("are kept apart for each position and for an order without one", async () => {
    const setup = await ready();
    const { desk } = setup;
    desk.setQuantity("3");
    desk.setLimit("955");
    desk.openDraft(heldPosition());
    expect([desk.legs, desk.order.quantityText, desk.order.limitText]).toEqual([[], "1", ""]);
    desk.addLeg(contract(6005, "call"), "sellToOpen");

    desk.openDraft(null);
    expect([orders(setup), desk.order.quantityText, desk.order.limitText]).toEqual([
      [{ symbol: call.symbol, quantity: 1, instruction: "buyToOpen" }], "3", "955",
    ]);
    expect(desk.trade).toMatchObject({ positionId: null, strategyId: "strat_fixture" });
    expect(desk.hasDraft("pos_fixture")).toBe(true);

    desk.openDraft(heldPosition());
    expect(orders(setup)).toEqual([
      { symbol: contract(6005, "call").symbol, quantity: 1, instruction: "sellToOpen" },
    ]);
  });

  it("keep their limit in the unit it was typed in", async () => {
    const setup = await ready();
    const { api, desk } = setup;
    api.on("POST", routes.ANALYZE, () => ({
      ...analysis, limitPricing: { cashMultiplier: 100, effects: ["debit"], directionWithoutQuotes: "debit" },
    }));
    await analyze(setup);
    desk.setLimit("955");
    expect(desk.order.orderLimit).toEqual({ effect: "debit", price: 95_500 });
    desk.openDraft(heldPosition());
    desk.addLeg(contract(6005, "call"), "buyToOpen");
    await analyze(setup);
    desk.setLimitUnit("points");
    desk.openDraft(null);
    await analyze(setup);
    expect([desk.order.limitUnit, desk.order.limitText]).toEqual(["cash", "955"]);
    expect(desk.order.orderLimit).toEqual({ effect: "debit", price: 95_500 });
  });

  it("keep legs added after an order was sent", async () => {
    const setup = await holding();
    const { api, desk } = setup;
    const sent = order({ orderId: "order-2", status: "filled", positionId: "pos_fixture" });
    api.on("POST", routes.ORDER_SUBMIT, () => ({ order: sent, positionId: "pos_fixture" }));
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    await analyze(setup);
    await desk.review();
    await desk.submit();
    desk.addLeg(contract(5995, "call"), "buyToOpen");
    desk.openDraft(null);
    desk.openDraft(heldPosition());
    expect(orders(setup).map((leg) => leg.symbol)).toEqual([contract(5995, "call").symbol]);
  });

  it("take their questions with them, and leave a date that has passed", async () => {
    const { desk } = await ready();
    const { activeExpiry } = desk;
    desk.activeExpiry = { ...expiration.key, date: "2026-06-30" };
    desk.ask({ kind: "legQuantity", leg: desk.legs[0]!.id });
    desk.openDraft(heldPosition());
    expect(desk.confirmation).toBeNull();
    desk.openDraft(null);
    expect(desk.activeExpiry).toEqual(activeExpiry);
  });

  it("stay in view while an order's outcome is unknown", async () => {
    const { api, desk } = await ready();
    api.on("POST", routes.ORDER_SUBMIT, () => {
      throw new Error("lost");
    });
    await desk.review();
    await desk.submit();
    expect(desk.openDraft(heldPosition())).toBe(false);
    expect(desk.trade.positionId).toBeNull();
    expect(desk.ticket.kind).toBe("unknown");
  });

  it("without a position start afresh once theirs was sent", async () => {
    const { desk } = await ready();
    await desk.review();
    await desk.submit();
    desk.openDraft(heldPosition());
    desk.openDraft(null);
    expect(desk.legs).toEqual([]);
    expect(desk.ticket.kind).toBe("editing");
  });
});

describe("an order for a position", () => {
  it("closes what is held when it trades the other side, and opens otherwise", async () => {
    const setup = await holding();
    const { desk } = setup;
    desk.addLeg(call, "sellToOpen");
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    expect(orders(setup).map((leg) => leg.instruction)).toEqual(["sellToClose", "sellToOpen"]);
    // Bought instead, it adds to what is held; moved away, it closes nothing.
    desk.flipSide(0);
    expect(orders(setup)[0]?.instruction).toBe("buyToOpen");
    desk.flipSide(0);
    desk.moveStrike(0, contract(5995, "call"));
    expect(orders(setup)[0]).toMatchObject({
      symbol: contract(5995, "call").symbol, instruction: "sellToOpen",
    });
  });

  it("is charted with the contracts already held", async () => {
    const setup = await holding();
    const { api, desk } = setup;
    const combined: AnalyzePositionResponse = {
      view: "combined", views: ["current", "combined", "order"], contracts: [],
      analysis: { ...analysis, netDebitCents: 40_000 }, closedProfitLossCents: null, warnings: [],
    };
    api.on("POST", routes.ANALYZE_POSITION, () => combined);
    await analyze(setup);
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    desk.setQuantity("2");
    await analyze(setup);
    expect(api.sent("POST", routes.ANALYZE_POSITION).at(-1)).toMatchObject({
      positionId: "pos_fixture",
      view: null,
      drafts: [{
        legs: [{ symbol: contract(6005, "call").symbol, quantity: 1, instruction: "sellToOpen" }],
        quantity: 2,
        limit: null,
      }],
    });
    expect(desk.shown).toMatchObject({ analysis: { netDebitCents: 40_000 }, pending: false });
    // The ticket still prices the new order alone.
    expect(desk.cost).toBe(105_000);

    desk.setPositionView("order");
    await analyze(setup);
    expect(api.sent("POST", routes.ANALYZE_POSITION).at(-1)).toMatchObject({ view: "order" });
    // That choice was for an order that is gone.
    desk.clearLegs();
    await analyze(setup);
    expect(api.sent("POST", routes.ANALYZE_POSITION).at(-1)).toMatchObject({ view: null, drafts: [] });
  });

  it("rolls with the host's legs, once however often it is asked", async () => {
    const setup = await holding();
    const { api, desk } = setup;
    const next = { ...expiration, key: { ...expiration.key, date: "2026-07-15" }, daysToExpiration: 14 };
    const later = { ...call, symbol: "SPXW  later6000", expiration: next };
    const close = { symbol: call.symbol, quantity: 1, instruction: "sellToClose" };
    const open = { symbol: later.symbol, quantity: 1, instruction: "buyToOpen" };
    api.on("POST", routes.ROLL_POSITION, () => ({
      expiration: next, legs: [{ contract: call, order: close }, { contract: later, order: open }],
    }));
    desk.expirations = [expiration, next];
    const { closingLegs } = heldPosition().orders[0]!;
    // The active expiration is the held one, so the host picks the next.
    expect(desk.rollDate(closingLegs)).toBeNull();
    await Promise.all([desk.roll("order-open", null), desk.roll("order-open", null)]);
    expect(api.sent("POST", routes.ROLL_POSITION)).toEqual([
      { positionId: "pos_fixture", orderId: "order-open", date: null },
    ]);
    expect(orders(setup)).toEqual([close, open]);
    expect(desk.activeExpiry).toEqual(next.key);
    expect(desk.rollDate(closingLegs)).toBe("2026-07-15");
    await desk.roll("order-open", "2026-07-15");
    expect(orders(setup)).toEqual([close, open]);
  });

  it("rolls to another date in place of the first, and says when a leg only closes", async () => {
    const setup = await holding();
    const { api, desk } = setup;
    const close = { symbol: call.symbol, quantity: 1, instruction: "sellToClose" };
    const to = (date: string) => {
      const next = { ...expiration, key: { ...expiration.key, date }, daysToExpiration: 14 };
      const later = { ...call, symbol: `SPXW  ${date}`, expiration: next };
      api.on("POST", routes.ROLL_POSITION, () => ({
        expiration: next,
        legs: [
          { contract: call, order: close },
          { contract: later, order: { symbol: later.symbol, quantity: 1, instruction: "buyToOpen" } },
        ],
      }));
      return later;
    };
    const first = to("2026-07-15");
    await desk.roll("order-open", first.expiration.key.date);
    const second = to("2026-07-22");
    await desk.roll("order-open", second.expiration.key.date);
    expect(orders(setup)).toEqual([
      close, { symbol: second.symbol, quantity: 1, instruction: "buyToOpen" },
    ]);

    // The position is already short two of the contract the roll would buy three of.
    desk.clearLegs();
    desk.openDraft(heldPosition({
      contracts: [
        ...heldPosition().contracts!,
        {
          symbol: second.symbol, quantity: -2, contract: second, expired: false,
          closingLeg: { symbol: second.symbol, quantity: 2, instruction: "buyToClose" },
        },
      ],
    }));
    api.on("POST", routes.ROLL_POSITION, () => ({
      expiration: second.expiration,
      legs: [
        { contract: call, order: close },
        { contract: second, order: { symbol: second.symbol, quantity: 3, instruction: "buyToOpen" } },
      ],
    }));
    await desk.roll("order-open", null);
    expect(orders(setup)[1]).toEqual({ symbol: second.symbol, quantity: 2, instruction: "buyToClose" });
    expect(desk.notice?.text).toContain("holds the other side");
  });

  it("does not take the legs of a roll into another draft", async () => {
    const { api, desk } = await holding();
    api.on("POST", routes.ROLL_POSITION, () => ({
      expiration, legs: [{ contract: call, order: { symbol: call.symbol, quantity: 1, instruction: "sellToClose" } }],
    }));
    const rolling = desk.roll("order-open", null);
    desk.openDraft(null);
    const before = desk.legs;
    await rolling;
    expect(desk.legs).toBe(before);
  });

  it("closes what each order still holds, never more than the position", async () => {
    const setup = await holding();
    const { desk } = setup;
    const lower = contract(5995, "call");
    const held = (each: typeof call, quantity: number) => ({
      symbol: each.symbol, quantity, contract: each, expired: false,
      closingLeg: { symbol: each.symbol, quantity, instruction: "sellToClose" as const },
    });
    // The first order holds one of each and the second one more 6000 call.
    desk.openDraft(heldPosition({ contracts: [held(call, 2), held(lower, 1)] }));
    const one = (each: typeof call) => ({ symbol: each.symbol, quantity: 1, instruction: "sellToClose" as const });
    const quantities = () => orders(setup).map((leg) => [leg.symbol, leg.quantity]);
    desk.addClosing("first", [one(call)]);
    desk.addClosing("first", [one(call), one(lower)]);
    desk.addClosing("first", [one(call), one(lower)]);
    expect(quantities()).toEqual([[call.symbol, 1], [lower.symbol, 1]]);
    desk.addClosing("second", [one(call)]);
    expect(quantities()).toEqual([[call.symbol, 2], [lower.symbol, 1]]);

    // An order quantity already counts for its legs.
    desk.clearLegs();
    desk.addLeg(lower, "sellToOpen");
    desk.setQuantity("2");
    desk.addClosing("second", [one(call)]);
    expect([quantities(), desk.order.quantityText]).toEqual([[[lower.symbol, 2], [call.symbol, 1]], "1"]);
    // An edited leg is the user's: asking again fills it up to what is held.
    desk.setLegQuantity(1, 5);
    desk.addClosing("second", [one(call)]);
    expect(quantities()[1]).toEqual([call.symbol, 5]);
  });

  it("joins the position's orders once sent, and stays a draft when refused", async () => {
    for (const status of ["filled", "rejected"] as const) {
      const setup = await holding();
      const { api, desk } = setup;
      desk.addLeg(contract(6005, "call"), "sellToOpen");
      await analyze(setup);
      const sent = order({ orderId: "order-2", status, positionId: "pos_fixture" });
      api.on("POST", routes.ORDER_SUBMIT, () => ({ order: sent, positionId: "pos_fixture" }));
      await desk.review();
      expect(api.sent("POST", routes.ORDER_PREVIEW)[0]).toMatchObject({
        trade: { mode: "paper", role: null, positionId: "pos_fixture" },
      });
      await desk.submit();
      expect(desk.legs).toHaveLength(status === "filled" ? 0 : 1);
      expect(desk.ticket.kind).toBe("result");
      expect(desk.trade.positionId).toBe("pos_fixture");
    }
  });
});

describe("with the market closed", () => {
  async function closed(): Promise<Workspace> {
    const setup = await ready();
    setup.state.feed = "stale";
    setup.api.on("POST", routes.ANALYZE, () => ({ ...analysis, market: { ...analysis.market!, stale: true } }));
    await setup.desk.poll();
    await flush();
    await analyze(setup);
    return setup;
  }

  it("reviews and sends a limit that was set, but not one that follows old quotes", async () => {
    const setup = await closed();
    const { api, desk } = setup;
    expect(desk.reviewReason).toContain("Set a limit");
    expect(desk.order.limitText).toBe("");
    await desk.review();
    expect(desk.ticket.kind).toBe("editing");
    desk.applyPreset(desk.order.packageMarket!.mid);
    await analyze(setup);
    expect(desk.reviewReason).toBeNull();
    await desk.review();
    desk.tick();
    await desk.submit();
    expect(api.sent("POST", routes.ORDER_SUBMIT)).toHaveLength(1);
  });

  it("requires bid and ask prices to review a market order on old quotes", async () => {
    const setup = await closed();
    const { api, desk } = setup;
    api.on("POST", routes.ANALYZE, () => ({ ...analysis, market: null }));
    desk.setOrderExecution("market");
    await analyze(setup);
    expect(desk.reviewReason).toContain("bid and ask prices on every leg");
    await desk.review();
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toEqual([]);
  });
});

it("keeps a position's own symbol, mode and strategy", async () => {
  const { desk } = await holding();
  desk.setTrade({ mode: "live", strategyId: "other" });
  desk.setSymbolInput("AAPL");
  desk.loadSymbol();
  expect(desk.trade).toMatchObject({ mode: "paper", strategyId: "strat_fixture" });
  expect([desk.symbol, desk.confirmation]).toEqual(["SPX", null]);
  // A position in another mode does not take this draft.
  desk.openDraft(null);
  expect(desk.moveDraftTo(position({ positionId: "live", mode: "live" }))).toBe(false);
});
