import { describe, expect, it } from "vitest";

import { routes, type AnalyzeRequest, type ExpirationKey } from "./api.gen";
import type { StrikeRow } from "./desk";
import {
  CATEGORIES,
  defaultBack,
  defaultWidth,
  findStrategies,
  needsBack,
  OUTLOOKS,
  parseDeltaTarget,
  pickContracts,
  pickDeltaStrike,
  type Outlook,
  type Pick,
} from "./strategies";
import { analyze, contract, flush, quote, ready } from "./testing";

const LATER: ExpirationKey = { date: "2026-07-15", root: "SPXW", settlement: "pm" };

const rows = (strikes: number[], later = false): StrikeRow[] =>
  strikes.map((strike) => {
    const entry = (right: "call" | "put") => {
      const near = contract(strike, right);
      const far = {
        ...near,
        symbol: `LATER ${right}${strike}`,
        expiration: { ...near.expiration, key: LATER },
      };
      return { contract: later ? far : near, quote: null };
    };
    return { strike: strike * 10_000, call: entry("call"), put: entry("put") };
  });

const range = (from: number, to: number, step: number) =>
  Array.from({ length: (to - from) / step + 1 }, (_, index) => from + index * step);

const all = CATEGORIES.flatMap((category) => category.strategies);
const named = (name: string) => all.find((each) => each.name === name)!;
const near = rows(range(5800, 6200, 5));
const pick = (name: string, front = near, back = rows(range(5800, 6200, 10), true), width = 25) =>
  pickContracts(named(name), front, back, 6_001_2300, width * 10_000);
const brief = (picks: Pick[] | null) =>
  picks?.map(
    ({ contract: { symbol, strike, right }, instruction, quantity }) =>
      `${instruction === "buyToOpen" ? "+" : "-"}${quantity} ${strike / 10_000}${right[0]}${symbol.startsWith("LATER") ? " later" : ""}`,
  );

describe("the catalog", () => {
  it("names each strategy once and never repeats a structure", () => {
    expect(new Set(all.map((each) => each.name)).size).toBe(all.length);
    const shapes = all.map(({ parts }) =>
      JSON.stringify(parts.map((part) => JSON.stringify(part)).sort()),
    );
    expect(new Set(shapes).size).toBe(all.length);
  });

  it("fills every strategy within four legs, near date first to expire", () => {
    for (const strategy of all) {
      const picks = pick(strategy.name);
      expect(picks, strategy.name).toHaveLength(strategy.parts.length);
      expect(picks!.length).toBeLessThanOrEqual(4);
      expect(picks!.some((each) => each.contract.symbol.startsWith("LATER"))).toBe(
        needsBack(strategy),
      );
    }
  });

  it("finds by name, category and outlook together", () => {
    const names = (query: string) =>
      findStrategies(query).flatMap((category) => category.strategies.map((each) => each.name));
    expect(names("iron neutral")).toContain("Iron Butterfly");
    expect(names("volatile iron CONDOR")).toContain("Reverse Iron Condor");
    expect(names("volatile iron CONDOR")).not.toContain("Iron Condor");
    expect(names("nothing like it")).toEqual([]);
  });

  it("narrows to one outlook, with or without a search", () => {
    const found = (query: string, only: Outlook) =>
      findStrategies(query, only).flatMap((category) => category.strategies);
    for (const outlook of OUTLOOKS) {
      expect(found("", outlook)).toEqual(all.filter((each) => each.outlook === outlook));
      expect(found("", outlook).length).toBeGreaterThan(0);
    }
    expect(found("vertical", "Bearish").map((each) => each.name)).toEqual([
      "Bear Call Spread",
      "Bear Put Spread",
    ]);
    expect(found("bullish", "Bearish")).toEqual([]);
  });
});

