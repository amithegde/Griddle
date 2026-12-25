import { describe, expect, it } from "vitest";

import { HostError } from "./api";
import {
  routes,
  type AnalyzeRequest,
  type ExpirationKey,
  type OptionContract,
  type OrderPreviewRequest,
} from "./api.gen";
import { analysis, analyze, contract, flush, ready, type Workspace } from "./testing";

const LATER: ExpirationKey = { date: "2026-07-15", root: "SPXW", settlement: "pm" };

const later = (strike: number, right: "call" | "put"): OptionContract => ({
  ...contract(strike, right),
  symbol: `LATER ${right}${strike}`,
  expiration: { key: LATER, settlementAt: null, daysToExpiration: 14 },
});

/** A ready desk whose host also lists a later expiry, with strikes of its own. */
async function twoExpiries(): Promise<Workspace> {
  const setup = await ready();
  setup.api.on("GET", routes.OPTION_CHAIN, list);
  return setup;
}

function list({ date }: { date: string }) {
  const make = date === LATER.date ? later : contract;
  const strikes = date === LATER.date ? [6000, 6010] : [5995, 6000, 6005];
  return {
    symbol: "SPX",
    expiration: make(6000, "call").expiration,
    capturedAt: 0,
    underlyingQuote: null,
    contracts: strikes.flatMap((strike) =>
      (["call", "put"] as const).map((right) => ({ contract: make(strike, right), quote: null })),
    ),
  };
}

const analyzed = ({ api }: Workspace) => api.sent("POST", routes.ANALYZE) as AnalyzeRequest[];
const symbols = (legs: { symbol: string }[]) => legs.map((leg) => leg.symbol);

describe("exclusion", () => {
  it("leaves the leg out of analysis and the order, and ends a review", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    await analyze(setup);
    await desk.review();
    expect(desk.ticket.kind).toBe("review");

    desk.toggleExcluded(1);
    expect(desk.ticket.kind).toBe("editing");
    expect(desk.analysis).toBeNull();
    await analyze(setup);
    const kept = [contract(6000, "call").symbol];
    expect(symbols(analyzed(setup).at(-1)!.legs)).toEqual(kept);
    await desk.review();
    const preview = api.sent("POST", routes.ORDER_PREVIEW).at(-1) as OrderPreviewRequest;
    expect(symbols(preview.ticket.legs)).toEqual(kept);
    expect(desk.legs).toHaveLength(2);
  });

  it("offers nothing to review or show with every leg excluded", async () => {
    const setup = await ready();
    const sent = analyzed(setup).length;
    setup.desk.toggleExcluded(0);
    await analyze(setup);
    expect(analyzed(setup)).toHaveLength(sent);
    expect(setup.desk.shown).toBeNull();
    expect(setup.desk.reviewReason).toBe("Include at least one leg.");
  });
});

describe("a leg's own expiry", () => {
  it("moves a leg whose expiry is changed from its menu", async () => {
    const setup = await twoExpiries();
    const { desk } = setup;
    desk.startExpiryPick(0);
    expect(desk.pickingName).toBe("6000C");
    desk.selectExpiry(LATER);
    expect(desk.pickingExpiry).toBe(false);
    expect(desk.reviewReason).toBe("Wait for the leg expiration to load.");
    await flush();
    expect(desk.legs[0]?.order.symbol).toBe("LATER call6000");
    expect(desk.activeExpiry).toEqual(LATER);
  });

  it("drags and switches against it while another expiry is active", async () => {
    const setup = await twoExpiries();
    const { desk } = setup;
    desk.addLeg(later(6000, "call"), "buyToOpen");
    await flush();
    expect(desk.activeExpiry?.date).toBe("2026-07-08");

    desk.switchRight(1);
    expect(desk.legs[1]?.order.symbol).toBe("LATER put6000");
    const listed = desk.chainFor(LATER).map((row) => row.put!.contract);
    desk.moveStrike(1, listed.at(-1)!);
    expect(desk.legs[1]?.order.symbol).toBe("LATER put6010");
    desk.moveStrike(1, contract(5995, "put"));
    expect(desk.legs[1]?.order.symbol).toBe("LATER put6010");
    expect(desk.activeExpiry?.date).toBe("2026-07-08");
  });

  it("keeps the active chain when a leg's chain fails", async () => {
    const setup = await ready();
    setup.api.on<{ date: string }>("GET", routes.OPTION_CHAIN, ({ date }) => {
      if (date === LATER.date) throw new HostError("No chain.", 502, "brokerUnavailable");
      return {
        symbol: "SPX",
        expiration: contract(6000, "call").expiration,
        capturedAt: 0,
        underlyingQuote: null,
        contracts: [{ contract: contract(6000, "call"), quote: null }],
      };
    });
    setup.desk.addLeg(later(6000, "call"), "buyToOpen");
    await setup.desk.poll();
    await flush();
    expect(setup.desk.marketError).toBeNull();
    expect(setup.desk.chain).toHaveLength(1);
  });
});

