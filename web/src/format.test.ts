import { describe, expect, it } from "vitest";

import { duration, known, limitPrice, money, parsePrice, price, symbolName, time } from "./format";

describe("formatting", () => {
  it("names an index one way and leaves other symbols alone", () => {
    expect(["$SPX", "SPXW", "spx", "NDXP", "$RUT", "$OEX", "SPXL", "AAPL1", "XEO", "$XEO"].map(symbolName)).toEqual([
      "SPX",
      "SPX",
      "SPX",
      "NDX",
      "RUT",
      "OEX",
      "SPXL",
      "AAPL1",
      "XEO",
      "$XEO",
    ]);
  });

  it("shows unknown values as a dash, never zero", () => {
    expect(known(null, price)).toBe("–");
    expect(known(undefined, money)).toBe("–");
    expect(known(0, price)).toBe("0.00");
    expect(time(null)).toBe("–");
  });

  it("reads typed limits exactly or not at all", () => {
    expect(parsePrice("12.3456")).toBe(123_456);
    expect(parsePrice(".5")).toBe(5_000);
    for (const text of ["", ".", "-1", "1e3", "1.00001", "99999999999999999"]) {
      expect(parsePrice(text)).toBeNull();
    }
    expect(limitPrice(123_450)).toBe("12.345");
    expect(limitPrice(-120_000)).toBe("12.00");
  });

  it("formats money, profit and time", () => {
    expect(money(-12_345)).toBe("−$123");
    expect(money(1_234_567_00)).toBe("$1,234,567");
    expect(duration(65_000)).toBe("1:05");
    expect(duration(3 * 86_400_000 + 7_200_000)).toBe("3d 2h");
  });

  it("shows the eastern date and offset, whatever UTC's are", () => {
    // Already the 25th in UTC, still the 24th in New York.
    expect(time(Date.UTC(2026, 11, 25, 2))).toBe("Thu Dec 24 21:00 ET");
    // Daylight time starts on 2027-03-14: 02:00 is skipped.
    expect(time(Date.UTC(2027, 2, 14, 6, 59, 59))).toBe("Sun Mar 14 01:59 ET");
    expect(time(Date.UTC(2027, 2, 14, 7))).toBe("Sun Mar 14 03:00 ET");
  });
});
