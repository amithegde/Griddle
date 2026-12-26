import { describe, expect, it } from "vitest";

import { HostError } from "./api";
import {
  routes,
  type AnalyzeRequest,
  type BatchOrder,
  type BatchPreviewRequest,
  type OrderSummary,
  type PositionContract,
} from "./api.gen";
import { closingPicks } from "./orders";
import {
  analysis,
  analyze,
  contract,
  flush,
  heldPosition,
  order,
  position,
  ready,
  type Workspace,
} from "./testing";

const call = contract(6000, "call");
const put = contract(6000, "put");

/** The strikes and rights of each order, such as `6000 call`. */
const shape = ({ desk }: Workspace) =>
  desk.orders.map((each) =>
    each.legs.map((leg) => `${leg.contract.strike / 10_000} ${leg.contract.right}`));

/** A long call in one order and a long put in a second, both priced. */
async function two(): Promise<Workspace> {
  const setup = await ready();
  setup.desk.addOrder();
  setup.desk.addLeg(put, "buyToOpen");
  await analyze(setup);
  return setup;
}

const sent = (orderId: string, over: Partial<OrderSummary> = {}): BatchOrder => ({
  kind: "sent",
  order: order({ orderId, status: "filled", positionId: "pos_new", ...over }),
});

/** Reviews the draft and submits it, with this for an answer. */
async function submit({ api, desk }: Workspace, orders: BatchOrder[], positionId = "pos_new") {
  api.on("POST", routes.BATCH_SUBMIT, () => ({ positionId, orders }));
  await desk.review();
  expect(desk.ticket.kind).toBe("batchReview");
  await desk.submit();
}

describe("the orders of a draft", () => {
  it("get a fifth leg as the next order, which later legs join too", async () => {
    const setup = await ready();
    const { desk } = setup;
    for (const strike of [5995, 6000, 6005]) desk.addLeg(contract(strike, "put"), "buyToOpen");
    desk.setQuantity("3");
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    expect(shape(setup)).toEqual([["6000 call", "5995 put", "6000 put", "6005 put"], ["6005 call"]]);
    expect([desk.orderNumber(desk.order), desk.order.quantityText]).toEqual([2, "1"]);
    // From the full first order, a leg goes to the second.
    desk.selectOrder(desk.orders[0]!);
    desk.addLeg(contract(5995, "call"), "sellToOpen");
    expect(shape(setup)[1]).toEqual(["6005 call", "5995 call"]);
    expect(desk.notice).toBeNull();
  });

  it("keep their own terms, and an empty one does not stay", async () => {
    const setup = await two();
    const { desk } = setup;
    const [first, second] = desk.orders;
    desk.setQuantity("4");
    desk.setTimeInForce("gtc");
    desk.selectOrder(first!);
    expect([desk.order.quantityText, desk.order.timeInForce]).toEqual(["1", "day"]);
    expect([second!.quantityText, second!.timeInForce]).toEqual(["4", "gtc"]);
    desk.addOrder();
    desk.addOrder();
    expect(desk.orders).toHaveLength(3);
    desk.selectOrder(second!);
    expect(desk.orders).toEqual([first, second]);
    // Without its last leg an order is gone.
    desk.removeLeg(0);
    expect([desk.orders, desk.order]).toEqual([[first], first]);
  });

  it("share a contract only when both open the same side", async () => {
    const setup = await two();
    const { desk } = setup;
    desk.addLeg(call, "sellToOpen");
    expect(shape(setup)).toEqual([["6000 call"], ["6000 put"]]);
    expect(desk.notice?.text).toMatch("Order 1 already trades");
    desk.addLeg(call, "buyToOpen");
    expect(shape(setup)).toEqual([["6000 call"], ["6000 put", "6000 call"]]);
    // Neither can turn it around while the other has it.
    desk.flipSide(1);
    expect(desk.legs[1]?.order.instruction).toBe("buyToOpen");
    // An excluded leg is in the way of nothing until it is included again.
    desk.toggleExcluded(1);
    desk.flipSide(1);
    expect(desk.legs[1]?.order.instruction).toBe("sellToOpen");
    desk.toggleExcluded(1);
    expect(desk.legs[1]?.excluded).toBe(true);
  });

  it("move a leg with its contracts to another order or a new one", async () => {
    const setup = await two();
    const { desk } = setup;
    const [first, second] = desk.orders;
    desk.addLeg(contract(6005, "put"), "sellToOpen");
    desk.setQuantity("4");
    desk.selectOrder(first!);
    desk.setQuantity("2");
    desk.selectOrder(second!);
    // Four contracts are two for each of the first order's two units.
    desk.moveLeg(1, first!);
    expect(shape(setup)).toEqual([["6000 call", "6005 put"], ["6000 put"]]);
    expect([desk.order, desk.legs[1]?.order.quantity]).toEqual([first, 2]);
    desk.moveLeg(1, null);
    expect(shape(setup)).toEqual([["6000 call"], ["6000 put"], ["6005 put"]]);
    expect([desk.order.quantityText, desk.legs[0]?.order.quantity]).toEqual(["2", 2]);
    // Three contracts cannot be split over two units, so nothing moves.
    desk.setQuantity("3");
    desk.setLegQuantity(0, 1);
    desk.moveLeg(0, first!);
    expect(shape(setup)).toEqual([["6000 call"], ["6000 put"], ["6005 put"]]);
    expect(desk.notice?.text).toMatch("cannot be split");
    // The last leg takes its order along.
    desk.setQuantity("2");
    desk.moveLeg(0, first!);
    expect(shape(setup)).toEqual([["6000 call", "6005 put"], ["6000 put"]]);
  });

  it("come back with the draft", async () => {
    const setup = await two();
    const { desk } = setup;
    const orders = desk.orders;
    desk.openDraft(position());
    expect(desk.allLegs).toEqual([]);
    desk.openDraft(null);
    expect([desk.orders, desk.order]).toEqual([orders, orders[1]]);
  });
});

