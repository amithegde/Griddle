// The strategies the builder can add, and the listed contracts each one takes.
import type { ExpirationKey, Instruction, OptionContract, OptionRight } from "./api.gen";
import type { StrikeRow } from "./desk";
import { commonStep, nearest } from "./strikes";

export const OUTLOOKS = ["Bullish", "Bearish", "Neutral", "Volatile"] as const;
export type Outlook = (typeof OUTLOOKS)[number];

/** One leg, `offset` strike widths from the center. */
interface Part {
  right: OptionRight;
  offset: number;
  /** Negative when sold. */
  quantity: number;
  back?: boolean;
}

export interface Strategy {
  name: string;
  outlook: Outlook;
  description: string;
  parts: Part[];
}

export interface Category {
  name: string;
  strategies: Strategy[];
}

const call = (offset: number, quantity: number): Part => ({ right: "call", offset, quantity });
const put = (offset: number, quantity: number): Part => ({ right: "put", offset, quantity });
const later = (part: Part): Part => ({ ...part, back: true });
const reversed = (parts: Part[]): Part[] =>
  parts.map((part) => ({ ...part, quantity: -part.quantity }));
const strategy = (
  name: string,
  outlook: Outlook,
  description: string,
  parts: Part[],
): Strategy => ({ name, outlook, description, parts });

const callButterfly = [call(-1, 1), call(0, -2), call(1, 1)];
const putButterfly = [put(-1, 1), put(0, -2), put(1, 1)];
const ironButterfly = [put(-1, 1), put(0, -1), call(0, -1), call(1, 1)];
const callBrokenWing = [call(-1, 1), call(0, -2), call(2, 1)];
const putBrokenWing = [put(-2, 1), put(0, -2), put(1, 1)];
const callCondor = [call(-2, 1), call(-1, -1), call(1, -1), call(2, 1)];
const putCondor = [put(-2, 1), put(-1, -1), put(1, -1), put(2, 1)];
const ironCondor = [put(-3, 1), put(-2, -1), call(2, -1), call(3, 1)];