describe("the strikes", () => {
  it("places the legs around the strike nearest the center", () => {
    expect(brief(pick("Iron Condor"))).toEqual(["+1 5925p", "-1 5950p", "-1 6050c", "+1 6075c"]);
    expect(brief(pick("Long Call Butterfly"))).toEqual(["+1 5975c", "-2 6000c", "+1 6025c"]);
    expect(brief(pick("Call Ratio Backspread"))).toEqual(["-1 6000c", "+2 6025c"]);
  });

  it("gives a calendar one strike that both dates list", () => {
    const back = rows([5950, 6010, 6050], true);
    expect(brief(pick("Calendar Call Spread", near, back))).toEqual(["-1 6010c", "+1 6010c later"]);
  });

  it("keeps wings even when the width falls between strikes", () => {
    expect(brief(pick("Long Put Butterfly", near, [], 7.5))).toEqual([
      "+1 5995p",
      "-2 6000p",
      "+1 6005p",
    ]);
  });

  it("refuses strikes that would coincide", () => {
    expect(pick("Iron Condor", near, [], 1)).toBeNull();
    expect(pick("Long Straddle", [])).toBeNull();
    expect(pick("Bull Call Spread", rows([6000]))).toBeNull();
  });

  it("widens with the price in whole strike steps", () => {
    expect(defaultWidth(near, 60_000_000)).toBe(200_000);
    expect(defaultWidth(rows(range(10, 30, 1)), 200_000)).toBe(10_000);
    expect(defaultWidth([], 200_000)).toBeNull();
  });
});

describe("delta targeting", () => {
  it("converts delta points to a magnitude and refuses invalid input", () => {
    expect(["0", " 30 ", "32.5", "100"].map(parseDeltaTarget)).toEqual([0, 0.3, 0.325, 1]);
    expect(["", ".", "-30", "100.1", "3e1", "Infinity"].map(parseDeltaTarget)).toEqual(
      Array(6).fill(null),
    );
  });

  it("matches a put by magnitude and places the other leg relative to the selected leg", () => {
    const strategy = named("Bull Put Spread");
    const [wing, short] = strategy.parts;
    const front = rows([5980, 5990, 6000, 6010]);
    for (const [index, delta] of [-0.19, -0.31, -0.48, -0.7].entries()) {
      const put = front[index]!.put!;
      put.quote = quote(put.contract.symbol, { delta, feed: "unknown" });
    }
    const shortStrike = pickDeltaStrike(strategy, front, [], short!, 0.3);
    expect(shortStrike).toBe(59_900_000);
    expect(brief(pickContracts(strategy, front, [], shortStrike!, 100_000))).toEqual([
      "+1 5980p",
      "-1 5990p",
    ]);
    const wingStrike = pickDeltaStrike(strategy, front, [], wing!, 0.3);
    expect(brief(pickContracts(strategy, front, [], wingStrike!, 100_000, wing!.offset))).toEqual([
      "+1 5990p",
      "-1 6000p",
    ]);
  });

  it("matches only usable deltas at strikes shared by the legs at that offset", () => {
    const strategy = named("Calendar Call Spread");
    const [short] = strategy.parts;
    const front = rows([5980, 5990, 6000, 6010, 6020, 6030]);
    const back = rows([5990, 6000, 6010, 6020, 6030], true);
    const deltas = [0.3, null, 0.3, -0.3, 0.36, 0.42];
    for (const [index, delta] of deltas.entries()) {
      const call = front[index]!.call!;
      call.quote = quote(call.contract.symbol, { delta, feed: index === 2 ? "stale" : "live" });
    }
    const matched = pickDeltaStrike(strategy, front, back, short!, 0.3);
    expect(matched).toBe(60_200_000);
    expect(brief(pickContracts(strategy, front, back, matched!, 1))).toEqual([
      "-1 6020c",
      "+1 6020c later",
    ]);
    expect(pickDeltaStrike(strategy, front, back.slice(0, 3), short!, 0.3)).toBeNull();
  });

  it("prefers the strike nearer spot when both strikes report the same delta", () => {
    const strategy = named("Short Put");
    const front = rows([5980, 5990]);
    for (const row of front) {
      const put = row.put!;
      put.quote = quote(put.contract.symbol, { delta: -0.1 });
    }
    expect(pickDeltaStrike(strategy, front, [], strategy.parts[0]!, 0.1, 60_000_000)).toBe(59_900_000);
  });
});

describe("the later date", () => {
  const key = (date: string, root = "SPXW", settlement: "am" | "pm" = "pm") => ({
    date,
    root,
    settlement,
  });
  it("is two weeks on in the same series, else the closest later one", () => {
    const front = key("2026-12-31");
    const keys = [front, key("2027-01-08"), key("2027-01-14", "SPX", "am"), key("2027-01-15")];
    expect(defaultBack(keys, front)).toEqual(key("2027-01-15"));
    expect(defaultBack(keys.slice(0, 2), front)).toEqual(key("2027-01-08"));
    expect(defaultBack([front, key("2027-01-15", "SPX", "am")], front)?.root).toBe("SPX");
    expect(defaultBack([front], front)).toBeNull();
  });
});