describe("several orders", () => {
  it("are charted together while each keeps its own price", async () => {
    const setup = await two();
    const { api, desk } = setup;
    api.on<AnalyzeRequest>("POST", routes.ANALYZE, ({ legs }) => {
      const buysPut = legs[0]!.symbol === put.symbol;
      const mid = { effect: "debit" as const, price: buysPut ? 20_000 : 30_000 };
      return {
        ...analysis, netDebitCents: buysPut ? 20_000 : 30_000,
        market: { ...analysis.market!, mid },
      };
    });
    desk.setQuantity("2");
    await analyze(setup);
    expect(api.sent("POST", routes.ANALYZE_BATCH).at(-1)).toMatchObject({
      symbol: "SPX",
      drafts: [
        { legs: [{ symbol: call.symbol }], quantity: 1, limit: null },
        { legs: [{ symbol: put.symbol }], quantity: 2, limit: null },
      ],
    });
    expect(desk.shown?.analysis.netDebitCents).toBe(210_000);
    expect(desk.orders.map((each) => each.orderLimit?.price)).toEqual([30_000, 20_000]);
    expect(desk.cost).toBe(50_000);
  });

  it("join the position's payoff", async () => {
    const setup = await two();
    const { api, desk } = setup;
    desk.moveDraftTo(heldPosition());
    const asked = api.sent("POST", routes.ANALYZE_BATCH).length;
    await analyze(setup);
    expect(api.sent("POST", routes.ANALYZE_POSITION).at(-1)).toMatchObject({
      drafts: [{ legs: [{ symbol: call.symbol }] }, { legs: [{ symbol: put.symbol }] }],
    });
    expect(api.sent("POST", routes.ANALYZE_BATCH)).toHaveLength(asked);
  });

  it("are reviewed as one, and not while one of them is not ready", async () => {
    const setup = await two();
    const { api, desk } = setup;
    desk.setQuantity("0");
    desk.selectOrder(desk.orders[0]!);
    expect(desk.reviewReason).toBe("Order 2: Enter a positive quantity.");
    desk.selectOrder(desk.orders[1]!);
    desk.setQuantity("2");
    await analyze(setup);
    await desk.review();
    const request = api.sent("POST", routes.BATCH_PREVIEW)[0] as BatchPreviewRequest;
    expect(request).toMatchObject({ mode: "paper", strategyId: "strat_fixture", positionId: null });
    expect(request.tickets.map(({ legs, quantity }) => [legs[0]!.symbol, quantity])).toEqual([
      [call.symbol, 1], [put.symbol, 2],
    ]);
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toEqual([]);
    // A change to any of them ends the review.
    desk.selectOrder(desk.orders[0]!);
    expect(desk.ticket.kind).toBe("batchReview");
    desk.setQuantity("5");
    expect(desk.ticket.kind).toBe("editing");
  });

  it("send only those with a leg, as a single order when one is left", async () => {
    const setup = await two();
    const { api, desk } = setup;
    desk.toggleExcluded(0);
    await analyze(setup);
    await desk.review();
    expect(desk.ticket.kind).toBe("review");
    expect(api.sent("POST", routes.ORDER_PREVIEW)).toMatchObject([
      { ticket: { legs: [{ symbol: call.symbol }] } },
    ]);
  });

  it("expire like any review", async () => {
    const setup = await two();
    const { api, desk, time } = setup;
    await desk.review();
    time.wall += 30_000;
    time.monotonic += 30_000;
    await desk.submit();
    expect(desk.ticket.kind).toBe("editing");
    expect(api.sent("POST", routes.BATCH_SUBMIT)).toEqual([]);
  });
});