export const CATEGORIES: Category[] = [
  {
    name: "Single options",
    strategies: [
      strategy("Long Call", "Bullish", "Buy a call. The premium is the most you can lose.", [call(0, 1)]),
      strategy("Long Put", "Bearish", "Buy a put. The premium is the most you can lose.", [put(0, 1)]),
      strategy("Short Call", "Bearish", "Sell a call for its premium. The loss above it is unlimited.", [call(1, -1)]),
      strategy("Short Put", "Bullish", "Sell a put for its premium, taking the downside below its strike.", [put(-1, -1)]),
    ],
  },
  {
    name: "Vertical spreads",
    strategies: [
      strategy("Bull Call Spread", "Bullish", "Buy a call and sell a higher one, for a debit.", [call(0, 1), call(1, -1)]),
      strategy("Bull Put Spread", "Bullish", "Sell a put and buy a lower one, for a credit.", [put(-1, 1), put(0, -1)]),
      strategy("Bear Call Spread", "Bearish", "Sell a call and buy a higher one, for a credit.", [call(0, -1), call(1, 1)]),
      strategy("Bear Put Spread", "Bearish", "Buy a put and sell a lower one, for a debit.", [put(-1, -1), put(0, 1)]),
    ],
  },
  {
    name: "Calendars & diagonals",
    strategies: [
      strategy("Calendar Call Spread", "Neutral", "Sell a near call and buy a later one at the same strike.", [call(0, -1), later(call(0, 1))]),
      strategy("Calendar Put Spread", "Neutral", "Sell a near put and buy a later one at the same strike.", [put(0, -1), later(put(0, 1))]),
      strategy("Double Calendar", "Neutral", "A put calendar below the center and a call calendar above it.", [put(-1, -1), later(put(-1, 1)), call(1, -1), later(call(1, 1))]),
      strategy("Diagonal Call Spread", "Bullish", "Sell a near call and buy a later one at a lower strike.", [later(call(-1, 1)), call(1, -1)]),
      strategy("Diagonal Put Spread", "Bearish", "Sell a near put and buy a later one at a higher strike.", [put(-1, -1), later(put(1, 1))]),
      strategy("Double Diagonal", "Neutral", "Sell a near strangle and buy a later, wider one.", [later(put(-2, 1)), put(-1, -1), call(1, -1), later(call(2, 1))]),
    ],
  },
  {
    name: "Iron condors & condors",
    strategies: [
      strategy("Iron Condor", "Neutral", "Sell a put spread below the center and a call spread above it.", ironCondor),
      strategy("Reverse Iron Condor", "Volatile", "Buy a put spread below the center and a call spread above it.", reversed(ironCondor)),
      strategy("Long Call Condor", "Neutral", "Buy the outer two of four calls and sell the inner two.", callCondor),
      strategy("Long Put Condor", "Neutral", "Buy the outer two of four puts and sell the inner two.", putCondor),
      strategy("Short Call Condor", "Volatile", "Sell the outer two of four calls and buy the inner two.", reversed(callCondor)),
      strategy("Short Put Condor", "Volatile", "Sell the outer two of four puts and buy the inner two.", reversed(putCondor)),
    ],
  },
  {
    name: "Butterflies",
    strategies: [
      strategy("Iron Butterfly", "Neutral", "Sell a straddle and buy a put below it and a call above it.", ironButterfly),
      strategy("Reverse Iron Butterfly", "Volatile", "Buy a straddle and sell a put below it and a call above it.", reversed(ironButterfly)),
      strategy("Long Call Butterfly", "Neutral", "Buy a lower and a higher call and sell two in the middle.", callButterfly),
      strategy("Long Put Butterfly", "Neutral", "Buy a lower and a higher put and sell two in the middle.", putButterfly),
      strategy("Short Call Butterfly", "Volatile", "Sell a lower and a higher call and buy two in the middle.", reversed(callButterfly)),
      strategy("Short Put Butterfly", "Volatile", "Sell a lower and a higher put and buy two in the middle.", reversed(putButterfly)),
      strategy("Broken Wing Call Butterfly", "Bearish", "A call butterfly with a wider upper wing: cheaper, with more to lose above.", callBrokenWing),
      strategy("Broken Wing Put Butterfly", "Bullish", "A put butterfly with a wider lower wing: cheaper, with more to lose below.", putBrokenWing),
      strategy("Short Broken Wing Call Butterfly", "Bullish", "Sell a call butterfly with a wider upper wing.", reversed(callBrokenWing)),
      strategy("Short Broken Wing Put Butterfly", "Bearish", "Sell a put butterfly with a wider lower wing.", reversed(putBrokenWing)),
    ],
  },
  {
    name: "Straddles & strangles",
    strategies: [
      strategy("Long Straddle", "Volatile", "Buy a put and a call at the same strike.", [put(0, 1), call(0, 1)]),
      strategy("Short Straddle", "Neutral", "Sell a put and a call at the same strike.", [put(0, -1), call(0, -1)]),
      strategy("Long Strangle", "Volatile", "Buy a put below the center and a call above it.", [put(-1, 1), call(1, 1)]),
      strategy("Short Strangle", "Neutral", "Sell a put below the center and a call above it.", [put(-1, -1), call(1, -1)]),
      strategy("Long Guts", "Volatile", "Buy an in-the-money call and an in-the-money put.", [call(-1, 1), put(1, 1)]),
      strategy("Short Guts", "Neutral", "Sell an in-the-money call and an in-the-money put.", [call(-1, -1), put(1, -1)]),
      strategy("Strap", "Volatile", "Buy two calls and a put at the same strike, favoring a rise.", [put(0, 1), call(0, 2)]),
      strategy("Strip", "Volatile", "Buy two puts and a call at the same strike, favoring a fall.", [put(0, 2), call(0, 1)]),
    ],
  },
  {
    name: "Ratios & ladders",
    strategies: [
      strategy("Call Ratio Spread", "Bullish", "Buy a call and sell two higher ones. The loss far above is unlimited.", [call(0, 1), call(1, -2)]),
      strategy("Put Ratio Spread", "Bearish", "Buy a put and sell two lower ones, taking the downside far below.", [put(-1, -2), put(0, 1)]),
      strategy("Call Ratio Backspread", "Bullish", "Sell a call and buy two higher ones.", [call(0, -1), call(1, 2)]),
      strategy("Put Ratio Backspread", "Bearish", "Sell a put and buy two lower ones.", [put(-1, 2), put(0, -1)]),
      strategy("Bull Call Ladder", "Neutral", "Buy a call and sell one at each of two higher strikes. The loss far above is unlimited.", [call(-1, 1), call(0, -1), call(1, -1)]),
      strategy("Bear Put Ladder", "Neutral", "Buy a put and sell one at each of two lower strikes, taking the downside far below.", [put(-1, -1), put(0, -1), put(1, 1)]),
      strategy("Bear Call Ladder", "Volatile", "Sell a call and buy one at each of two higher strikes.", [call(-1, -1), call(0, 1), call(1, 1)]),
      strategy("Bull Put Ladder", "Volatile", "Sell a put and buy one at each of two lower strikes.", [put(-1, 1), put(0, 1), put(1, -1)]),
    ],
  },
  {
    name: "Synthetics & combinations",
    strategies: [
      strategy("Synthetic Long", "Bullish", "Buy a call and sell a put at the same strike, like holding the underlying.", [put(0, -1), call(0, 1)]),
      strategy("Synthetic Short", "Bearish", "Sell a call and buy a put at the same strike, like shorting the underlying.", [put(0, 1), call(0, -1)]),
      strategy("Bullish Risk Reversal", "Bullish", "Sell a put below the center and buy a call above it.", [put(-1, -1), call(1, 1)]),
      strategy("Bearish Risk Reversal", "Bearish", "Buy a put below the center and sell a call above it.", [put(-1, 1), call(1, -1)]),
      strategy("Jade Lizard", "Bullish", "Sell a put below the center and a call spread above it.", [put(-1, -1), call(1, -1), call(2, 1)]),
      strategy("Reverse Jade Lizard", "Bearish", "Sell a call above the center and a put spread below it.", [put(-2, 1), put(-1, -1), call(1, -1)]),
    ],
  },
];