describe("a chain that arrives late or not at all", () => {
  /** Holds back the later expiry's chain until told. */
  async function held() {
    const setup = await twoExpiries();
    const waiting: (() => void)[] = [];
    setup.api.on<{ date: string }>("GET", routes.OPTION_CHAIN, (query) =>
      query.date === LATER.date
        ? new Promise((done) => waiting.push(() => done(list(query))))
        : list(query),
    );
    return { ...setup, release: () => waiting.splice(0).forEach((go) => go()) };
  }

  it("still moves the leg, as it is by then", async () => {
    const { desk, release } = await held();
    desk.addLeg(contract(6005, "call"), "sellToOpen");
    desk.selectLeg(0);
    desk.selectExpiry(LATER);
    desk.removeLeg(1);
    desk.switchRight(0);
    expect(desk.reviewReason).toBe("Wait for the leg expiration to load.");
    release();
    await flush();
    expect(symbols(desk.legs.map((leg) => leg.order))).toEqual(["LATER put6000"]);
  });

  it("moves every leg that waits, wherever the page has gone since", async () => {
    const { desk, release } = await held();
    desk.addLeg(contract(6000, "put"), "sellToOpen");
    desk.selectLeg(0);
    desk.selectExpiry(LATER);
    desk.selectLeg(1);
    desk.selectExpiry(LATER);
    desk.selectLeg(null);
    desk.selectExpiry(contract(6000, "call").expiration.key);
    expect(desk.reviewReason).toBe("Wait for the leg expiration to load.");
    release();
    await flush();
    await desk.poll();
    release();
    await flush();
    expect(symbols(desk.legs.map((leg) => leg.order))).toEqual(["LATER call6000", "LATER put6000"]);
  });

  it("no longer moves a leg put back on its own expiry", async () => {
    const { desk, release } = await held();
    desk.selectLeg(0);
    desk.selectExpiry(LATER);
    desk.selectExpiry(contract(6000, "call").expiration.key);
    release();
    await flush();
    expect(desk.legs[0]?.order.symbol).toBe(contract(6000, "call").symbol);
    expect(desk.reviewReason).not.toBe("Wait for the leg expiration to load.");
  });

  it("is dropped after the symbol changes", async () => {
    const { desk, release } = await held();
    desk.addLeg(later(6000, "call"), "buyToOpen");
    await flush();
    desk.setSymbolInput("NDX");
    desk.loadSymbol();
    desk.confirm();
    release();
    await flush();
    expect(desk.chainFor(LATER)).toEqual([]);
  });

  it("leaves the strikes but not their old quotes", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    const entry = { contract: contract(6000, "call"), quote: { bid: 1, ask: 2 } };
    const chain = {
      symbol: "SPX",
      expiration: entry.contract.expiration,
      capturedAt: 0,
      underlyingQuote: null,
      contracts: [entry],
    };
    api.on("GET", routes.OPTION_CHAIN, () => chain);
    await desk.poll();
    await flush();
    expect(desk.chain[0]?.call?.quote).toEqual(entry.quote);
    api.on("GET", routes.OPTION_CHAIN, () => {
      throw new HostError("No chain.", 502, "brokerUnavailable");
    });
    await desk.poll();
    await flush();
    expect(desk.marketError).toBe("No chain.");
    expect(desk.chain[0]?.call).toEqual({ ...entry, quote: null });
  });
});