describe("after they are sent", () => {
  it("nothing is left to send again, and the position they made can be opened", async () => {
    const setup = await two();
    const { desk, storage } = setup;
    await submit(setup, [sent("a"), sent("b")]);
    expect(desk.ticket).toMatchObject({ kind: "batchResult", positionId: "pos_new" });
    expect([desk.allLegs, desk.hasDraft("pos_new"), desk.draftHeld]).toEqual([[], false, false]);
    expect(storage.dump()).not.toContain("griddle.sending.");
    desk.editAfterResult();
    expect(desk.ticket.kind).toBe("editing");
  });

  it("the ones not accepted wait in the new position, with their terms", async () => {
    const setup = await two();
    const { desk } = setup;
    desk.addOrder();
    desk.addLeg(contract(6005, "put"), "buyToOpen");
    desk.setQuantity("7");
    await analyze(setup);
    await submit(setup, [
      sent("a"),
      sent("b", { status: "rejected", submissionState: "rejected" }),
      { kind: "unsent", reason: "Not sent because an earlier order was not accepted" },
    ]);
    expect(desk.allLegs).toEqual([]);
    expect(desk.openDraft(position({ positionId: "pos_new" }))).toBe(true);
    expect(shape(setup)).toEqual([["6000 put"], ["6005 put"]]);
    expect(desk.orders[1]?.quantityText).toBe("7");
    expect(desk.ticket.kind).toBe("editing");
  });

  it("the ones not accepted stay in the position they were for", async () => {
    const setup = await two();
    const { desk } = setup;
    desk.moveDraftTo(position());
    await analyze(setup);
    await submit(setup, [sent("a"), { kind: "unsent", reason: "Not sent" }], "pos_fixture");
    expect(shape(setup)).toEqual([["6000 put"]]);
    desk.editAfterResult();
    expect([desk.ticket.kind, desk.trade.positionId]).toEqual(["editing", "pos_fixture"]);
  });

  it("the draft is held until none is in doubt", async () => {
    const setup = await two();
    const { api, desk, storage } = setup;
    const doubt = { status: null, submissionState: "unknown" as const };
    await submit(setup, [sent("a"), sent("b", doubt)]);
    expect([desk.draftHeld, desk.openDraft(position())]).toEqual([true, false]);
    desk.editAfterResult();
    expect(desk.ticket.kind).toBe("batchResult");
    expect(desk.allLegs).toHaveLength(2);
    expect(storage.dump()).toContain("griddle.sending.");

    api.on("GET", routes.ORDER_HISTORY, () => ({
      orders: [order({ orderId: "b", status: "working", submissionState: "accepted" })],
    }));
    await desk.poll();
    await flush();
    expect([desk.draftHeld, desk.allLegs]).toEqual([false, []]);
    expect(storage.dump()).not.toContain("griddle.sending.");
  });

  it.each(["working", "rejected"] as const)("legs begun since stay when an outcome turns out %s", async (status) => {
    const setup = await two();
    const { api, desk } = setup;
    await submit(setup, [sent("a"), sent("b", { status: null, submissionState: "unknown" })]);
    desk.clearLegs();
    desk.addLeg(contract(6005, "put"), "buyToOpen");
    api.on("GET", routes.ORDER_HISTORY, () => ({
      orders: [order({ orderId: "b", status, submissionState: "accepted" })],
    }));
    await desk.poll();
    await flush();
    expect(desk.draftHeld).toBe(false);
    expect(shape(setup)).toEqual([["6005 put"]]);
    expect(desk.hasDraft("pos_new")).toBe(false);
  });

  it("an answer that never came leaves the outcome unknown", async () => {
    const setup = await two();
    const { api, desk } = setup;
    await desk.review();
    api.on("POST", routes.BATCH_SUBMIT, () => { throw new HostError("Lost.", 0, null); });
    await desk.submit();
    expect(desk.ticket.kind).toBe("unknown");
    expect(desk.allLegs).toHaveLength(2);
  });

  it.each([
    ["the position they were for", "pos_fixture"],
    ["the position they made", "pos_new"],
  ])("one that Schwab refuses later comes back to %s", async (_, positionId) => {
    const setup = await two();
    const { api, desk } = setup;
    if (positionId === "pos_fixture") desk.moveDraftTo(position());
    await analyze(setup);
    const working = { status: "working" as const, submissionState: "accepted" as const };
    await submit(setup, [sent("a", working), sent("b", working)], positionId);
    expect(desk.allLegs).toEqual([]);
    api.on("GET", routes.ORDER_HISTORY, () => ({
      orders: [order({ ...working, orderId: "b", status: "rejected" })],
    }));
    // Without a position the builder can turn to another symbol meanwhile.
    if (positionId === "pos_new") {
      desk.symbolInput = "AAPL";
      desk.loadSymbol();
      expect(desk.symbol).toBe("AAPL");
    }
    // The second read says nothing new.
    for (let read = 0; read < 2; read += 1) {
      setup.time.monotonic += 60_000;
      await desk.poll();
      await flush();
    }
    if (positionId === "pos_new") desk.openDraft(position({ positionId }));
    else desk.editAfterResult();
    expect(shape(setup)).toEqual([["6000 put"]]);
    expect([desk.ticket.kind, desk.symbol]).toEqual(["editing", "SPX"]);
  });

  it("ask before a result with open orders goes", async () => {
    const setup = await two();
    const { api, desk } = setup;
    const open = { status: "working" as const, submissionState: "accepted" as const, cancelable: true };
    await submit(setup, [sent("a", open), sent("b", open)]);
    desk.editAfterResult();
    expect(desk.confirmation).toEqual({ kind: "leaveOrder", orderIds: ["a", "b"] });
    api.on("GET", routes.ORDER_HISTORY, () => ({ orders: [order({ orderId: "a", status: "filled" })] }));
    await desk.poll();
    await flush();
    expect(desk.confirmation).toEqual({ kind: "leaveOrder", orderIds: ["b"] });
    desk.confirm();
    expect(desk.ticket.kind).toBe("editing");
  });

  it.each([true, false])("a single one leaves the excluded orders alone, in a position: %s", async (held) => {
    const setup = await two();
    const { api, desk } = setup;
    if (held) desk.moveDraftTo(position());
    desk.toggleExcluded(0);
    await analyze(setup);
    api.on("POST", routes.ORDER_SUBMIT, () => ({
      order: order({ orderId: "a", status: "filled", positionId: "pos_fixture" }), positionId: "pos_fixture",
    }));
    await desk.review();
    await desk.submit();
    expect(desk.ticket.kind).toBe("result");
    if (held) desk.editAfterResult();
    else {
      desk.openDraft(position({ positionId: "pos_other" }));
      desk.openDraft(null);
    }
    expect(shape(setup)).toEqual([["6000 put"]]);
    expect(desk.allLegs[0]?.excluded).toBe(true);
  });
});

