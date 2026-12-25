import { describe, expect, it } from "vitest";

import { axisTicks, nearestBy, plotArea, xScale } from "./charts/scale";
import { breakevenText } from "./components/Stats";
import { menuPosition } from "./ui/Menu";
import { daysBetween, groupedPrice, monthName, shortDate, valuationTime } from "./format";
import { cellText, convert, measureScale, valueText, type Scale } from "./measure";
import { clampCenter, commonStep, labelStep, placeBeside, spread } from "./strikes";
import { heat, runs, tableSize } from "./table";

describe("chart ticks", () => {
  const plot = plotArea({ width: 500, height: 300 }, { left: 0, right: 0, top: 0, bottom: 0 });

  it("are round, stay in range and have the decimals that tell them apart", () => {
    expect(axisTicks(xScale(plot, -2400, 2600), 100)).toEqual({
      values: [-2000, -1000, 0, 1000, 2000],
      decimals: 0,
    });
    expect(axisTicks(xScale(plot, 0.1, 0.9), 125)).toEqual({
      values: [0.2, 0.4, 0.6, 0.8],
      decimals: 1,
    });
    expect(axisTicks(xScale(plot, 5, 5), 60).values).toEqual([5]);
  });

  it("find the nearest item to a place on the axis", () => {
    const items = [{ x: 10 }, { x: 20 }, { x: 40 }];
    const at = (value: number) => nearestBy(items, value, (item) => item.x)?.x;
    expect([at(-5), at(14), at(16), at(31), at(99)]).toEqual([10, 10, 20, 40, 40]);
    expect(nearestBy([], 1, Number)).toBeUndefined();
  });
});

describe("strike line", () => {
  it("takes the usual step and labels every round multiple far enough apart", () => {
    const strikes = [5900, 5950, 5975, 5980, 5985, 5990, 5995, 6000, 6005].map((s) => s * 10_000);
    expect(commonStep(strikes, 60_000_000)).toBe(50_000);
    expect(labelStep(50_000)).toBe(250_000);
    expect(labelStep(10_000)).toBe(50_000);
    expect(commonStep([1], 1)).toBeNull();
  });

  it("keeps the view on listed strikes", () => {
    expect(clampCenter(0, 100, 200, 10)).toBe(110);
    expect(clampCenter(500, 100, 200, 10)).toBe(190);
    expect(clampCenter(500, 100, 200, 400)).toBe(200);
    expect(clampCenter(150, 100, 200, 400)).toBe(150);
  });

  it("moves overlapping chips apart and leaves the rest", () => {
    const box = (center: number) => ({ center, width: 50 });
    expect(spread([box(100), box(300)], 4)).toEqual([75, 275]);
    expect(spread([box(100), box(100)], 4)).toEqual([48, 102]);
    expect(spread([box(0), box(10)], 4, 0, 200)).toEqual([0, 54]);
  });

  it("places a label over its point, else at the nearest gap that holds it", () => {
    const place = (...taken: [number, number][]) => placeBeside(100, 40, taken, 4, [0, 200]);
    expect(place()).toBe(80);
    expect(place([0, 76], [124, 200])).toBe(80);
    // 46 to the left or 50 to the right.
    expect(place([78, 126])).toBe(34);
    expect(place([90, 130])).toBe(46);
    expect(place([70, 110])).toBe(114);
    // The gap between two is too narrow, so it goes past the nearer end.
    expect(place([60, 90], [120, 150])).toBe(16);
    expect(place([0, 90], [120, 150])).toBe(154);
    expect(place([0, 100], [130, 200])).toBeNull();
    // Wanted beyond the edge, it stays inside.
    expect(placeBeside(5, 40, [], 4, [0, 200])).toBe(0);
  });
});

describe("menu position", () => {
  const view = { width: 1000, height: 600 };
  const size = { width: 200, height: 300 };
  const at = (left: number, top: number) => ({ left, right: left, top, bottom: top + 20 });

  it("opens below, flips above and stays on screen", () => {
    expect(menuPosition(at(500, 100), size, view)).toEqual({ left: 400, top: 124 });
    expect(menuPosition(at(500, 500), size, view)).toEqual({ left: 400, top: 196 });
    expect(menuPosition(at(10, 100), size, view).left).toBe(8);
    expect(menuPosition(at(990, 100), size, view).left).toBe(792);
  });
});