describe("adding to the builder", () => {
  it("replaces the legs and forgets the limit and scenario meant for them", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    desk.setLimit("3.20");
    desk.setQuantity("5");
    desk.setScenario({ iv: 2 });
    await analyze(setup);
    await desk.review();
    expect(desk.ticket.kind).toBe("review");

    expect(desk.addStrategy(pick("Long Call Butterfly")!, true)).toBe(true);
    expect(desk.ticket.kind).toBe("editing");
    expect(desk.legs.map((leg) => leg.order.quantity)).toEqual([1, 2, 1]);
    expect([desk.order.limitText, desk.order.quantityText, desk.order.manualEffect, desk.scenario.iv]).toEqual([
      "",
      "1",
      null,
      null,
    ]);
    await analyze(setup);
    const sent = api.sent("POST", routes.ANALYZE).at(-1) as AnalyzeRequest;
    expect(sent).toMatchObject({ quantity: 1, limit: null, ivMultiplier: null });
  });

  it("adds beside the legs, joining an equal one, up to four", async () => {
    const { desk } = await ready();
    // The desk already holds a long 6000 call.
    expect(desk.addStrategy(pick("Bull Call Spread")!, false)).toBe(true);
    expect(desk.legs.map((leg) => leg.order.quantity)).toEqual([2, 1]);
    expect(desk.addRefusal(pick("Iron Condor")!)).toBe(
      "That would make 6 legs. An order holds up to 4.",
    );
    expect(desk.addStrategy(pick("Iron Condor")!, false)).toBe(false);
    expect(desk.legs).toHaveLength(2);
    // It fits as an order of its own unless that would trade against the first.
    expect(desk.addStrategyOrder(pick("Long Straddle")!)).toBe(true);
    expect(desk.orders.map((order) => order.legs.length)).toEqual([2, 2]);
    expect(desk.addStrategyOrder(pick("Short Straddle")!)).toBe(false);
    expect(desk.orderRefusal(pick("Short Straddle")!)).toMatch("Order 2 already trades");
  });

  it("refuses the other side of a contract already held, which no order can carry", async () => {
    const { desk } = await ready();
    expect(desk.addStrategy(pick("Short Straddle")!, false)).toBe(false);
    desk.addLeg(contract(6000, "call"), "sellToOpen");
    expect(desk.legs).toHaveLength(1);
    expect(desk.notice?.text).toMatch("other side");
    // An excluded leg is not in the order.
    desk.toggleExcluded(0);
    expect(desk.addStrategy(pick("Short Straddle")!, false)).toBe(true);
  });

  it("keeps the date just chosen for a leg that was waiting to move", async () => {
    const { desk, api } = await ready();
    let answer: (chain: unknown) => void = () => {};
    api.on("GET", routes.OPTION_CHAIN, () => new Promise((resolve) => (answer = resolve)));
    desk.selectLeg(0);
    desk.selectExpiry(LATER);
    expect(desk.addStrategy(pick("Long Call")!, false)).toBe(true);
    answer({ contracts: [rows([6000], true)[0]!.call] });
    await flush();
    expect(desk.legs.map((leg) => leg.contract.symbol)).toEqual([contract(6000, "call").symbol]);
  });

  it("changes nothing while an order is being sent", async () => {
    const { desk, api } = await ready();
    await desk.review();
    api.on("POST", routes.ORDER_SUBMIT, () => new Promise(() => {}));
    void desk.submit();
    expect(desk.addStrategy(pick("Iron Condor")!, true)).toBe(false);
    expect(desk.legs).toHaveLength(1);
  });

  it("loads the strikes it is asked for and says why they failed", async () => {
    const { desk, api } = await ready();
    let fail = true;
    api.on<{ date: string }>("GET", routes.OPTION_CHAIN, ({ date }) => {
      if (fail) throw new Error("down");
      return { contracts: date === LATER.date ? rows([6000], true).map((row) => row.call) : [] };
    });
    desk.wantChains([LATER]);
    await flush();
    expect(desk.chainFor(LATER)).toEqual([]);
    expect(desk.chainError(LATER)).toBe("The local host did not respond.");
    fail = false;
    await desk.poll();
    await flush();
    expect(desk.chainFor(LATER)).toHaveLength(1);
    expect(desk.chainError(LATER)).toBeNull();
  });
});