/**
 * Strategies of `only`, or of any outlook. Every word typed must appear in the
 * name, the category or the outlook.
 */
export function findStrategies(query: string, only: Outlook | null = null): Category[] {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  return CATEGORIES.map((category) => ({
    ...category,
    strategies: category.strategies.filter(({ name, outlook }) => {
      if (only && outlook !== only) return false;
      const text = `${name} ${category.name} ${outlook}`.toLowerCase();
      return words.every((word) => text.includes(word));
    }),
  })).filter((category) => category.strategies.length > 0);
}

export const needsBack = (chosen: Strategy): boolean => chosen.parts.some((part) => part.back);

/** The share of the underlying's price that one strike width covers. */
const WIDTH_SHARE = 0.0035;

/** A whole number of the usual strike steps. */
export function defaultWidth(rows: StrikeRow[], center: number): number | null {
  const step = commonStep(rows.map((row) => row.strike), center);
  return step && step * Math.max(1, Math.round((center * WIDTH_SHARE) / step));
}

const BACK_DAYS = 14;

/** Two weeks after `front` in the same series, or the closest there is to that. */
export function defaultBack(keys: ExpirationKey[], front: ExpirationKey): ExpirationKey | null {
  const target = new Date(Date.parse(front.date) + BACK_DAYS * 86_400_000).toISOString().slice(0, 10);
  const after = keys.filter((key) => key.date > front.date);
  const series = after.filter(
    (key) => key.root === front.root && key.settlement === front.settlement,
  );
  const from = series.length > 0 ? series : after;
  return from.find((key) => key.date >= target) ?? from.at(-1) ?? null;
}