describe("measures", () => {
  const terms = { netDebitCents: 200_000, maxLoss: { kind: "finite", cents: 400_000 } } as const;
  const scale = (measure: Parameters<typeof measureScale>[0], over = {}) =>
    measureScale(measure, { ...terms, ...over }) as Scale;

  it("rescales the host's profit and loss", () => {
    expect(convert(scale("pl"), -50_000)).toBe(-50_000);
    expect(convert(scale("percent"), -50_000)).toBe(-25);
    expect(convert(scale("percent", { netDebitCents: -200_000 }), 50_000)).toBe(25);
    expect(convert(scale("value"), -50_000)).toBe(150_000);
    expect(convert(scale("risk"), -100_000)).toBe(-25);
    expect(cellText(scale("pl"), -109_300)).toBe("-1,093");
    expect(cellText(scale("risk"), 100_000)).toBe("25%");
    expect(cellText(scale("pl"), null)).toBe("–");
    expect(valueText(scale("pl"), -250_000)).toBe("−$2,500");
    expect(valueText(scale("pl"), -30, 0)).toBe("$0");
  });

  it("is unavailable without a usable divisor", () => {
    for (const over of [{ netDebitCents: 0 }, { netDebitCents: null }]) {
      expect(typeof measureScale("percent", { ...terms, ...over })).toBe("string");
    }
    for (const maxLoss of [null, { kind: "unbounded" }, { kind: "finite", cents: 0 }] as const) {
      expect(typeof measureScale("risk", { ...terms, maxLoss })).toBe("string");
    }
  });
});

describe("payoff table", () => {
  it("takes the odd rows and columns that stay readable", () => {
    expect(tableSize(840, 201)).toEqual({ rows: 9, columns: 10 });
    expect(tableSize(100, 60)).toEqual({ rows: 5, columns: 2 });
    expect(tableSize(3000, 2000)).toEqual({ rows: 41, columns: 16 });
  });

  it("groups header cells and colours by sign and size", () => {
    expect(runs(["a", "a", "b"])).toEqual([
      { key: "a", start: 0, length: 2 },
      { key: "b", start: 2, length: 1 },
    ]);
    expect(heat(0, 10)).toBe("transparent");
    expect(heat(10, 10)).toBe("color-mix(in srgb, var(--pos) 40.0%, transparent)");
    expect(heat(-5, 10)).toBe("color-mix(in srgb, var(--neg) 32.0%, transparent)");
  });
});

describe("labels", () => {
  it("writes ET dates, naming another year", () => {
    const at = Date.UTC(2026, 11, 31, 21, 0);
    expect(valuationTime(at)).toBe("Thu Dec 31 16:00 ET");
    expect(daysBetween(Date.UTC(2026, 11, 25, 4, 0), at)).toBe(7);
    expect(monthName("2027-01-08", "2026-12-24")).toBe("Jan '27");
    expect(shortDate("2026-12-31", "2026-12-24")).toBe("12/31");
    expect(shortDate("2027-01-08", "2026-12-24")).toBe("1/8/27");
    expect(groupedPrice(73_732_700)).toBe("7,373.27");
  });

  it("says on which side of the breakevens the shown curve gains", () => {
    const points = [
      { kind: "point", spot: 73_732_700 },
      { kind: "point", spot: 74_905_700 },
    ] as const;
    const curve = (profitLossCents: number) => [{ spot: 74_000_000, profitLossCents }];
    expect(breakevenText([...points], curve(5))).toBe("Between 7,373.27 - 7,490.57");
    expect(breakevenText([...points], curve(-5))).toBe("7,373.27 · 7,490.57");
    const outside = [73_000_000, 76_000_000].map((spot) => ({ spot, profitLossCents: 5 }));
    expect(breakevenText([...points], outside)).toBe("Outside 7,373.27 - 7,490.57");
    expect(breakevenText([points[0]], outside.slice(1))).toBe("Above 7,373.27");
    expect(breakevenText([points[0]], outside.slice(0, 1))).toBe("Below 7,373.27");
    expect(breakevenText([points[0]], undefined)).toBe("7,373.27");
    expect(breakevenText([], undefined)).toBe("None");
  });
});