it("a quantity goes to the leg it was asked for, whichever order is current", async () => {
  const setup = await two();
  const { desk } = setup;
  desk.selectOrder(desk.orders[0]!);
  const [first, second] = desk.allLegs;
  desk.ask({ kind: "legQuantity", leg: first!.id });
  desk.selectOrder(desk.orders[1]!);
  desk.confirm("7");
  expect(desk.allLegs.map((leg) => leg.order.quantity)).toEqual([7, 1]);
  desk.ask({ kind: "legQuantity", leg: second!.id });
  desk.removeOrder(desk.orders[1]!);
  desk.confirm("9");
  expect(desk.allLegs.map((leg) => leg.order.quantity)).toEqual([7]);
  expect(desk.notice?.text).toBe("That leg is no longer in the draft.");
});

it.each([[0, 1], [1, 0]])("an excluded leg and an included one do not join, from order %i", async (from, to) => {
  const { desk } = await ready();
  desk.addOrder();
  desk.addLeg(call, "buyToOpen");
  desk.toggleExcluded(0);
  desk.selectOrder(desk.orders[from]!);
  desk.moveLeg(0, desk.orders[to]!);
  expect(desk.notice?.text).toContain("one of the two is excluded");
  expect(desk.orders.map((each) => each.includedLegs.map((leg) => leg.order.quantity))).toEqual([[1], []]);
});

it("the position's payoff is not current while an order has no quantity", async () => {
  const setup = await two();
  const { api, desk } = setup;
  desk.moveDraftTo(heldPosition());
  await analyze(setup);
  expect(desk.shown?.pending).toBe(false);
  desk.setQuantity("");
  await analyze(setup);
  expect(api.sent("POST", routes.ANALYZE_POSITION).at(-1)).toMatchObject({ drafts: [{}] });
  expect(desk.shown?.pending).toBe(true);
});

it("a position is closed with the orders that the host gives", () => {
  const contracts = [call, put].map((each): PositionContract => ({
    symbol: each.symbol, quantity: 2, contract: each, expired: false, closingLeg: null,
  }));
  const close = ({ symbol }: typeof call) => ({ symbol, quantity: 2, instruction: "sellToClose" as const });
  expect(closingPicks(heldPosition({ contracts, closingOrders: [[close(put)], [close(call)]] }))).toEqual([
    [{ contract: put, quantity: 2, instruction: "sellToClose" }],
    [{ contract: call, quantity: 2, instruction: "sellToClose" }],
  ]);
});
