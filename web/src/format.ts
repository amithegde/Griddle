import {
  PRICE_SCALE,
  type ExpirationKey,
  type OptionContract,
  type PayoffBound,
  type PriceEffect,
} from "./api.gen";

export const UNKNOWN = "–";

export function known<T>(value: T | null | undefined, format: (value: T) => string): string {
  return value === null || value === undefined ? UNKNOWN : format(value);
}

export const price = (amount: number): string => (amount / PRICE_SCALE).toFixed(2);

/** A limit with up to four decimals and at least two. */
export function limitPrice(amount: number): string {
  const magnitude = Math.abs(amount);
  const fraction = String(magnitude % PRICE_SCALE).padStart(4, "0");
  const digits = Math.max(fraction.replace(/0+$/, "").length, 2);
  return `${Math.floor(magnitude / PRICE_SCALE)}.${fraction.slice(0, digits)}`;
}

/** Typed decimal input in API units, never rounded; null if it is not exact. */
export function parsePrice(text: string): number | null {
  const match = /^(\d*)(?:\.(\d{0,4}))?$/.exec(text.trim());
  if (!match) return null;
  const [, whole = "", fraction = ""] = match;
  if (whole === "" && fraction === "") return null;
  const amount = Number(whole) * PRICE_SCALE + Number(fraction.padEnd(4, "0"));
  return Number.isSafeInteger(amount) ? amount : null;
}

export function parseQuantity(text: string): number | null {
  const trimmed = text.trim();
  if (!/^\d+$/.test(trimmed)) return null;
  const quantity = Number(trimmed);
  return quantity > 0 && quantity <= 0xffff_ffff ? quantity : null;
}

export function strike(amount: number): string {
  return (amount / PRICE_SCALE).toFixed(4).replace(/0+$/, "").replace(/\.$/, "");
}

export function money(cents: number): string {
  const magnitude = Math.abs(cents);
  const dollars =
    magnitude < 10_000
      ? (magnitude / 100).toFixed(2)
      : String(Math.round(magnitude / 100)).replace(/\B(?=(\d{3})+$)/g, ",");
  return `${cents < 0 ? "−" : ""}$${dollars}`;
}

export const pnl = (cents: number): string => `${cents > 0 ? "+" : ""}${money(cents)}`;

export const bound = (value: PayoffBound): string =>
  value.kind === "unbounded" ? "Unlimited" : money(value.cents);

export function signed(value: number, decimals: number): string {
  return `${value >= 0 ? "+" : "−"}${Math.abs(value).toFixed(decimals)}`;
}

export const expiry = (key: ExpirationKey): string =>
  key.settlement === "am" ? `${key.date} AM` : key.date;

export const contractName = (contract: OptionContract): string =>
  `${strike(contract.strike)}${contract.right === "call" ? "C" : "P"}`;

/** `dryRun` reads as `DryRun`, like the other host enums shown to the user. */
export const title = (value: string): string => value.charAt(0).toUpperCase() + value.slice(1);

export const instructionName = {
  buyToOpen: "Buy to open",
  sellToOpen: "Sell to open",
  buyToClose: "Buy to close",
  sellToClose: "Sell to close",
} as const;

export const effectName: Record<PriceEffect, string> = {
  debit: "Debit",
  credit: "Credit",
  even: "Even",
};

export const tifName = { day: "Day", gtc: "GTC" } as const;

const eastern = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  weekday: "short",
  month: "short",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  second: "2-digit",
  hourCycle: "h23",
});

/** An exchange-zone time, labeled. */
export function time(ms: number | null | undefined, style: "clock" | "short" | "day"): string {
  if (ms === null || ms === undefined || !Number.isFinite(new Date(ms).getTime())) return UNKNOWN;
  const part = Object.fromEntries(eastern.formatToParts(ms).map((p) => [p.type, p.value]));
  const minutes = `${part.hour}:${part.minute}`;
  if (style === "clock") return `${minutes}:${part.second} ET`;
  const date = `${part.month} ${part.day} ${minutes} ET`;
  return style === "day" ? `${part.weekday} ${date}` : date;
}

const easternDay = new Intl.DateTimeFormat("en-US", {
  timeZone: "America/New_York",
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
});

/** The exchange's calendar date at `ms`, for noticing that it changed. */
export const marketDate = (ms: number): string => easternDay.format(ms);

export function duration(ms: number): string {
  const seconds = Math.max(0, Math.floor(ms / 1000));
  const days = Math.floor(seconds / 86_400);
  const hours = Math.floor(seconds / 3_600) % 24;
  const minutes = Math.floor(seconds / 60) % 60;
  if (days > 0) return `${days}d ${hours}h`;
  if (hours > 0) return `${hours}h ${minutes}m`;
  return `${minutes}:${String(seconds % 60).padStart(2, "0")}`;
}