export interface Pick {
  contract: OptionContract;
  instruction: Instruction;
  quantity: number;
}

/** A decimal from 0 to 100 delta points, as an unsigned Greek in [0, 1]. */
export function parseDeltaTarget(text: string): number | null {
  const value = text.trim();
  if (!/^(?:\d+(?:\.\d*)?|\.\d+)$/.test(value)) return null;
  const points = Number(value);
  return points <= 100 ? points / 100 : null;
}

function strikeBook(front: StrikeRow[], back: StrikeRow[]) {
  const rowsAt = new Map<number, { front?: StrikeRow; back?: StrikeRow }>(
    [...front, ...back].map((row) => [row.strike, {}]),
  );
  for (const row of front) rowsAt.get(row.strike)!.front = row;
  for (const row of back) rowsAt.get(row.strike)!.back = row;
  const at = (strike: number, part: Part) =>
    rowsAt.get(strike)?.[part.back ? "back" : "front"]?.[part.right];
  return { at, strikes: [...rowsAt.keys()] };
}

/**
 * A listed strike whose delta magnitude is closest to the target for the
 * reference leg. A strike shared by legs must be listed for all of them.
 * Missing or unusable deltas are skipped. A tie prefers the strike nearer
 * spot when known. Null means there was no match.
 */
export function pickDeltaStrike(
  { parts }: Strategy,
  front: StrikeRow[],
  back: StrikeRow[],
  reference: Part,
  target: number,
  spot: number | null = null,
): number | null {
  const { at, strikes } = strikeBook(front, back);
  const shared = parts.filter((part) => part.offset === reference.offset);
  const candidates = strikes.flatMap((strike) => {
    const quote = at(strike, reference)?.quote;
    if (quote?.delta == null || quote.feed === "stale" || quote.feed === "offline") return [];
    const magnitude = reference.right === "put" ? -quote.delta : quote.delta;
    if (!(magnitude >= 0 && magnitude <= 1) || !shared.every((part) => at(strike, part))) return [];
    return [{ strike, magnitude }];
  });
  if (spot !== null) candidates.sort((a, b) => Math.abs(a.strike - spot) - Math.abs(b.strike - spot));
  return nearest(candidates, target, (candidate) => candidate.magnitude)?.strike ?? null;
}

/**
 * The listed contracts nearest the strategy's strikes. `center` targets the
 * reference offset, with the other strikes placed relative to it. Returns
 * null when a strike is missing or would coincide with a different offset.
 */
export function pickContracts(
  { parts }: Strategy,
  front: StrikeRow[],
  back: StrikeRow[],
  center: number,
  width: number,
  referenceOffset = 0,
): Pick[] | null {
  const { at, strikes } = strikeBook(front, back);

  /** The nearest strike with every contract the strategy needs at `offset`. */
  const strikeFor = (offset: number, wanted: number) => {
    const needed = parts.filter((part) => part.offset === offset);
    const available = strikes
      .filter((strike) => needed.every((part) => at(strike, part)))
      // A tie goes toward the reference strike.
      .sort((a, b) => (offset < referenceOffset ? b - a : a - b));
    return nearest(available, wanted, (strike) => strike);
  };
  const middle = strikeFor(referenceOffset, center);
  if (middle === undefined) return null;
  const chosen = new Map<number, number>();
  let last = -Infinity;
  for (const offset of [...new Set(parts.map((part) => part.offset))].sort((a, b) => a - b)) {
    const strike = strikeFor(offset, middle + (offset - referenceOffset) * width);
    if (strike === undefined || strike <= last) return null;
    chosen.set(offset, strike);
    last = strike;
  }
  return parts.map((part) => ({
    contract: at(chosen.get(part.offset)!, part)!.contract,
    instruction: part.quantity > 0 ? "buyToOpen" : "sellToOpen",
    quantity: Math.abs(part.quantity),
  }));
}