describe("duplicate legs", () => {
  it("add one contract, or bring back an excluded leg as one", async () => {
    const { desk } = await ready();
    desk.setLegQuantity(0, 5);
    desk.toggleExcluded(0);
    desk.addLeg(contract(6000, "call"), "buyToOpen");
    expect(desk.legs[0]).toMatchObject({ excluded: false, order: { quantity: 1 } });
    desk.addLeg(contract(6000, "call"), "buyToOpen");
    expect(desk.legs[0]?.order.quantity).toBe(2);
  });

  it("are refused from a move, a side change and a type change", async () => {
    const setup = await twoExpiries();
    const { desk } = setup;
    await desk.poll();
    await flush();
    const refused = "Another leg already has that contract and side.";
    const attempt = (act: () => void) => {
      desk.dismissNotice();
      const before = desk.legs;
      act();
      expect(desk.notice).toEqual({ text: refused, tone: "warn" });
      expect(desk.legs).toBe(before);
    };
    desk.addLeg(contract(6005, "call"), "buyToOpen");
    attempt(() => desk.moveStrike(1, contract(6000, "call")));
    // Both sides of a contract may be held only while one is excluded.
    desk.toggleExcluded(0);
    desk.addLeg(contract(6000, "call"), "sellToOpen");
    attempt(() => desk.flipSide(2));
    desk.addLeg(contract(6000, "put"), "buyToOpen");
    attempt(() => desk.switchRight(3));
  });
});

describe("the shown analysis", () => {
  it("stays up while the next one loads, which the ticket never reads", async () => {
    const setup = await ready();
    const { desk } = setup;
    desk.addLeg(contract(6005, "call"), "buyToOpen");
    expect(desk.analysis).toBeNull();
    expect(desk.shown).toEqual({ analysis, pending: true });
    expect(desk.packageMarket).toBeNull();
    expect(desk.limitText).toBe("");
  });

  it("takes a result that a later change has outdated, for display only", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    let release: (value: unknown) => void = () => {};
    api.on("POST", routes.ANALYZE, () => new Promise((done) => (release = done)));
    desk.setScenario({ range: 2 });
    await analyze(setup);
    desk.setScenario({ range: 3 });
    release({ ...analysis, rangePercent: 2 });
    await flush();
    expect(desk.analysis).toBeNull();
    expect(desk.shown?.analysis.rangePercent).toBe(2);
    expect(desk.shown?.pending).toBe(true);
  });

  it("is cleared by an invalid quantity and by another symbol", async () => {
    const setup = await ready();
    const { desk } = setup;
    desk.setQuantity("");
    await analyze(setup);
    expect(desk.shown).toBeNull();
    desk.setQuantity("1");
    await analyze(setup);
    expect(desk.shown).not.toBeNull();
    desk.setSymbolInput("NDX");
    desk.loadSymbol();
    desk.confirm();
    expect(desk.shown).toBeNull();
  });

  it("does not return from a request that outlived the legs", async () => {
    const setup = await ready();
    const { desk, api } = setup;
    let release: (value: unknown) => void = () => {};
    api.on("POST", routes.ANALYZE, () => new Promise((done) => (release = done)));
    desk.setScenario({ range: 2 });
    await analyze(setup);
    desk.clearLegs();
    release(analysis);
    await flush();
    expect(desk.shown).toBeNull();
  });

  it("is cleared by a failure", async () => {
    const setup = await ready();
    setup.api.on("POST", routes.ANALYZE, () => {
      throw new HostError("No analysis.", 500, "internal");
    });
    await analyze(setup);
    setup.desk.setScenario({ range: 2 });
    await analyze(setup);
    expect(setup.desk.shown).toBeNull();
  });
});

describe("the payoff table", () => {
  it("is asked for only while shown, without disturbing a review", async () => {
    const setup = await ready();
    const { desk } = setup;
    desk.setTableSize({ rows: 9, columns: 6 });
    await analyze(setup);
    expect(analyzed(setup).at(-1)).not.toHaveProperty("table");

    await desk.review();
    const limit = desk.limitText;
    desk.setPayoffMode("table");
    desk.setTableSize({ rows: 11, columns: 6 });
    expect(desk.analysis).not.toBeNull();
    await analyze(setup);
    expect(analyzed(setup).at(-1)?.table).toEqual({ rows: 11, columns: 6 });
    expect(desk.ticket.kind).toBe("review");
    expect(desk.limitText).toBe(limit);

    desk.setView("chain");
    await analyze(setup);
    expect(analyzed(setup).at(-1)).not.toHaveProperty("table");
  });
});
